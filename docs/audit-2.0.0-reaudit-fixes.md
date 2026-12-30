# Reed 2.0.0 二次复核与 Batch 5 稳定性收尾

2026-12-30 · [Batch 1–4 记录](audit-2.0.0-fix-plan.md) · 保持双端 `2.0.0`，Android `versionCode 2000000`。

**后续进展**　参见 [2.0.0 RC 检查记录](release-2.0.0-rc.md)。下文保留 Batch 5 当时的实测结果，包含修复前全局媒体键未生效的对照。

## 一、范围与证据

原复核列出 2 个 P1、10 个 P2 和 8 个 P3。沿用原编号。外部临时浏览可能被当成永久入库，改变用户书架，因此将 **P2-8 提升为 P1**。本批已修复 3 个 P1、9 个 P2，另落实 6 个 P3。P3-3 和 P3-6 暂缓。当前产物仅供测试，[发布前检查](#三验证与发布边界)仍有设备和签名项目。

- 基线为 Batch 4 后的工作树。复核时重跑前端 47 文件、530 项通过。独立定向测试覆盖了进度重试、折叠定位、RTL 点击、弹窗、剪贴板、启动请求、欢迎页和书架 IPC。使用模拟布局和原生桥的结果仅说明对应应用逻辑。
- 上轮记录为 Rust 默认 557 项通过、1 项大书架基准忽略，实验功能 `reed-sources --features legado-js` 56 项通过。另有 ARM64 交叉检查和测试签名 APK 校验。旧包未压缩原生库、ZIP 与 ELF 对齐和 JNI 签名的结果不能替代本批验包。
- 初审时 Android 生命周期交错、字体回传、系统音色拒绝和解析资源竞争主要来自代码路径。本轮用可重复的时序测试和模拟器区分实际触发的故障与潜在风险。重叠启动时确实观察到一次进程退出，不代表每次重开都会失败。没有证据表明两条规则必然造成永久阻塞。

## 二、执行顺序与验收

### B5.1 · Android 生命周期和外部请求

| 原编号 | 优先级 | 修复设计与验收 |
| --- | --- | --- |
| P1-1 | P1 | 处理 Android 的 `ActivityRequested`，在旧窗口退出前给新 Activity 创建独立标签的本地 WebView。复用原导航限制和移动端最小权限。插件交接显式清理旧实例的选择器、排队任务、选区和音色探测。覆盖两种先后顺序、重复通知、旧生命周期事件、朗读接管和正常退出。 |
| P2-7 | P2 | 旧字体请求结束时释放单一许可。自动恢复最多等待许可 5 秒，超时保留未消费结果，下次显式选择先接收回传。验证并发、取消、重新选择、偏好变化。 |
| P2-8 | **P1** | 保留每次 VIEW、SEND、SEND_MULTIPLE 的动作和 URI。覆盖插件加载前、JS 监听前和启动消费中的新请求。最新导航决定临时浏览，分享独立、有序且不重复。用 VIEW + VIEW、VIEW + SEND、SEND + VIEW 和过期导航验证，比较最终书架条目。 |
| P2-9 | P2 | 首选音色缺失时已有候选选择。补齐候选存在但设置失败时的离线回退，按偏好、系统默认、中文和其他本地音色去重，最终只回退已确认支持离线的语言。区分属性、音色、语速错误。 |

### B5.2 · 书源、导入和系统备份

| 原编号 | 优先级 | 修复设计与验收 |
| --- | --- | --- |
| P1-2 | P1 | 使用与匹配器一致的 CSS 分词，检查转义、嵌套和函数数量。拒绝 `:has()`、`:has-text("x")`、`:contains("x")` 和无参数的 `:only-text`。先验证样例可由 `dom_query 0.30.0` 解析，再断言规则策略拒绝。保留常规转义、属性文字和列表选择器。旧规则受限后仍可编辑、删除，不影响其他书源。解析工作真正结束才归还许可。 |
| P2-6 | P2 | 统一修剪交替出现的点和空白，覆盖路径、元数据、截断、推断扩展名、隐藏词典及空标签。保留中文、合法内部点号、受支持扩展名与保留名防护。验证实际生成文件名。 |
| P2-10 | P2 | 旧版备份规则和新版云备份均排除 `dictionaries`，新版设备直传保留。验证规则归属及自动备份与本地恢复的边界。[Android 云备份额度](https://developer.android.com/identity/data/autobackup)为每应用每用户总计 25 MB。 |

### B5.3 · 阅读连续性与界面交互

| 原编号 | 优先级 | 修复设计与验收 |
| --- | --- | --- |
| P2-1 | P2 | A 重试时 B 失败，旧逻辑返回 B 的错误但漏重试。`flush` 只补试未覆盖且仍有效的失败快照，等待结果。保留持续失败提示、重置、改名、移除和更新快照优先级。 |
| P2-2 | P2 | 仅当展开折叠确实改变布局时同步废弃段落与标题索引，滚动和分页跳转都能展开祖先。测试立即定位、重排以及长章节几何读取上限。 |
| P2-3 | P2 | 双边前进的单手模式不再随 RTL 反转，标准分区仍镜像，中央工具栏和纯滑动不变。保留双击缩放和系统边缘手势。 |
| P2-4 | P2 | 摘录状态单独控制音量键原生拦截和应用层处理，不能用会卸载选区组件的条件。弹窗或浮层只处理自己有权响应的 Escape。验证草稿留存、关闭后恢复翻页、原生顶层优先和底层自身正常关闭。 |
| P2-5 | P2 | 书源规则导出使用统一复制工具，区分配置与权限错误。临时控件放在当前模态窗口内，清理并恢复焦点。验证异步复制拒绝、回退成功和双重失败。 |

### B5.4 · P3 取舍

| 原编号 | 决定 | 验收重点 |
| --- | --- | --- |
| P3-1 | 加固 | 区分损坏状态丢失的旧回执和本会话已确认的新提交。先保护遗留批注与连载日志，再验证本次提交成功但清理失败时重试、重启的行为。 |
| P3-2 | 加固 | 封面工作实际退出才释放并发许可，取消等待不超出 6 个工作。 |
| P3-3 | 暂缓 | 未发现共享 TLS 缓存导致 HTTP 凭据串用的证据。保留现有来源校验，独立评估匿名隔离需求。 |
| P3-4 | 加固 | 转换脚本编译移出书源互斥区，配置、端点与凭据仍取自同一快照，覆盖实验功能。 |
| P3-5 | 修复 | 桌面已有书架不再闪现欢迎页。初始化结束后，空书架和失败提示按原流程呈现。 |
| P3-6 | 暂缓 | Windows 与 Android 使用现行 IPC 地址。其他平台预览按其协议和实测单独配置，不扩大双端 CSP。 |
| P3-7 | 加固 | APK 原生库须以 STORED 存储。验包兼顾 ZIP、ELF、JNI 以及签名检查。SDK 预检查与验包实际所需的 aapt2 或 aapt、apksigner.jar 保持一致。 |
| P3-8 | 修复 | 桌面状态面板打开时删除目录只查询一次，仍记住离线目录的上次刷新。移动端不请求桌面监听。 |

## 三、验证与发布边界

Windows 新测试优先使用规范化的临时路径，短路径别名专项测试例外。验证时使用仓内临时目录。每组验证实际结果和关键失败路径，完成后运行以下检查，失败先排查后重跑。

```powershell
$tmp = Join-Path (Get-Location) 'target\.tmp'
New-Item -ItemType Directory -Force -Path $tmp | Out-Null
$env:TEMP = $tmp; $env:TMP = $tmp; $env:TMPDIR = $tmp
npm run verify
node scripts/run-cargo.mjs test -p reed-sources --features legado-js --locked
node scripts/run-cargo.mjs clippy --workspace --all-targets --locked --features reed-sources/legado-js -- -D warnings
node scripts/run-cargo.mjs clippy --target aarch64-linux-android --workspace --all-targets --locked -- -D warnings
node scripts/run-cargo.mjs clippy --target aarch64-linux-android --workspace --all-targets --locked --features reed-sources/legado-js -- -D warnings
node scripts/bench-large-shelf.mjs
git diff --check
git diff -- src-tauri/gen/schemas/
```

`npm run verify` 含 Svelte、测试类型、前端测试、Vite 生产构建、Rust 格式、严格 Clippy 和默认测试。Android 交叉检查需预先配置 SDK、NDK 和 Rust 目标，实验功能另需为 bindgen 配置 libclang 和目标头文件。JVM 时序测试可在装有 Kotlin 编译器和 JDK 的环境单独运行。

```powershell
$plugin = 'crates/tauri-plugin-reed-android/android/src/main/java/io/github/lordduk/reed/android'
$sources = 'ReaderPluginBinding','PickerResult','ReaderRequests','OfflineVoices','SpeechQueue' |
  ForEach-Object { "$plugin/$_.kt" }
kotlinc @sources tests/android/ReaderRuntimeTest.kt tests/android/SpeechQueueTest.kt -include-runtime -d target/reader-tests.jar
java -cp target/reader-tests.jar io.github.lordduk.reed.android.ReaderRuntimeTestKt
java -cp target/reader-tests.jar io.github.lordduk.reed.android.SpeechQueueTestKt
```

正式发布前仍需完成以下检查。

1. 复测[上轮记录](audit-2.0.0-fix-plan.md)中 Android 15 旧 WebView 的 MemoryInfra 异常。最小对照程序也曾触发，根因未定。使用 ARM64 16 KiB 真机长测，核对听书实际出声、锁屏、焦点切换、来电、耳机与蓝牙线控。
2. 使用正式证书签名并运行 `node scripts/verify-android-apk.mjs <BUILD_TOOLS> <APK> release <PREVIOUS_APK>`。在真机从 `android-v1.2.2`（`1.9.1 / 1009001`）升级，核对书架、批注、进度和凭据。本批没有执行正式签名、打标签或发布。
3. 在独立 Windows 配置下检查原生窗口、安装及升级。另用测试账户核对带认证的 OPDS、WebDAV 和 RSS。自动化使用本地数据，不能替代真实服务验收。

## 四、Batch 5 验收记录

### 4.1 自动化和构建

| 检查 | 最终结果 |
| --- | --- |
| `npm run verify` | 七项通过。Svelte 0 错误、0 警告，测试类型检查通过，前端 47 个文件 547 项通过，Vite 生产构建通过。Rust 格式与严格 Clippy 通过，默认测试 565 项通过，忽略的 1 项大书架基准另跑。 |
| 书源 | `legado-js` 55 项单元、3 项集成测试通过，工作区实验功能严格 Clippy 通过。[规则策略用例](../crates/reed-sources/src/rule_engine.rs)覆盖合法受限语法与普通转义，[配置用例](../crates/reed-sources/src/config.rs)覆盖旧规则隔离、编辑、重载。 |
| Android | ARM64 默认和 `legado-js` 两组工作区全目标严格 Clippy 通过。[ReaderRuntimeTest](../tests/android/ReaderRuntimeTest.kt) 和 [SpeechQueueTest](../tests/android/SpeechQueueTest.kt) 在 JVM 通过。用独立构建副本完成 ARM64 Release 打包，核对 142 个源码与配置文件及 454 个前端产物，均与最终工作区一致。 |
| 阅读与恢复 | [进度保存](../tests/position-sync.test.ts)、[弹窗与定位](../tests/review-app.test.ts)、[复制回退](../tests/source-lifecycle.test.ts)、[批注恢复](../crates/reader-core/src/annotations/restore.rs)及[封面取消](../src-tauri/src/commands/tests.rs)通过。覆盖在途失败、旧快照失效、回执清理失败重启和阻塞工作未退出时取消。 |

### 4.2 Android 实测

本轮使用独立 Android 16 模拟器，API 36，WebView `133.0.6943.137`，系统页大小 16,384 字节。x86_64 主机经 `libndk_translation` 运行 ARM64 包。测试书、字体与分享请求在隔离环境中准备。无音频输出，没有连接用户设备。

- **窗口交接**。仅修插件的中间包在新旧 Activity 交错时仍出现进程中止。旧窗口移除时，新 Activity 尚无对应的 Tauri 窗口。补上[宿主绑定](../src-tauri/src/lib.rs)与[插件交接](../crates/tauri-plugin-reed-android/android/src/main/java/io/github/lordduk/reed/android/ReaderPluginBinding.kt)后，以 `MAIN + LAUNCHER + 0x10008000` 单次和连续四次重建，日志中均有新建先于旧销毁，进程保持不变。另验证双击返回退到后台后迅速重开、外部文件打开及系统返回。
- **覆盖安装**。使用同一测试证书从 Batch 4 覆盖到最终包。书架保持 7 本，启动显示首页，继续阅读 `India` 回到第 4 段，前后均为 5%。此项不覆盖正式证书和跨版本数据迁移。
- **字体、批注与漫画**。字体选择器打开期间重建 Activity，回传后 `ReedFont.ttf` 被选中，再次打开选择器并取消后仍保留。PDF 音量键从第 1 页到第 2 页，打开摘录后双向音量键均保留页码与草稿，Escape 关闭后可翻到第 3 页。CBZ 右至左配合左手模式，左右各点一次从第 1 页到第 3 页，中央只切换工具栏。
- **听书**。切后台、回前台和重叠启动后，播放会话与控制条仍在。另一次熄屏、唤醒期间从第 17 段前进到第 20 段。熄屏定向控制 `ReedSpeech` 时观察到 `PLAYING → PAUSED → PLAYING`。全局媒体暂停键和 `cmd media_session dispatch pause` 均未暂停，系统报告 `Media button session is null`。音轨与会话分别属于 Google TTS 和 Reed，保留真机线控检查。
- **运行环境**。最终包未观察到上轮 Android 15 的 WebView 异常。模拟器日志另有系统 `/system/bin/traced` 进程中止，与 Reed 进程分开记录。

每组先停止测试应用，由本地内容提供方在同一次启动连续发送请求。下表使用最终安装包及一组全新书名。每次返回首页，核对新增条目和总数。

| 冷启动请求顺序 | 临时打开 | 仅新增到书架 | 书架总数 |
| --- | --- | --- | ---: |
| VIEW × 2 | NewBravo | 无 | 7 |
| VIEW → SEND | NewCharlie | NewDelta | 8 |
| SEND → VIEW | NewFoxtrot | NewEcho | 9 |
| SEND_MULTIPLE（两本）→ SEND → VIEW | NewJuliet | NewGolf、NewHotel、NewIndia | 12 |

### 4.3 大书架

Windows 调试构建单独执行[大书架基准](../scripts/bench-large-shelf.mjs)三轮。每轮 1,000 个独立文件、20 个目录、2,000 个候选，20 个冷会话各切书 50 次。合计 3,000 次切书均符合预期，过期请求被拒绝。第一轮与模拟器关闭过程有重叠，第二、三轮均在模拟器完全退出后运行。下表各列为中位数 / P95。

| 指标 | 每轮样本 | 第一轮 | 第二轮 | 第三轮 |
| --- | ---: | ---: | ---: | ---: |
| 冷会话（ms） | 20 | 846.50 / 938.12 | 939.30 / 1016.82 | 898.34 / 994.94 |
| 切书（ms） | 1,000 | 13.22 / 18.69 | 16.06 / 24.05 | 14.70 / 21.51 |
| 首次无命中检索（ms） | 20 | 1346.26 / 1592.32 | 1396.34 / 1611.59 | 1407.94 / 1456.98 |
| 取消至检索线程退出（ms） | 20 | 0.57 / 1.06 | 0.67 / 1.21 | 0.54 / 0.85 |
| 进程峰值内存（MiB） | 20 | 26.26 / 26.29 | 25.29 / 25.46 | 25.37 / 25.63 |
| 桌面组件停止更新（ms） | 20 | 0.34 / 0.76 | 0.53 / 0.88 | 0.44 / 1.71 |
| 移动组件停止更新（ms） | 20 | 1.04 / 1.91 | 0.93 / 1.71 | 1.37 / 1.95 |

冷会话不含进程和 WebView 启动。组件耗时在测试环境测量。[切书样本](../src-tauri/src/commands/tests/large_shelf.rs)为无历史进度的 Markdown。后两轮切书 P95 位于 Batch 4 两轮观测范围内。首搜 P95 有波动，第二轮较高，第三轮回到上轮区间。保留原始数据用于后续比较。

### 4.4 本地测试产物

产物保存在仓内 `target/stabilize/batch-5/`，校验值另存 `SHA256SUMS.txt`。构建目录不进版本控制，清理 `target` 会删除这些文件。

| 文件 | 核验结果 | SHA-256 |
| --- | --- | --- |
| `Reed-2.0.0-batch5-test.apk` | `io.github.lordduk.reed`，2.0.0 / 2000000，`debuggable=false`。测试签名与正式版不同。原生库 STORED、ZIP 对齐、4 个 ELF 加载段 16 KiB 兼容与 SourceVault JNI 签名通过。编译后规则确认云备份排除词典，设备直传保留。 | `9b4452cf5fbd4bf4a60985b0bed07c401409a56185c41669ea9f81547efc7bff` |
| `Reed-2.0.0-windows-x64-batch5-test.zip` | Windows x64 GNU Release 便携测试包，产品和文件版本均为 2.0.0。一份应用清单，已核对加载库导入，以及 `reed.exe`、`WebView2Loader.dll`、`samples/welcome.md` 三项大小和摘要。未启动原生窗口。 | `8997d8c55598a7ee889dd091a5affb9e7bec39869bd5b4fb7f5bfcf64d5c7717` |

Vite 有依赖注解和大分块提示，MinGW 在部分测试程序链接时提示重复清单。仅为本地 Windows 便携包链接去掉工具链附加的默认清单，保留 Tauri 清单，未修改全局工具链。
