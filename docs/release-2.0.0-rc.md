# Reed 2.0.0 发布候选检查

2026-12-30 · [迭代计划](iteration-plan.md) · [Batch 5 基线](audit-2.0.0-reaudit-fixes.md)

**结论为继续候选测试。** 双端保持 `2.0.0`，Android `versionCode 2000000`。本轮修复了 Android 全局媒体键及息屏停止后进度回退、Windows 指定文件启动和批注恢复回滚问题。Android 15 的 16 KiB 模拟器长测仍有崩溃，正式签名与真机验收尚未完成。未创建发布标签、更新清单或线上版本。

| 关卡 | 当前状态 | 复查重点 |
| --- | --- | --- |
| Android 全局媒体键 | 通过模拟器验证 | 媒体会话与实际音轨属于同一应用。已验证息屏按键与蓝牙虚拟耳机。 |
| 长时间听书 | 部分通过 | 下文按系统、页大小和 WebView 分列。Android 15 的 16 KiB 镜像仍需真机对照。 |
| 升级和数据 | 通过本地样本 | 已做同测试证书覆盖升级与错书隔离，保留正式证书升级验收。 |
| 构建与测试 | 通过本地检查 | 产物摘要及发布前待办见[第 5 节](#5-本地候选产物)。 |
| 正式发布 | 暂缓 | 硬件、签名、安装和外部服务验收仍有未完成项。 |

## 1. Android 全局媒体键

Batch 5 包在 Android 16 上可以通过指定 `ReedSpeech` 暂停，但系统全局暂停无效。实测会话归 Reed（UID 10213），正在播放的音轨归 Google TTS（UID 10152），系统报告 `Media button session is null`。Android 8.0 起会参考最近在本地播放音频的应用选择接收者，系统服务会用播放 UID 查找对应会话。参见 [Android 媒体按键说明](https://developer.android.com/media/legacy/media-buttons)和 [AOSP MediaSessionStack](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/services/core/java/com/android/server/media/MediaSessionStack.java)。

- [ReadingService](../crates/tauri-plugin-reed-android/android/src/main/java/io/github/lordduk/reed/android/ReadingService.kt) 声明本地媒体播放，统一使用媒体用途和语音内容类型。保留音频焦点、睡眠定时、通知及旧系统兼容处理。
- [离线语音引擎](../crates/tauri-plugin-reed-android/android/src/main/java/io/github/lordduk/reed/android/AndroidTtsEngine.kt) 用 [synthesizeToFile](https://developer.android.com/reference/android/speech/tts/TextToSpeech) 合成短音频，[AndroidSpeechClip](../crates/tauri-plugin-reed-android/android/src/main/java/io/github/lordduk/reed/android/AndroidSpeechClip.kt) 交给 Reed 自己的 MediaPlayer 播放。私有缓存文件使用随机名称，提交后立即解除目录关联，靠打开的文件描述符完成读写，释放时关掉文件和播放器。实现依据见 [AOSP TextToSpeech](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/core/java/android/speech/tts/TextToSpeech.java)。
- [队列](../crates/tauri-plugin-reed-android/android/src/main/java/io/github/lordduk/reed/android/SpeechQueue.kt) 每批最多 120 个 UTF-16 代码单元，避开代理对中间位置。只预备下一段，当前段播放结束才推进进度。[播放状态机](../crates/tauri-plugin-reed-android/android/src/main/java/io/github/lordduk/reed/android/SpeechPlayback.kt) 过滤过期回调，播放中暂停保留播放器。跳段、修改语速、取消和超时会回收对应资源，预合成失败不会跳过正文。
- [前端听书控制器](../src/lib/reader/androidSpeech.ts)在定时结束或系统停止时对齐本次会话最后的朗读块。通知在后台到达时，等正文可见再定位。服务不存在时，原生同步返回 `-1` 表示未知位置，避免误跳到开头。手动停止、换书和已跟读的段落不会触发再次滚动。见[定位回归](../tests/android-speech.test.ts)。

### 如何复验

在专用测试设备上打开足够长的书，开始听书。需要可用的离线音色和 PATH 中的 adb。以下命令使用设备序列号，第一条只读，第二条会实际暂停再恢复。

```sh
node scripts/verify-android-media.mjs --serial <SERIAL>
node scripts/verify-android-media.mjs --serial <SERIAL> --exercise
```

[检查脚本](../scripts/verify-android-media.mjs)要求系统当前接收者为 Reed，并且该会话 UID 只有一条正在播放的朗读音轨。主动模式走全局 `cmd media_session dispatch`，要求同一会话的状态和音轨数依次变为 `PAUSED / 0`、`PLAYING / 1`。若有活动的系统优先会话、选中其他应用、会话变化或系统输出格式无法解析，停止检查。回归用例见 [android-media.test.ts](../tests/android-media.test.ts)。

亮屏桌面另测 `input keyevent 127`、`126` 和 `85`。息屏时普通 `input keyevent` 曾被系统因无焦点窗口丢弃，息屏分别用系统全局媒体分发和虚拟输入设备复验。模拟器没有音频输出，无法据此判定扬声器音质、实际蓝牙按键或真实蜂窝来电表现。

## 2. 设备验证

使用独立 Google APIs x86_64 模拟器，经系统原生桥运行 ARM64 包。数据均为本地生成的测试文档。模拟的 16 KiB 环境和真机内核有区别，参见 [Android 16 KiB 测试说明](https://developer.android.com/guide/practices/page-sizes)和 [Android 团队对 x86_64 模拟的说明](https://android-developers.googleblog.com/2024/08/adding-16-kb-page-size-to-android.html)。

### 升级与数据隔离

1. 在 Android 15、4 KiB、WebView `124.0.6367.219` 上安装 `1.9.1 / 1009001` 的 M5.0 调试包。两次分享同一份 Markdown，得到 `Legacy.md` 与 `Legacy (2).md`。两个文件 SHA-256 相同。只给第一本添加收藏、书签及第 6 段的笔记 `RCUpgrade191`，进度约 5%。从旧版状态和笔记文件确认已写盘。
2. 用同一测试证书直接覆盖为修复全局停止定位前的 2.0.0 候选包，首次安装时间保持不变。冷启动显示书架 2 册。点“接着读”回到第 4 段附近，进度仍为 5%，原高亮、笔记正文、书签计数与收藏均保留。打开另一本时进度为 0%，批注和书签均为 0。
3. 同一旧调试包的 4 个 ELF 加载段均只按 4 KiB 对齐。在 Android 15、16 KiB 镜像上，旧版启动时加载 `libreed_lib.so` 失败。覆盖到本轮首个候选包后可以启动、开书、朗读。这里仅验证了安装和启动，旧版未能生成阅读数据。
4. 旧调试包界面没有书源管理入口，本次升级未覆盖既有书源凭据。正式基线仍是标签 `android-v1.2.2` 对应的 `1.9.1 / 1009001` 正式 APK，证书与测试包不同。
5. 在升级后的 2.0.0 中，使用无实际权限的占位令牌与 `.invalid` 保留域名保存 OPDS 登录设置，再用同一 APK 覆盖安装。进程更换后仍能加载书源。保留登录设置时，更换域名被拒绝并提示清除或重新登录。主动清除凭据后可以改址，书源列表显示新地址。两个保留域名都按预期提示解析失败。这一项只验证本地流程。
6. 最后覆盖为第 5 节 APK，仍有两本旧书。打开标星的书，进度 5%，第 6 段的高亮和笔记 `RCUpgrade191`、1 条书签均保留。另一本书经过之前的独立听书测试，进度 1%，批注 0、书签 0。关闭进程再以普通启动入口重开，回到书架，无遗留听书服务或会话。

### 媒体键和连续播放

**修复过程中的实测。** 首个候选包在 Android 16、16 KiB、WebView `133.0.6943.137` 上由系统选中 `io.github.lordduk.reed/ReedSpeech/…`，正在播放的 MediaPlayer 和会话同属 UID 10213。与 Batch 5 直接分发失败的现象形成对照。

- 亮屏桌面暂停、恢复、切换播放状态通过。暂停时前后跳段保持暂停。息屏下用系统全局媒体分发测试暂停、恢复、播放切换和 `headsethook` 均通过。
- 临时失焦和允许混音降音量的焦点请求让朗读暂停，焦点归还后恢复。用户在打断期间又按了暂停时保持暂停，永久失焦后也需手动恢复。
- 长段落以 1.75 倍速暂停后沿用原播放器恢复。新旧 Activity 重叠交接后，原进程和媒体会话继续推进。快速前后切换、标点和表情、自然结束、主动停止均做过回归。停止后核对前台服务、会话和唤醒锁已释放。
- 在上述检查后补上了超时预合成的取消处理，并修正了桌面启动判定。随后验证了下列中间包（SHA-256 前缀 `6a4b51520055`），发现息屏结束时还有位置回退的问题。

| 定位修复前环境 | 实测结果 |
| --- | --- |
| Android 15，4 KiB，WebView 124 | 升级后的 APK 在前台、桌面和息屏均可暂停与恢复。15 分 16 秒内 17 次息屏取样，同一进程、同一会话、每次恰有一条活动朗读音轨，从第 4 段推进到第 65 段。随后暂停、下一段、上一段、恢复为 65 → 66 → 65，跳段期间无音轨。播放切换和耳机键各两次均生效。全局停止后会话与前台服务消失，解锁却回到约 1% 的原阅读位置。 |
| Android 17，16 KiB，WebView 145 | 15 分钟定时期间息屏朗读到第 93 块。定时设置和唤醒锁释放时间为 12:25:44 和 12:40:44。采样脚本在第 900.1 秒跨越了服务退出，触发一次非原子快照断言。单独复查无活动音轨、服务、会话、通知或锁，解锁后看到末段。后续定时检查在到点时重新核对会话。 |

### Android 17 回归与长测

以下三组使用定位修复后的候选包（SHA-256 前缀 `f6cd6a9120de`）。此后又修改了 Rust 批注恢复逻辑。读数包含标题，测试文档第 26 个朗读块对应第 25 个正文段落。

| 环境 | 实测结果 |
| --- | --- |
| Android 17，16 KiB，WebView `145.0.7632.218` | 普通启动进入书架。前台、桌面、息屏均可全局暂停与恢复。桌面 127、126、85，息屏切换键、上下段及耳机键分发通过。另在息屏时暂停，从第 2 块连续前进到第 26 块，恢复后全局停止。服务、会话和唤醒锁释放，解锁后定位到对应正文，进度 5%。重启进程后从书架点“接着读”，相同段落和进度保留。另选“本章完”，在 5 个朗读块中停在第 3 块，未进入第 4 块的下一章标题。 |

### 媒体键交接和通话中断

在 Android 17 上用另外两个本地测试应用验证，均未打入 Reed。第 5 节 APK 再次验证了两个播放器的焦点交接、临时来电结束后恢复和通话期间主动暂停后不自动续播。

- 另一个应用暂时借用音频焦点，Reed 暂停，收回焦点后恢复。另一个应用持有独立会话开始播放时，Reed 变为暂停，活动音轨降为 0。系统只向该应用分发暂停和播放。检查脚本检测到接收者变化，未向它发键。另一个应用退出后系统接收者为空，Reed 保持暂停。在阅读页手动恢复后，系统重新选中原 Reed 会话，全局暂停与恢复再次通过。
- 通过 Android [自管理 ConnectionService](https://developer.android.com/reference/android/telecom/ConnectionService)模拟本地来电。测试应用只申请 `MANAGE_OWN_CALLS`，未拨打真实电话。接通时 Reed 暂停，活动朗读音轨为 0，结束后恢复到 1 条。通话期间向原来的 Reed 会话定向发出暂停，挂断后维持 0 条音轨。手动按全局播放后恢复，暂停和恢复再次通过。
- 系统优先会话激活时，普通媒体键接收者字段仍可显示 Reed，但系统日志明确拒绝普通 shell 向最高优先级会话发键。此时主动脚本会在发键前退出。上述通话期间的定向暂停单列，不计作全局暂停通过。
- 在朗读第 254 个块时外部打开另一本测试文档，原播放会话、服务和唤醒锁释放。新文档回到自己原有的 99% 进度。重开听书后，在系统最近任务中划掉 Reed，媒体会话、服务、活动通知和唤醒锁均清除。

### 定时与资源

Android 17 使用 Google TTS `20251028.02_p2.827711934`。先设 15 分钟后取消，再设 60 分钟。息屏期间 67 次取样，PID、会话均未变化，每次只有一条活动朗读音轨，朗读块从第 25 块推进到第 249 块。取消的计时未误触发。约第 3,600 秒确认前台服务、通知、会话、唤醒锁和活动朗读音轨全部消失。解锁后看到第 248 个正文段落，进度 50%。

- 约第 6、15、30 和 59 分钟的进程 PSS 分别为 183.5、181.1、181.1、185.7 MiB。每次均为 1 个 Activity、1 个 WebView。单轮测量不足以排除缓慢泄漏。
- 一次 `AudioFlinger` 取样中，同一音轨的帧计数在 2.07 秒内增加 49,504 帧，与 24 kHz 采样率相符。音轨在推进，实际音质仍需要真机试听。

### Android 15、16 KiB 的未决崩溃

首个候选包在 WebView `124.0.6367.219` 上能选中会话，亮屏后台与息屏的全局暂停和恢复都通过。两次进程分别在 174 秒、571 秒时崩溃，前台和息屏各一次。`MemoryInfra` 线程收到 SIGTRAP，`libmonochrome_64.so` 的前两帧偏移相同，分别为 `0x3edc194` 和 `0x290912b`。上轮[不含 Reed 的最小对照程序](audit-2.0.0-fix-plan.md)也曾复现。现有证据不足以确定根因，保留发布前复测项。

**第 5 节 APK 的同机对照。** Google APIs Android 15、16 KiB，Google TTS `20240319.00_p0.617183227`，测试书 `Duration.md` 共 501 个朗读块。两次均从第 2 块设置 15 分钟定时，切至桌面并息屏。

- WebView `124.0.6367.219` 的系统选中会话和全局暂停、恢复均通过。息屏第 418.9 秒取样仍在第 22 块。应用进程存活 505 秒后，系统记录 `APP CRASH (NATIVE)`。同为 `MemoryInfra`、`SIGTRAP` 和上述两个栈帧，未能完成定时。
- 在同一临时镜像中经系统安装程序更新至 `145.0.7632.218`。该独立组件来自本次 Android 17 测试镜像，已验签。核对系统 WebView 选择、设备上 Reed APK 的 SHA-256、首次安装和更新时间，确认仅替换 WebView，未重装或清空 Reed，语音引擎版本也相同。
- WebView `145.0.7632.218` 同样通过前台全局暂停和恢复，息屏第 242.4 秒取样仍在第 14 块。进程存活 332 秒后发生原生崩溃，线程仍是 `MemoryInfra`，信号仍是 `SIGTRAP`。前两帧位于 `libwebviewchromium.so` 的 `0x730fc19`、`0x730fdbf`。仅升级 WebView 没有消除该现象。

**独立对照方法。** 在上述同一台 16 KiB 模拟器上保留 WebView 145。两个测试应用的目标 SDK 都是 37，均未申请权限。Activity 只加载一个空操作的原生库来选定 ABI，再创建 WebView 用 `loadDataWithBaseURL` 显示每秒更新一次的本地计数器，不包含 Reed、Rust、Tauri、媒体会话或 TTS。用 `dumpsys activity processes` 确认前台与冻结状态。仅在后台冻结时存活不计入稳定运行时长。

- 镜像为 `emu64xa16k:15/AE3A.240806.043/12960925`。系统报告 `arm64-v8a` 对照进程存活 448 秒、`x86_64` 对照进程存活 510 秒。两项均包含后台和冻结时间。两次最终退出时应用在前台，均为 `APP CRASH (NATIVE)`。
- 两者都在 `MemoryInfra` 收到 `SIGTRAP`，WebView 库的前两帧和构建标识与 Reed 一致。该环境中不运行 Reed、也不经 ARM 指令集转换即可触发同一现象。尚不能确定根因或据此推断 ARM64 真机结果，保留发布前复测项。
- 在此镜像再次冷启动后，桌面全局暂停成功，恢复检查时已无目标会话。系统记录进程存活 27 秒，仍为上述原生崩溃。本轮桌面序列未完成，不计为通过。

### 最终候选包的息屏线控验证

使用第 5 节 APK，在独立测试镜像中打开本地 `Duration.md`，切到桌面并息屏。除 `cmd media_session dispatch` 外，又按 [AOSP uinput 测试说明](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/cmds/uinput/README.md)注册临时 USB 输入设备。读取镜像的 `Generic.kl` 核对按键映射。确认系统选中 Reed 且只有一条活动朗读音轨后，通过虚拟设备依次按下、松开以下按键，每次同步输入并检查接收者、UID、播放状态、活动音轨数、段落和屏幕状态。测试结束后注销设备。

| Linux 按键码 | 核对结果 |
| --- | --- |
| 201 | 暂停，同一会话，活动朗读音轨为 0 |
| 163、165 | 下一段、上一段各一次，段号加一再还原，保持暂停且无活动朗读音轨 |
| 200 | 播放，同一会话，活动朗读音轨恢复为 1 |
| 164 两次、226 两次 | 播放切换和耳机键分别完成一次暂停、恢复。活动朗读音轨按 0 → 1 → 0 → 1 变化 |

最终 APK 在四个环境各完成上述 8 次按键，共 32 次，全程息屏。Android 15 的两个镜像和 Android 16 均由第 2 块跳到第 3 块再回到第 2 块。Android 17 为 255 → 256 → 255。Android 15 的 16 KiB 环境使用 WebView 145 重开新会话做此项，单次按键序列通过与长测崩溃分开记录。

Android 15、4 KiB 和 Android 16、17 的 16 KiB 环境另通过前台全局暂停、恢复，桌面 127、126 和两次 85，息屏全局暂停、上下段、恢复及两组切换键复验。Android 17 在暂停时从第 255 块连续跳到第 268 块，再直接全局停止，解锁后显示第 267 个正文段落和 53% 进度。

另用耳机与麦克风开关事件模拟插拔。该镜像的 `WiredAccessoryManager` 收到了两次状态变化，但音频策略报告缺少 `AUDIO_DEVICE_OUT_WIRED_HEADSET` 硬件模块，未能建立有线输出。不能据此确认拔出后自动暂停或防止外放。

全局停止会结束会话。Android 16 在息屏时暂停，从第 2 块跳到第 20 块，恢复后再全局停止。会话和唤醒锁释放，解锁后第 19 个正文段落在视野中间，进度 4%。此时重新从菜单点听书，按[首个可见段落](../src/lib/reader/speechFollow.ts)开启新会话，实测从第 18 块开始。要接着当前音频位置播放，应使用暂停和恢复。

Android 15、4 KiB 的升级环境同样从第 2 块连续跳到第 46 块，恢复并全局停止。解锁后第 45 个正文段落位于视野中间，进度 9%，两本旧书在覆盖安装后仍保留。

同一 Android 15、4 KiB 环境，展开系统通知面板并点按媒体卡片。暂停后按下一段、上一段，卡片与会话均为 84 → 85 → 84，始终无活动朗读音轨。点播放后恢复 1 条，点通知标题回到第 84 块，对应第 83 个正文段落，界面高亮和悬浮栏一致。停止后无残留会话。

### 蓝牙模拟链路

使用 [Google Bumble 0.0.236](https://pypi.org/project/bumble/0.0.236/) 的 [Android netsim](https://google.github.io/bumble/transports/android_emulator.html) 传输，仅连接本次模拟器的回环端口。临时耳机声明 A2DP SBC 接收与 AVRCP 控制功能。系统配对后确认其为活动音频输出。耳机端只统计测试语音的 RTP 包数及有效载荷字节数，不保存音频，不使用真实无线电。

**Android 16、16 KiB，最终 APK**

- 亮屏和息屏分别从耳机端发送暂停、下一段、上一段、播放。四种按键的按下和松开都收到 `ACCEPTED`。亮屏朗读块为 132 → 133 → 132，息屏为 133 → 134 → 133。暂停跳段保持 0 条活动音轨，播放后恢复到 1 条。耳机端在两轮恢复后均继续收包。
- 另在息屏第 134 块暂停约 13 秒，活动音轨及唤醒锁释放，段号保持不变。等待音频通道挂起后，两次相隔约 2.6 秒的取样均为 3,421 个包。按播放后继续同一段，约 2.2 秒内收到 115 个新包。
- 耳机主动断开时，系统在 15:15:30.821 发出 `ACTION_AUDIO_BECOMING_NOISY`，播放器在 15:15:30.836 暂停，Reed 在 15:15:30.856 释放唤醒锁。15:15:31.923 系统报告切回扬声器。约 23 秒后仍为暂停，显式全局播放后恢复，再次全局暂停、播放、停止通过。时间取自本轮模拟器系统日志，不能推断真实耳机延迟或断开时是否会短暂外放。

**Android 17、16 KiB，最终 APK**

亮屏、息屏各用 AVRCP 发送同样四种按键，按下与松开均被接受。亮屏 2 → 3 → 2，息屏 3 → 4 → 3。两组均核对到暂停无音轨，播放后恢复 1 条且耳机端继续收包。

## 3. Windows 启动和文件转交

Windows 命令行指定文件冷启动时，后端已经读入文件，前端却因没有二次启动事件令牌而留在书架。此时再打开第二个文件，会走书架导入流程。修复后，[启动快照](../src-tauri/src/commands/bootstrap.rs)单独报告是否成功打开指定文件，[前端](../src/App.svelte)用它选择初始页面。事件令牌只用于去重。启动文件失败时，回退到示例或历史书不会冒充本次打开成功。保留原有窄屏桌面恢复策略和 Android 首页策略。

- 在仓内隔离数据和 WebView2 目录，以独立应用 ID 启动测试副本。原生窗口能响应，先后打开两份合成文档，正常关闭，窗口尺寸和最近记录写盘。
- 修复后，指定 `One.md` 启动，第二进程传入 `Three.md`。第二进程退出，首进程和窗口句柄保持不变，关闭后最近记录以 `Three.md` 开头。无参数启动后，第二进程传入 `Two.md`，文件加入书架，未抢占最近阅读。
- 单独的原生窗口测试副本记录到 Win32 错误 1409，`Ctrl+Alt+L` 已被占用。在该窗口内合成按键，应用内的备用处理可锁定和解锁。点击穿透设置开启时，唤回窗口可以解除锁定。原生查询显示锁定时不可调整大小，解锁后恢复。另做 12 次连续切换及重置，进程正常退出。直接调用设置命令时按返回快照核对，界面按键和系统唤回分别检查页面及原生状态。测试用的页面和日志接口只存在于隔离副本。
- 该环境退出时仍提示移除托盘图标失败。对照已锁定的 `tray-icon 0.27.0` 源码，提示出自 `Shell_NotifyIconW(NIM_DELETE)` 返回失败。桌面系统范围快捷键、托盘交互和实际鼠标穿透保留人工复验。
- Windows 便携包和安装包来自正式应用 ID 的独立 Release 构建。已排除测试 ID 和数据目录标记，核对桌面程序和 Android 原生库包含同一前端入口。

## 4. 自动化和构建复查

| 项目 | 结果 |
| --- | --- |
| `npm run verify` | 批注回滚修复后连续两轮全部七项通过。每轮 Svelte 0 错误、0 警告，测试类型检查通过，前端 48 个文件 558 项通过，Vite 生产构建、Rust 格式、严格 Clippy 通过。Rust 569 项通过，另有 1 项需显式启动的大书架基准。 |
| 实验功能与交叉编译 | `reed-sources` 开启 `legado-js` 后 56 项单元、3 项集成测试通过。桌面实验功能、Android ARM64 默认与实验功能三组工作区全目标严格 Clippy 通过。 |
| Android 原生逻辑 | `ReaderRuntimeTest`、`SpeechQueueTest` 和 `SpeechPlaybackTest` 在 JVM 与 Android 15、17 的 ART 上通过，覆盖计时、回调乱序、暂停续播、预合成失败、资源释放和临时文件回收。文件解除目录关联的检查在 ART 执行，Windows JVM 跳过该项。 |
| 书源认证 | [本地 HTTPS 测试](../crates/reed-sources/src/http/tests/https.rs)使用临时生成的测试证书。OPDS Bearer、WebDAV Basic、RSS Cookie 鉴权及清除凭据后的 401 通过。两个下载文件均能解析为 EPUB，RSS 正文正确。跨站跳转及跳回原站均未重发原凭据，证书主机名不符时拒绝连接。测试信任根只在测试进程使用。尚未连接外部认证服务。 |
| Android 构建 | 复核隔离构建副本的 148 份相关源码和配置，147 份逐字节一致。`src-tauri/Cargo.toml` 仅按移动端构建要求增加 `staticlib` 与 `cdylib` 两种库类型。全部 454 份前端产物与最终工作区构建一致。应用 ID、版本、编译与目标 SDK 37、ARM64、`debuggable=false`、原生库未压缩、ZIP 对齐、4 个 ELF 加载段的 16 KiB 兼容性、SourceVault JNI 和备份规则均通过。用正式校验模式与上一版正式 APK 比较，测试证书被正确拒绝。 |
| Windows 构建 | x64 GNU Release，两种包的产品和文件版本均为 2.0.0。便携 ZIP 的三个文件逐个核验大小与 SHA-256。NSIS 通过项目的 Tauri CLI 打包，关闭更新签名产物生成。安装脚本含当前用户模式、六个扩展名的关联和卸载逻辑。从压缩负载逐字节核对主程序、WebView2Loader.dll 和示例文档，主程序仅带 Tauri 预期的三字节安装类型标识变更。未在用户系统运行安装程序。 |

[JVM 脚本](../scripts/check-android-runtime.sh)已接入 [Android 推送与 PR 检查](../.github/workflows/android.yml)及[两条 APK 工作流的打包前检查](../scripts/check-android-build.sh)。[GitHub 托管的 Ubuntu 26.04 镜像](https://github.com/actions/runner-images/blob/main/images/ubuntu/Ubuntu2604-Readme.md)提供 Kotlin。已用 Git Bash、[Kotlin CLI](https://kotlinlang.org/docs/command-line.html) 2.5.0 和 JDK 17 在本地复跑，并检查了 5 份工作流的 YAML 和 Android 任务配置。没有触发远程 CI。Kotlin 提示 `PickerResult.kt` 有一处多余的安全调用。

本机 MinGW 链接部分测试程序时提示资源清单重复。生成本地便携版时仅对该程序的链接命令移除 GCC 附加的默认清单，核对输出只保留一个 Tauri 应用清单。未改全局工具链。Vite 仍有依赖注解和分块大小提示。

### 批注恢复中断

一次全量检查中，注入写入失败后，首个批注文件仍含新增批注。旧用例单独重跑 130 轮没有复现，原断言也没有保留底层错误，无法断定该次失败的原因。已加强断言，使后续失败报告具体的回滚错误。另以两种确定条件重现回滚中断，均先验证旧逻辑失败，再复验修复。

- 在第二个文件写入前进行外部修改。旧逻辑会检查尚未写过的文件，因内容不符而放弃撤销首个写入。现在只撤销本次可能写到的文件，外部修改原样保留。进程重启时仍核对整个恢复日志。
- Windows 上短时间打开批注文件并禁止替换，使回滚报告拒绝访问。现在仅在回滚遇到 Windows 错误码 5、32、33 时短暂重试。整次回滚累计最多等待 310 毫秒，每次重试重新校验目标路径和文件内容。持续占用时保留日志并暂停写入。关闭句柄后，如果内容被他人修改，重启恢复也不会覆盖外部修改。
- [实现与测试](../crates/reader-core/src/annotations/restore.rs)覆盖还原原文、删除新增文件、持续锁定、冲突保护及解决后重启恢复。原失败用例单独再跑 160 轮、9 项恢复用例整组再跑 40 轮，均通过。

### 大书架基准

[Windows 调试基准](../scripts/bench-large-shelf.mjs)创建 1,000 本独立书、20 个文件夹，共 2,000 个候选项。每轮 20 次书架冷会话，每次切书 50 次。冷会话不含进程和 WebView 启动时间。第一轮与模拟器并行，第二轮在批注回滚修复后、关闭模拟器的情况下执行。各列均为中位数 / P95。两次负载不同，不作为版本提速依据。模拟界面耗时来自 Vitest，进程峰值为 Rust 测试进程，均不代表真机渲染性能。

| 指标 | 每轮样本 | 第一轮 | 最终复测 |
| --- | ---: | ---: | ---: |
| 书架冷会话（毫秒） | 20 | 936.223 / 1008.262 | 879.259 / 958.228 |
| 切书（毫秒） | 1000 | 15.002 / 18.217 | 14.047 / 20.033 |
| 首搜（毫秒） | 20 | 1451.695 / 1525.467 | 1376.729 / 1524.019 |
| 取消后后台释放（毫秒） | 20 | 0.69 / 1.125 | 0.597 / 1.196 |
| 桌面模拟界面停止更新（毫秒） | 20 | 0.406 / 1.263 | 0.397 / 0.615 |
| 移动模拟界面停止更新（毫秒） | 20 | 0.481 / 1.166 | 0.862 / 2.288 |
| 测试进程峰值（MiB） | 20 | 25.449 / 25.531 | 25.971 / 26.059 |

### 复验命令

以下从项目根目录执行。Android 交叉检查需要已经配置的 NDK 和 `aarch64-linux-android` 编译环境。JVM 示例使用 Bash、JDK 和 Kotlin 命令行工具。

```sh
npm run verify
node scripts/bench-large-shelf.mjs
cargo test --locked -p reed-sources --features legado-js
cargo clippy --workspace --all-targets --locked --features reed-sources/legado-js -- -D warnings
cargo clippy --target aarch64-linux-android --workspace --all-targets --locked -- -D warnings
cargo clippy --target aarch64-linux-android --workspace --all-targets --locked --features reed-sources/legado-js -- -D warnings

bash scripts/check-android-runtime.sh
```

## 5. 本地候选产物

目录为 `target/stabilize/rc-2.0.0/`。以下文件只供测试。摘要另存于同目录的 `SHA256SUMS.txt`。清理构建目录会删除这些文件。

| 文件 | SHA-256 |
| --- | --- |
| `Reed-2.0.0-rc-test.apk` | `de9830c2baba9c7c072026c37962005a4e7a2a0a18585a64eccf6c31fbb64449` |
| `Reed-2.0.0-windows-x64-rc-test.zip` | `21d7ddd56c1aa7eec6bb46056a5a82d81a36d6cbb20832cdc812649af2f18bf0` |
| `Reed-2.0.0-windows-x64-rc-test-setup.exe` | `76db3f91fa08129cc135e3572c3112b05ef20b812eba55c318ff9d1a11b52538` |

### 发布前仍需完成

1. 在 ARM64 16 KiB 真机上连续听书至少 30 分钟，覆盖亮屏、切后台、息屏、返回阅读和跨章。记录页大小、系统、WebView、TTS 版本和进程退出信息。核对实际出声、段间衔接、来电、中断后手动暂停、蓝牙和有线耳机线控。若复现原生崩溃，保留同系统最小对照和堆栈，暂停发布。
2. 用正式证书构建 Android 包，运行下方校验。由真实上一版覆盖升级，核对首页、阅读记录、批注与凭据。测试包无法覆盖正式版，请勿为安装测试包卸载承载用户数据的正式应用。
3. 在可还原的 Windows 桌面环境，用计划发布的工具链验证正式安装、旧版覆盖、文件关联、托盘、快捷键和卸载。签署并验证更新产物后再生成线上更新清单。
4. 使用授权的外部测试账户抽检 OPDS、WebDAV、RSS，覆盖登录、下载、撤销凭据和重启后读取。避免把真实凭据写入日志或测试记录。

```sh
node scripts/verify-android-apk.mjs <BUILD_TOOLS> <SIGNED_APK> release <PREVIOUS_APK>
```
