# 留白 · Reed 后续迭代总规划

> 2026-12-28 · 基于已发布的 **Windows `v1.9.1`** 与 **Android `android-v1.2.2`** 编写
> 本文档是留白后续全部迭代的**唯一权威总规划**，覆盖：备份 v2、架构瘦身与大书架可观测性、Android 原生阅读体验、阅读连续性与系统细节、三轨书源浏览与导入（A+B+C 共存）、无账号跨设备同步。
> 每次只交付一个子阶段。功能开发期间不递增发布版本，不提交、推送或发布。每次记录实际跑过的检查和仍需验证的平台。

---

## 一、当前基线与总体策略

### 1.1 已完成基线
- **格式与核心能力**：11 大格式 / 19 种扩展名（Markdown/MDX、TXT/LOG、CSV/TSV、HTML、DOCX、XLSX、PPTX、EPUB、MOBI/AZW3、PDF、CBZ），纯 Rust `reader-core` 零网络离线解析、HTML 白名单净化、受限自定义协议。
- **可靠性加固（A01–A12，已随 `v1.9.1` / `android-v1.2.1` 发布）**：书签/标签/自定义书目容量提交前校验与整批拒绝、文件夹与独立文件配额分离（20 / 1,000）、离线书架保留与重连核对、活动文档断连进度保底与失败重试、备份可选 `contentSha256` 摘要核对与冲突双版本保留、统一漏搜提示、Android SAF 两阶段可恢复清单同步、冷启动直达书架与 Intent 优先级/连续分享队列。
- **大书架与视觉**：PC 与移动端共享虚拟滚动窗口（`shelfWindow.svelte.ts`）与有界封面队列（`bookCovers.ts`），统一路径大小写比较规则（`pathKey.ts`）；Android 启动图标已升级为 `108dp` 画布内 `38dp` 安全区矢量 VectorDrawable + 暖宣纸微渐变（`android-v1.2.2`）。
- **开发与验证基线**　M1.1、M1.2、M2.1、M2.2、M4.1、M3.1、M3.2、M3.3、M4.2 和 M5.0–M5.5 已在双端开发版 `2.0.0` 落地，M5.5 的脚本仅在实验构建启用。尚未发布。稳定性收尾完成了首轮审核中的三项 P1 和三项 P2 代码修复，详见[修复和验收记录](stability-2.0.0.md)。Android 15 模拟器已验证同签名调试包升级，正式签名真机验收待完成。

### 1.2 当前核心瓶颈
1. **换机与迁移仍需原书**。已发布版的 v1 备份仅包含主题、排版偏好与批注。开发版可迁移八类记录，换机时仍需先导入书籍原文。跨平台文件选择和往返恢复待真机抽检。
2. **核心模块的后续拆分**　[文档切换](../src/lib/reader/documentSwitch.ts)、[书架菜单](../src/lib/reader/shelfMenus.ts)、[宿主阅读会话](../src-tauri/src/commands/reader_session.rs)、[书架打开与导入](../src-tauri/src/commands/workspace_open.rs)、状态迁移和 [PDF 辅助函数](../src/lib/reader/pdfDocument.ts)已拆出。下一步可继续分离 App 的系统事件和弹层管理。
3. **Android 原生体验**。后台听书、翻页动效、系统返回手势、阅读状态栏、原生 `ActionMode` 选区协同、本地字体、PDF 重排、漫画手势、系统启动屏和桌面入口均待真机验证。
4. **远程书源兼容与跨设备同步**。本地模拟服务已覆盖 OPDS、WebDAV、RSS / Atom 与规则书源。实际服务、跨端换源和低内存环境仍需抽检。M6 的跨设备同步尚未实现。

### 1.3 版本策略与交付顺序

**Windows 和 Android 从本轮起共用语义版本。** 本轮合并执行 M5.x 后按要求将开发版本统一到 `2.0.0`。已发布版本、标签与安装包链接维持原样。Android 的 `versionName` 读取 `src-tauri/tauri.conf.json`，两端运行时读取同一 Cargo 工作区版本。构建校验 npm、锁文件、Tauri、Cargo 的一致性。Android 同步脚本与 Tauri 都按 `major × 1,000,000 + minor × 1,000 + patch` 生成更新序号，2.0.0 对应 `2000000`。签名后检查最终 APK 的版本、包名和架构。正式包还需与上一正式版的签名证书一致。双端保留各自更新通道。正式发布时为同一提交创建 `vX.Y.Z` 和 `android-vX.Y.Z`，两端分别验包。仅更新某平台功能也遵循统一版本节奏。

以下版本与单人投入均为估算。总计约 20–31 周，选做项单独评估。优先保证数据可恢复、位置可追溯，再扩展远程来源。

| 里程碑 | 主题 | 子阶段 | 建议周期 | 目标版本参考 | 依赖 |
| --- | --- | --- | --- | --- | --- |
| **M1** | 本地记录备份 v2、恢复预览与容量 | M1.1 / M1.2 | 2–3 周 | `1.10.0` | 无 |
| **M2** | 模块拆分、可取消检索与大书架 | M2.1a–e / M2.2 | 2–3 周 | `1.11.0` | M1 |
| **M4** | 先完成阅读定位，再做系统体验 | M4.1 / M4.2 | 2–3 周 | `1.12.x` | M2.1，M4.1 先于 M3 和书源追更 |
| **M3** | Android 阅读体验 | M3.2 听书、M3.1、M3.2 选区、M3.3 | 4–6 周 | `1.12.x` | M4.1；原生子项独立验收 |
| **M5** | OPDS、WebDAV、RSS、规则、兼容与可选沙箱 | M5.0–M5.5 | 6–10 周 | `2.0.0` 开发版 | M2.2、M4.1，脚本默认关闭 |
| **M6** | 局域网传输与双向同步 | M6.1 / M6.2 | 4–6 周 | 待定 | M1.1、M5.0、M5.2 |

> M1–M4 版本列保留原规划，以上功能已合入 2.0.0 开发版。推进顺序为 M1 → M2 → M4.1 → M3 与 M4.2 → M5 → M6。保留原章节编号，便于按任务引用。

---

## 二、M1：全量本地备份 v2、应用内恢复预览与容量治理

本轮保障用户阅读记录的迁移。备份包不包含书籍原文、系统权限、书源凭据、关闭行为及 HTML 策略。新设备需先导入原书，未找到原书的记录留在原包中，重新挂载书库后可再次预览。UI 应显式提示这一点。

### M1.1　备份契约、只读核对和可回退写入

**验收顺序**　定义数据结构与旧包转换 → 构建无落盘预览 → 逐本选择和容量预检 → 跨文件恢复及故障注入。继续保留 v1 导入导出和原有界面，M1.2 再切换用户入口。
- **交付范围**：
  1. v2 使用显式分区 `preferences`（含主题）、`annotations`、`bookmarks`、`bookTags`、`bookMetadata`、`favorites`、`positions`、`readingStats`。分区支持独立导入和导出，无批注的书也必须保留。区分未选、缺失和空值，未选分区不能覆盖本地内容。
  2. 将稳定 `bookId` 和当前版本 `contentSha256` 分开。保留历史路径提示及可选来源标识、来源书号、修订号、章节标识和正文摘要映射。新旧工作区只使用已授权的书架文档作为写入目标。分类包括 `exact`、`revised`、`relocated`、`ambiguous` 和 `unknown`。同路径摘要不符只表示版本变化，不能断定仍是同一本书。旧包或超出校验预算时显示未知。只允许唯一、内容相符的原路径候选默认选中，其他候选需显式确认或手动选择。
  3. 预检备份总量、所有文档目标唯一性、目标版本、合并容量及状态体积。提交前核对预览快照，记录原状态及将修改的应用内和便携批注。状态文件最后原子提交，失败或中断时能重放恢复日志。重复恢复同一包不得重复累计时长、添加书签或复制冲突批注。
  4. 提供 `export_sync_backup_v2`、`preview_sync_backup`、`apply_sync_backup_selection` 及取消接口。预览返回逐本分类、候选目标、原文样例、差异与冲突信息。用户只提交分区和逐本决定，宿主保存原包并重新验证。预览被取代或目标改变时要求重新核对。
  5. 书签按 ID 合并，标签取并集。冲突批注按原有稳定副本规则处理。书目、进度冲突保留本地或显式采用备份。统计按总计、日期和书籍分别取较大值，禁止直接相加。跨设备精确累加、删除传播与章节迁移分别留给 M6、M4.1 和 M5.3。
- **严格非目标**：不引入云同步；不把凭据、HTML 安全策略（`raw_html_policy`）或关闭行为写入备份；不删除旧 v1 读写接口。
- **文件边界**　阅读核心的备份、状态、批注与恢复模块，宿主命令、注册表 `src-tauri/src/lib.rs` 与会话，TS 类型和调用封装、相应测试。双端共用版本的配置另行核对。
- **验收标准**：
  - 同一份样本验证 v1 与 v2 均可读取；
  - 500 本含书签 + 1,000 本含标签往返导出再导入逐项对账一致；
  - 连续导入两次零重复；同内容改名、原路径换书、仅改一章、同名多候选四类样本均不自动误关联；
  - 预览和取消不改变文件。分别模拟第二份批注写失败、状态保存失败、提交中断，验证重启后数据一致。补测离线、超限、未选分区、无批注书籍、预览后换书与重复导入。

#### M1.1 本地验证记录

2026-12-28 已完成后端、事务恢复和 TypeScript 接口，保留 v1 设置页。前端 302 项、Rust 437 项共 739 项测试通过。Svelte 检查、测试类型检查、Vite 生产构建、Rust 格式检查、桌面及 Android ARM64 严格 Clippy 通过。

- 临时书库覆盖 1,000 本的标签、500 本的书签、超限拒绝、单独导入分区、无批注书、取消、重试、重名、改名后路径复用、预览后换书和无原书的空书架。
- 故障注入覆盖中途批注写入失败、最终状态写入失败和带未清理日志的重启。前端验证命令参数与旧接口兼容性，实际逐本交互由 M1.2 补测。
- 本地未构建 Android APK、未做真机与 Windows 安装升级验证。发版前仍需核对 MinGW 资源清单合并警告和 Vite 大分块提示。

#### M1.1 与 M1.2 的接口约定

| 操作 | 宿主命令 | 行为 |
| --- | --- | --- |
| 选择性导出 | `export_sync_backup_v2` | 传 `sections`，系统文件选择器负责保存。备份最多 20 MiB、2,000 篇文档 |
| 打开预览 | `preview_sync_backup` | 选择 v1 或 v2 文件，返回一次性 `token`、可用分区、书架目标和逐本差异。取消选择返回空值 |
| 手动重定位核对 | `review_sync_backup_target` | 传令牌、来源索引和目标索引。只读重算该书的冲突与本地已有数据，不更改自动匹配依据 |
| 本地容量 | `get_storage_usage` | 返回各类实际用量、写入上限与只读原因。书架名额包含离线条目，状态文件按磁盘字节数统计 |
| 确认恢复 | `apply_sync_backup_selection` | 传 `selection`，其中包含令牌、分区、逐本的来源与目标索引及决定。省略某书表示跳过，不接受任意文件路径 |
| 取消预览 | `cancel_sync_backup_preview` | 仅使对应令牌失效。重新预览或提交也会使旧令牌失效，失败后需重新预览 |

- `automatic` 只用于原路径、内容匹配且所选分区无冲突的记录。`keepLocal` 保留本地冲突值，`useBackup` 用备份覆盖冲突值。批注冲突始终保留两份，标签合并后超过 10 个会拒绝整批。
- 每篇最多核对 8 MiB，每轮最多读取 64 MiB。现有本地记录首次按规范路径派生 ID，应用内改名及明确恢复会保留原 ID。ID 只提供匹配线索。外部改名、跨设备迁移及未确认的内容变化仍需人工核对。
- 仅恢复部分书籍时，只合并选中书籍增加的阅读秒数，保留原每日统计。完整恢复才合并包内每日与总计。备份可能包含原文片段、文件路径及阅读习惯，界面要提醒用户妥善保管。
- 状态文件上限 16 MiB。跨文件恢复仅暂存受影响的批注，恢复快照预算 64 MiB，超出时提示分批操作。若回退时书库离线或原件已被其他程序修改，保留恢复日志并提示用户核对，避免覆盖外部修改。
- 恢复成功后，宿主在同一次提交中返回书架快照、偏好、收藏、标签、书目、统计和进度变化清单。前端作废相关旧进度重试与历史跳转，重新加载当前书的书签与批注。章节变化时丢弃旧页面，正在阅读则重开，书架页保持原位。

[备份契约](../crates/reader-core/src/backup.rs) · [事务与故障测试](../crates/reader-core/src/annotations/restore.rs) · [命令和匹配](../src-tauri/src/commands/backup.rs) · [宿主回归](../src-tauri/src/commands/tests/backup_v2.rs) · [前端调用](../src/lib/api.ts) · [接口测试](../tests/backup-v2.test.ts)

- **发给 GPT 的提示词模板**：
  > 请阅读 `docs/iteration-plan.md`，**仅执行 M1.1（备份契约 v2、文档匹配与可回退事务）**。保留 v1 读取兼容，不要改 UI（留给 M1.2），不要改版本号，不要提交推送。Rust 测试 `TempDir` 必须先 `canonical_display_path(temp.path())`。完成后按第九节运行分层验证并核对生成文件差异。

### M1.2：应用内逐本对账预览弹窗与容量可视化面板
- **交付范围**：
  1. 新增独立组件 `src/lib/components/BackupModal.svelte`（支持桌面与移动端自适应，≥44px 触控热区）：
     - 导出时可勾选分区（默认全选）；
     - 导入时**替代原生系统弹窗**，展示逐本匹配状态徽章、来源/目标路径与原文摘录，支持逐本「恢复 / 跳过 / 保留冲突副本 / 手动重定位」，底部汇总新增、合并、冲突与跳过数量。
  2. 设置页新增容量仪表卡片（独立组件 `src/lib/components/StorageUsageCard.svelte`）：展示书架（文件夹 20 / 独立文件 1,000）、书签（500 本）、标签（1,000 本）、自定义书目（1,000 本）与状态文件体积（16 MiB 上限），触顶时给出清理或导出指引。
  3. [App.svelte](../src/App.svelte) 接线 ≤ 60 行。
- **严格非目标**：不顺手重做设置页其他分区；不改动阅读器排版。
- **验收标准**：Vitest 覆盖勾选导出、v1/v2 预览、逐本跳过/取消、满额提示；两端暗色/OLED 对比度达标。
- **发给 GPT 的提示词模板**：
  > 请阅读 `docs/iteration-plan.md`，**仅执行 M1.2（应用内逐本对账预览弹窗与容量可视化面板）**。复用 M1.1 的后端命令，`App.svelte` 改动 ≤ 60 行。不要改版本号、不要提交推送，完成后按第九节分层验证。

#### M1.2 本地验证记录

2026-12-28 已接入 Windows 和 Android。入口在设置页的「数据与备份」及阅读时的备份快捷操作。系统选择器只负责选文件或保存文件。双端开发版本保持 `1.9.1`。

- [备份弹窗](../src/lib/components/BackupModal.svelte)默认勾选八类导出数据，能读取 v1 和 v2。只有完全匹配、无所选冲突且核对成功的记录默认恢复。其余记录默认跳过，可按书名或路径检索、筛选待核对项、[手动指定原书](../src/lib/components/BackupTargetPicker.svelte)。换目标后需重新确认。
- [逐本选择规则](../src/lib/reader/backupActions.ts)按书计数。所选分区有冲突的计入「冲突」，无冲突且本机已有对应记录的计入「合并」，其余选中的计入「新增」。未选中的计入「跳过」。全局偏好单独确认，批注冲突始终保留两份。
- [容量卡片](../src/lib/components/StorageUsageCard.svelte)展示六项用量及满额处理建议。可手动刷新，退出备份窗口后自动更新。导出不删除本地记录，进度保存失败时仍可导出上次已保存的进度并收到提示。
- [组件测试](../tests/backup-ui.test.ts)、[整页交互](../tests/review-app.test.ts)和[宿主回归](../src-tauri/src/commands/tests/backup_v2.rs)覆盖 2,000 本预览、v1 偏好单独恢复、手动换书、逐本冲突、取消与重新预览、容量提示、Android 返回及当前章节重载。前端 316 项、Rust 438 项，共 754 项通过。Svelte 检查、测试类型检查、Vite 生产构建、Rust 格式检查、桌面及 Android ARM64 严格 Clippy 均通过。生成的 Tauri schema 无差异。
- 本地浏览器用模拟书库对照桌面及 320 / 390 CSS 像素窄屏。导出和恢复按钮、分区标签均至少 44 × 44 CSS 像素。暗色与 OLED 正文、辅助文字及选中分区文字的抽样对比度最低分别约为 5.45∶1 和 6.34∶1。Android APK 和真机文件选择、Windows 安装升级尚未验证。

---

## 三、M2：核心模块瘦身、可取消检索与大书架可观测性

### M2.1：拆解 `App.svelte` 与 `commands/mod.rs`（零行为回归）
- **交付范围**：
  1. 从 [App.svelte](../src/App.svelte) 提取 3–4 个独立模块：
     - `src/lib/reader/positionSync.svelte.ts`（进度节流、重试队列、失败横幅状态）
     - `src/lib/reader/androidIntentQueue.ts`（外部 `VIEW` 优先级、连续分享队列、过期请求取消）
     - `src/lib/reader/backupActions.ts`（备份导入导出与刷新协调）
     - `src/lib/reader/reconnectGuard.ts`（`staleDocuments` / `offlineDocuments` / 换书确认逻辑）
  2. 从 [commands/mod.rs](../src-tauri/src/commands/mod.rs) 拆分 `bootstrap.rs` 与 `shelf_refresh.rs` 子模块（保持 `pub(crate)` / Tauri handler 签名完全不变）。
- **严格非目标**：**纯结构重构，严禁改变任何业务行为、UI 文案或持久化格式**。
- **分批交付**　M2.1a 进度保存，b 外部打开和分享，c 离线重连，d 备份协调，e 宿主启动与书架刷新。每批仅迁移一项职责。
- **验收标准**　先保留可观察行为测试。依赖源码位置的断言可替换为等效行为测试，覆盖失败重试、监听乱序、过期请求和取消。所有既有业务用例必须通过，记录每批迁移前后的模块职责。
- **发给 GPT 的提示词模板**：
  > 请阅读 `docs/iteration-plan.md`，**仅执行 M2.1 的一个指定子项（a 至 e 选一）**。严格保持行为零变化，不得顺手改样式或修其他功能；不要改版本号、不要提交推送。完成后按第九节运行双端全量验证。

#### M2.1 本地验证记录

2026-12-28 按 a 至 e 分批完成。以 M1.2 结束时的工作区为基准，`App.svelte` 从 8,780 行降至 8,528 行，`commands/mod.rs` 从 4,301 行降至 3,337 行。保留原有 UI 文案、持久化格式与 Tauri 命令签名。

| 批次 | 迁移前 | 迁移后 |
| --- | --- | --- |
| a | App 管理进度映射、失败提示、重试和阅读计时 | [positionSync.svelte.ts](../src/lib/reader/positionSync.svelte.ts) 按阅读会话维护状态，按书识别最新写入。视图保留滚动防抖，App 采集位置。可见阅读每 5 秒计一次，累计 30 秒或退出时提交 |
| b | App 排序 Android 启动请求和连续分享 | [androidIntentQueue.ts](../src/lib/reader/androidIntentQueue.ts) 判断请求是否过期，串行处理分享。App 保留监听注册和授权目标打开 |
| c | App 记录断连、缓存过期和换书确认 | [reconnectGuard.ts](../src/lib/reader/reconnectGuard.ts) 对比书架、判断缓存能否复用、核对确认后的导航状态。App 保留弹窗与视图更新 |
| d | App 和备份弹窗分别处理提交与刷新 | [backupActions.ts](../src/lib/reader/backupActions.ts) 复用 M1.2 的逐本选择规则，协调导入导出、回执、进度失效和当前页重载。App 负责快照赋值 |
| e | 宿主命令入口同时处理启动、书架和活动文档刷新 | [bootstrap.rs](../src-tauri/src/commands/bootstrap.rs) 组装启动数据并恢复会话，[shelf_refresh.rs](../src-tauri/src/commands/shelf_refresh.rs) 校验书架目标、刷新目录与文档。原入口保留命令导出 |

[进度测试](../tests/position-sync.test.ts)替代依赖源码位置的计时断言，覆盖失败重试、迟到响应、重置与恢复。保留[整页回归](../tests/review-app.test.ts)中的取消换书、连续分享和恢复后重载，新增启动请求迟到和文件监听逆序完成两例。

前端 326 项、Rust 438 项，共 764 项通过。Svelte 检查、测试类型检查、生产构建、Rust 格式检查、桌面和 Android ARM64 严格 Clippy 均通过。Tauri schema 无差异。仍有 MinGW 资源清单合并、Mermaid 注释和 Vite 大分块警告。本轮没有构建 APK 或进行真机、安装升级验证。

### M2.2：可取消全文检索、跳过明细与书架监听可观测性
- **交付范围**：
  1. 对接 `commands/knowledge.rs` 的检索序号与取消回调。请求发起前确定双方可识别的请求 ID，取消仅作用于该请求。区分界面停止更新和后台释放任务的耗时。返回可选 `skippedEntries` 前 100 条及部分检索范围。
  2. [WorkspaceSearchModal.svelte](../src/lib/components/WorkspaceSearchModal.svelte) 与 [MobileKnowledgePanel.svelte](../src/lib/components/MobileKnowledgePanel.svelte) 支持「停止检索」按钮、展开「跳过文件明细」与「重试失败文档」。
  3. 书架目录明确展示监听状态（`已实时监听` / `仅手动刷新`（超过 20 个根限制）/ `离线` / `扫描不全`）、最后刷新时间与单目录重试入口。
  4. 新增合成基准脚本 `scripts/bench-large-shelf.mjs`（固定样本：1,000 独立文件、20 目录、隐藏/深层/中文路径、损坏 EPUB、纯图 PDF、2,000 检索候选），输出冷启动、切书、首搜、取消延迟与内存峰值报告（建议目标：千本冷启动 P95 缩短 ≥20%，取消后 ≤300ms 停更，连续切书 50 次无过期回跳）。 先记录同机同样本的基线，每个场景至少测 20 次，报告中位数与 P95。
- **严格非目标**：不引入 SQLite 或外部常驻索引服务（仅基于实测数据评估是否需要后续缓存）。
- **发给 GPT 的提示词模板**：
  > 请阅读 `docs/iteration-plan.md`，**仅执行 M2.2（可取消检索、跳过明细与书架监听可观测性）**。基于 M2.1 结构，保持现有安全配额不变，不要改版本号、不要提交推送。完成后按第九节分层验证。

#### M2.2 本地实现与验证

- [检索请求](../src/lib/searchTask.ts)在调用宿主前生成 ID。停止、换词、切换范围和关闭面板会使旧响应失效。[宿主](../src-tauri/src/commands/knowledge.rs)按 ID 取消匹配任务，保留原有检索序号和协作式中断。阻塞中的系统读操作或文档解析需要等到下一个取消检查点。
- [搜索结果](../crates/reader-core/src/search.rs)保留原有计数，补充跳过路径与原因、扫描不全目录和离线项。文件数达到上限时只标记停止位置，不遍历剩余文件估算总数。[双端明细](../src/lib/components/SearchDetails.svelte)最多列出 100 个跳过文件，重试仅查其中可重试且仍在授权树内的文档，保留原关键词、目录和格式。可重新检索原范围。
- [目录状态](../src/lib/components/ShelfStatus.svelte)展开时读取桌面系统已成功注册的目录，Android 显示手动刷新。最后刷新按成功扫描时间显示，离线且无历史记录时显示“暂无记录”。单目录重试只重新校验、扫描选中的书架记录，保留其余目录及离线记录。
- 大书架启动和整架刷新按书架顺序合并最多四个工作线程的结果。小批次仍顺序执行。监听候选按当前文档、目录、独立文件依次选取，最多 20 个。切书时只复制路径和权限范围，避免复制整棵目录树。路径比较遇到相同分量直接返回，保留 Windows 大小写规则。未增加常驻索引或变更配额。

运行 `node scripts/bench-large-shelf.mjs` 可复测。[合成书库](../src-tauri/src/commands/tests/large_shelf.rs)使用临时目录，包含上述 2,000 个候选。下表为同机 Windows 调试构建的 20 轮数据。冷会话从新建 AppState 到启动数据就绪，保留系统文件缓存，不含启动进程、WebView 和封面渲染。每轮连续切书 50 次并注入过期请求，累计 1,000 次均未回跳。首搜使用无命中的查询。P95 使用最近秩法。

| 指标 | 改动前中位数 / P95 | 改动后中位数 / P95 |
| --- | ---: | ---: |
| 冷会话启动（ms） | 1,494.05 / 1,704.08 | 911.17 / 1,011.45 |
| 单次切书（ms） | 20.94 / 27.71 | 17.72 / 22.82 |
| 首次全文检索（ms） | 2,411.42 / 2,636.60 | 2,373.67 / 2,672.54 |
| 取消至后台退出（ms） | 0.81 / 1.89 | 0.98 / 1.66 |
| 测试进程累计峰值工作集（MiB） | 23.89 / 23.92 | 25.16 / 25.36 |
| 桌面停止更新（ms） | 无停止按钮 | 0.36 / 1.95 |
| 移动停止更新（ms） | 无停止按钮 | 0.88 / 2.39 |

后台退出从发出取消到检索线程返回计时，基线用新序号替代旧请求，改动后按 ID 取消。两者都在第二次检索启动 5 ms 后触发。双端停更由[组件测试](../tests/search-and-shelf.test.ts)分别测 20 次，记录点击至 Svelte 完成 DOM 更新的时间，并检查迟到响应不会重新展示。使用模拟宿主与 DOM，实际设备的绘制、IPC 和大文档中途取消耗时仍需实测。

冷会话启动 P95 缩短 40.6%，切书 P95 缩短 17.6%。首搜中位数下降 1.6%，P95 上升 1.4%，峰值工作集 P95 增加 1.44 MiB。首搜尚无稳定提速证据，先在真实书库按格式测量读取和解析耗时，再评估缓存。

本轮通过 333 项前端测试和 441 项 Rust 常规测试。单独运行的合成基准、Svelte 检查、测试类型检查、生产构建、Rust 格式检查、桌面与 Android ARM64 严格 Clippy 均通过。Tauri schema 无差异。仍有 MinGW 资源清单合并、Mermaid 注释和 Vite 大分块警告。双端开发版本保持 `1.9.1`，未构建 APK 或进行真机、安装升级验证。

---

## 四、M3：Android 原生阅读体验专项升级

### M3.1：平滑翻页动效、边缘返回隔离与阅读状态栏
- **交付范围**：
  - 在翻页模式下实现平滑左右滑页 / 覆盖翻页动画（可切换「无动画 / 滑页 / 覆盖」）；
  - 严格隔离屏幕左右边缘系统手势区（`setSystemGestureExclusionRects`），避免滑页与系统返回手势冲突；
  - 阅读页底部增加可开关的极简状态栏（当前章节名、全书百分比、当前时间、电量）。
- **严格非目标**：不动桌面端翻页行为；不改 `reader-core` 解析逻辑。
- **验收标准**：Vitest 覆盖模式切换与状态栏显隐；Android 真机验证滑页与返回互不抢手势（记录机型/系统/WebView 版本）。
- **GPT 提示词模板**：
  > 请阅读 `docs/iteration-plan.md`，**仅执行 M3.1（Android 平滑翻页动效、边缘返回隔离与阅读状态栏）**。不要改桌面端行为、不要改版本号、不要提交推送。完成后按第九节分层验证。

#### M3.1 本地实现与验证

- **阅读设置**　在 Android 阅读页的「阅读交互」中选择「无动画 / 滑页 / 覆盖」，默认滑页。底部阅读状态栏默认开启，可独立关闭。两项选择写入本机移动端偏好，兼容旧配置。桌面窗口缩窄时不启用这些功能。
- **翻页**　横向排版及分页漫画的章内翻页共用动效，日漫模式反转动效方向。滑页按实际分栏步长移动，覆盖使用 WebView 的页面快照。缺少快照能力时改用方向性裁切揭示，不复制整章 DOM。系统偏好减少动效时直接翻页。跨章加载、目录跳转、恢复进度及重排不播放翻页动画，原有 PDF 滚动方式保持不变。
- **系统返回**　Android 10 起通过 [系统手势排除接口](https://developer.android.com/develop/ui/views/touch-and-input/gestures/gesturenav) 保持 WebView 的排除列表为空，两侧边缘留给系统。按左右独立的原生手势宽度换算触点坐标，每侧至少保留 24 CSS 像素。边缘起点不触发翻页、点击分区或亮度调节，正文起点可以滑到边缘。
- **阅读状态栏**　显示章节名、全书进度、时间和可用的电量。分章文档沿用书架按章节等权的进度算法，未分章时回退到当前标题或书名，PDF 无目录标题时显示页码。前台按分钟刷新，关闭或进入后台即停止定时刷新，恢复时重新读取。
- **验证**　新增 [9 项回归用例](../tests/android-page-turn.test.ts)。Svelte、测试类型检查、391 个前端用例、生产构建、Rust 格式检查、445 个 Rust 用例、桌面与 Android ARM64 严格 Clippy 均通过。已构建并验签 ARM64 调试 APK，Tauri schema 无差异。未检测到连接的 Android 设备，手势冲突、动画流畅度及状态栏实际布局待第 9.2 节真机验收。双端版本保持 `1.9.1`。

### M3.2：原生选区 `ActionMode` 协同 + 后台锁屏听书（TTS Service）
- **交付范围**：
  1. 在 `crates/tauri-plugin-reed-android` Kotlin 插件层协调系统 `ActionMode`，消除系统复制浮条与 Reed 划词高亮/离线查词浮条重叠。 与后台听书分别实现和验收，优先完成听书。
  2. 新增 Android `Foreground Service` + `MediaSession` 后台 TTS：支持息屏朗读、通知栏播放/暂停/上一段/下一段、耳机线控、来电/拔耳机自动暂停、定时关闭（15/30/60 分钟/本章完），**切书或手动停止时彻底中止旧任务且不污染新书进度**。
  3. 补齐 `AndroidManifest.xml` 服务与 `FOREGROUND_SERVICE_MEDIA_PLAYBACK` 权限声明（通过 `scripts/sync-android-project.mjs` 幂等注入，并补单测）。
- **验收标准**：`sync-android-project.mjs` 幂等单测通过；`aarch64-linux-android` 交叉编译通过；真机验证息屏、来电、切书、拔耳机 4 类中断场景。
- **GPT 提示词模板**：
  > 请阅读 `docs/iteration-plan.md`，**仅执行 M3.2 的一个指定子项（后台锁屏听书或 Android ActionMode 选区协同）**。Manifest 变更必须幂等写入 `scripts/sync-android-project.mjs` 并补测试。不要改版本号、不要提交推送，完成后按第九节分层验证。

#### M3.2 原生选区协同的实现与验收

- **交互范围**　Android 阅读正文与 PDF 单页文字层共用一条选区工具栏。长按或拖动手柄后可复制、四色高亮，80 字以内可离线查词，正文还可写批注。点击「更多」将当前选区交还系统菜单。输入框、可编辑内容和无法生成批注锚点的选文沿用系统菜单。链接、图片和桌面右键交互保持原样。
- **原生协同**　`sync-android-project.mjs` 幂等注入 Activity 的选区开始和结束回调，保留音量键逻辑。插件只协调当前 WebView 的浮动菜单，借助 [ActionMode.hide](https://developer.android.com/reference/android/view/ActionMode#hide(long)) 临时隐藏菜单，不主动结束选区。Reed 工具栏可见时续期，失去选区、切书或进入后台时释放。桥接只传显隐状态，不传选中文本。此前的 Manifest 服务与权限声明不变。
- **验证**　[11 项新增测试](../tests/android-selection.test.ts) 覆盖 Activity 补丁、原生应答时序、选区拖动、查词、复制、批注、系统菜单恢复、编辑区排除及正文右键回归。Svelte、测试类型检查、402 个前端用例、生产构建、Rust 格式检查、445 个 Rust 用例、桌面及 Android ARM64 严格 Clippy 通过。已编译并验签去除原生调试符号的 ARM64 调试 APK，确认包内有选区回调、桥接命令和本轮前端资源。Tauri schema 无差异。双端保持 `1.9.1`，未发布。无连接的 Android 设备，实际菜单和选区手柄仍待真机验收。

#### M3.2 后台听书的实现与验收

- **入口与范围**　Android 从阅读页当前可见段落开始，将已加载的正文一次性交给原生服务。普通播放读到当前加载内容末尾结束，不自动打开下一节。分章书的“本章完”以已加载章节末尾为界，未分章的文档读到下一个一至三级标题前停止，没有后续标题则读到文末。沿用现有可朗读正文范围，桌面端继续使用 Web Speech。
- **锁屏控制**　`ReadingService` 持有离线语音引擎、媒体会话、音频焦点和定时器。可通过通知和耳机切换播放、暂停及前后段。音频焦点丢失或音频路由断开时暂停，需手动继续。定时可选 15、30、60 分钟或本章完，选择“不定时”可取消。暂停、停止时释放唤醒锁。
- **位置隔离**　每次朗读使用独立会话，原生端再按语音片段校验回调。后台只保留最新状态，解锁后定位到当前文档对应段落。切书、换章、返回书架、手动停止或移除任务时终止播放。服务不直接写书籍进度。进程被系统回收后不自动恢复播放。
- **本地验证**　Svelte 和测试类型检查、382 个前端用例、生产构建、Rust 格式检查、桌面与 ARM64 严格 Clippy、445 个 Rust 用例通过。已验证实际生成的 Manifest 和重复注入，并用 Android 36 编译服务、引擎和队列。可用 `kotlinc` 将 `SpeechQueue.kt` 与 [SpeechQueueTest.kt](../tests/android/SpeechQueueTest.kt) 一同编译为可执行 JAR，运行队列回归测试。
- **Android 构建**　在隔离副本中使用本轮生产前端资源编译完整 Kotlin 插件，生成 ARM64 调试 APK。通过 `apksigner verify` 和 `aapt2` 检查，包内含前端资源、原生库、非导出媒体播放服务、唤醒锁及前台服务权限。Tauri schema 与工作区构建配置未因打包改变，未执行正式签名和发布。
- **发版前核对**　调试包的 `versionName` 为 `1.9.1`。同步脚本计算的 `versionCode` 为 `109010`，Tauri CLI 构建时重写为 `1009001`。正式发布前应核对上一个已发布 APK 的实际编号，并对最终包做单调递增校验。本轮未修改版本规则。
- **未验收**　当前机器未检测到 Android 设备，安装及第 9.2 节中断场景待验。双端开发版本保持 `1.9.1`。

### M3.3：本地字体导入 + PDF Reflow/移动批注 + CBZ 缩放记忆
- **交付范围**：
  - 支持从手机导入 `.ttf` / `.otf` 字体到应用私有目录（大小上限 32 MiB + 魔数校验），并接入移动端字体选择器；
  - PDF 首版单独交付纯文本重排和轻量摘录，验证双栏、表格、公式和扫描件。提取失败或阅读顺序不可靠时保留原版布局，避免承诺完整还原。
  - CBZ 漫画补齐双指捏合缩放与按书记忆「条漫 / 单页 / 双页」模式。
- **验收标准**：字体魔数/大小拦截单测、PDF Reflow 切换单测、CBZ 模式持久化单测全绿；`aarch64-linux-android` clippy 0 错 0 警。
- **GPT 提示词模板**：
  > 请阅读 `docs/iteration-plan.md`，**仅执行 M3.3（Android 本地字体导入、PDF Reflow 与 CBZ 缩放记忆）**。严格保留文件大小与魔数校验，不要改版本号、不要提交推送。完成后按第九节分层验证。

#### M3.3 本地实现与验证

- **字体**　Android 阅读设置的「正文字体」下可导入、切换和删除本地字体。通过系统文件选择器获取显示名，按实际读取长度限制单文件 32 MiB。[Rust 导入逻辑](../src-tauri/src/commands/reader_fonts.rs) 校验扩展名、魔数和字体表边界，按内容去重，在应用私有目录保存。仅将字体别名写入现有偏好。重启加载所选字体，字体丢失或 WebView 解码失败时提示并回退。字体文件不随备份迁移。
- **PDF**　「缩放与页面 → 文字重排」按当前原始页码显示纯文本，可上下页、跳页、返回原版。搜索和批注回访使用原版。两种视图都可长按选字，点「摘录」保存引文及可选笔记，沿用原批注列表和页码锚点。文字层与重排文本差异较大时只能定位到页。[重排判断](../src/lib/reader/pdfReflow.ts) 依据文本顺序、行间距、水平间隔和字符特征保守回退，不做 OCR，复杂版式仍可能误判。
- **CBZ**　「阅读交互 → 本书漫画模式」提供条漫、单页、双页和左右翻页方向。双指捏合、双击或按钮缩放到 100%–280%，放大后可拖动。按规范化书籍路径写入本机 WebView 存储。未设置的书沿用旧漫画模式，切换不覆盖其他书或普通正文偏好。移动或重命名文件后按新路径读取。
- **样例检查**　用 PDF.js 解析临时生成的五份单页 PDF，普通单栏英文正文正确合并换行，双栏、表格、含等式的公式页和仅含图像的页面均保留原版。真实书籍与厂商 WebView 的差异按第 9.2 节复核。
- **自动化验证**　[专项测试](../tests/android-m33.test.ts)、[选区测试](../tests/android-selection.test.ts) 和 [PDF 定位测试](../tests/v170-pdf.test.ts) 新增 17 项前端回归。新增 3 项 Rust 用例覆盖字体大小边界、魔数、扩展名、表范围、去重和私有目录查找。前端 419 项、Rust 448 项通过，大书架基准按惯例单独运行，本轮未执行。Svelte 检查零错误零警告，测试类型检查、生产构建、Rust 格式、桌面与 Android ARM64 严格 Clippy 通过。仍有 MinGW 资源清单合并、Mermaid 注释和 Vite 分块提示。
- **Android 构建**　在隔离副本中生成 `target/Reed-1.9.1-M3.3-arm64-debug.apk`。已去除原生调试符号，APK v2 签名通过，核对了 ARM64 原生库、字体选择回调、四项字体命令与本轮前端资源。实际 `versionCode` 为 `1009001`，沿用 M3.2 中记录的构建差异。双端版本保持 `1.9.1`，Tauri schema 无差异。当前未检测到设备，未执行安装及真机验收，未发布。

---

## 五、M4：跨格式阅读连续性与系统级打磨

### M4.1：PDF / EPUB / 长文本统一锚点恢复与内存治理
- **交付范围**：
  - 给 PDF（页码 + 页内偏移）、EPUB 与长文本（章节索引 + 段落锚点 + 全书比例）建立统一恢复优先级；调字号、切横竖屏或重启后回到原段落附近；锚点失效时提示并允许重新定位；
  - 优化 PDF 连续翻页与缩略图缓存淘汰策略，降低真实 Android WebView 内存峰值；
  - 建立 ≥30 组跨格式定位回归样例。按稳定章节 ID → 内容及上下文锚点 → 章节索引与全书比例回退。新插、删除或重排章节后，无法唯一定位的批注保留为待核对。
- **验收标准**：所有定位样例连续运行两轮，文本回到原段或相邻段，PDF 回到同页。

#### M4.1 本地实现与验证

- **文本进度**　在打开、重启和重新加载时，[章节定位](../crates/reader-core/src/locator.rs)先匹配唯一章节标识。EPUB 取书脊条目路径，分节 TXT 取首个非空行的前 160 个字符，均保存为摘要。标识缺失或重复时查找原段和前后文，再回退到可用的章节索引或全书比例。EPUB 内容查找沿用全文检索的体积、章节和解压上限，超出范围可能只能近似定位。
- **版式变化**　[阅读视图](../src/lib/components/MarkdownView.svelte)在滚动与翻页布局中按段落及段内偏移恢复，覆盖字号、窗口尺寸、横竖屏切换和历史跳转。找不到唯一原段时提示，可点「重新定位」在当前书内搜索。旧进度没有锚点，仍能按原页码、章节和比例打开。新进度最多采集 128 个字符的正文和前后各 48 个字符的上下文，随本地进度保存，导出进度时也会写入备份。
- **批注核对**　新批注关联章节标识，插章或重排后按当前目录计算展示位置，不改写已保存的批注。原章节缺失、标识重复或引文与上下文无法唯一匹配时显示「待核对」，可搜索原文。旧批注没有稳定标识，仍需按原章节和引文核对。
- **PDF**　重开、缩放、旋转、切换单双页、适应宽度均保留页码和页内偏移。原页码失效时按全书进度回退，允许输入页码重新定位。[移动端缓存策略](../src/lib/reader/pdfWindow.ts)同时渲染最多 2 页，正文和缩略图分别以 4 页、10 张为淘汰目标，保护可见及正在渲染的页面。单页画布上限为 3,145,728 像素，缩略图为 98,304 像素。仅在开启裁边时读取缩小后的画布，文本缓存同时限定页数与字符数。

[定位矩阵](../tests/reading-continuity.test.ts)含 PDF、EPUB、TXT 各 12 组，共 36 组，连续两轮均通过。模拟不同页高、段落位置与分栏尺寸，PDF 恢复到同页，文本恢复到原段。[组件回归](../tests/review-app.test.ts)覆盖改字号与锚点失效后的重新定位。Rust 另测 EPUB、长文本解析、上下文消歧、旧数据兼容和字段边界。

本轮前端 374 项、Rust 常规测试 445 项通过。Svelte 检查、测试类型检查、生产构建、Rust 格式检查、桌面与 Android ARM64 严格 Clippy 通过。Tauri schema 无差异。仍有 MinGW 资源清单合并、Mermaid 注释和 Vite 大分块警告。当前环境缺少 Android SDK、adb 和 Java，未构建 APK，未测真机 WebView 峰值或实际屏幕旋转。版本保持 `1.9.1`。

### M4.2：Android 12+ 启动屏、小组件与按需多平台构建
- **交付范围**：
  - 在 `scripts/sync-android-project.mjs` 幂等注入 Android 12+ 暖宣纸 `SplashScreen` 主题（`#F8F4EC` 底色 + `38dp` 矢量图标）；
  - 可选桌面「继续阅读」App Widget 与长按 App Shortcuts（最近阅读 / 书架 / 全局批注）；
  - 按需评估并补齐 macOS / Linux（AppImage）GitHub Actions 构建工作流（不影响现有 Windows / Android 自动发布）。

> **M4 GPT 提示词模板**：
> 请阅读 `docs/iteration-plan.md`，**仅执行 M4.1（或 M4.2）**。不要改版本号、不要提交推送，完成后按第九节分层验证。

#### M4.2 本地实现与验证

- **启动屏**　[同步脚本](../scripts/sync-android-project.mjs) 将[系统入口资源](../src-tauri/android-shell/)复制到生成工程，仅对主 Activity 设置启动主题。API 31 起采用[系统启动屏属性](https://developer.android.com/develop/ui/views/launch/splash-screen)，背景为 `#F8F4EC`，沿用启动图标前景的 108dp 画布和 38dp 标记。旧系统继承原主题。
- **长按快捷方式**　提供「最近阅读」「书架」「全局批注」。按 [Android 静态快捷方式的任务栈说明](https://developer.android.com/develop/ui/compose/system/shortcuts/managing-shortcuts)，使用单独任务中的无界面 Activity，仅向主窗口转发预设操作。普通图标启动仍进书架，外部打开、分享导入继续沿用原队列。
- **桌面小组件**　用户可自行添加「继续阅读」。不需要后台轮询，不展示书名、封面和文件路径。已在阅读时保留当前文档，其他情况下复用书架的继续阅读规则，优先选择未读完的书。没有合适的书时显示书架和提示。
- **桌面预览**　从 [Desktop preview bundles](../.github/workflows/desktop-preview.yml) 手动选择 `macos`、`linux` 或 `both`。macOS 生成临时签名的 App 压缩包，不做公证。Linux 采用 [Tauri 的 AppImage 构建基线](https://v2.tauri.app/distribute/appimage/)，用 tar.gz 保留执行权限。产物在 Actions 保留 7 天，不生成更新包，不发布 Release，不改变 Windows 或 Android 发布触发器。工作流通过本地 YAML 解析与四段 Bash 语法检查，尚未在 GitHub 托管环境运行。
- **回归验证**　[资源与同步测试](../tests/android-system.test.ts)和[阅读会话测试](../tests/review-app.test.ts)新增 8 项。生成工程连续同步两次，核对 44 个 Kotlin、XML 和 PNG 文件内容一致。前端 427 项、Rust 448 项通过，另有 1 项大书架基准未执行。Svelte 检查零错误零警告，测试类型、前端生产构建、Rust 格式及桌面和 Android ARM64 严格 Clippy 通过。
- **Android 构建**　在隔离副本构建并验签 `target/Reed-1.9.1-M4.2-arm64-debug.apk`。使用 SDK 属性编号核对包内主 Activity 的 v31 启动主题、底色和矢量资源，检查了三个快捷操作、小组件声明、布局、DEX 入口、原生库和前端资源。双端保持 `1.9.1`，调试包 `versionCode` 为 `1009001`，沿用 M3.2 记录的编号差异。Tauri schema 无差异。仍有 MinGW 资源清单合并、Vite 分块、Mermaid 注释和 Gradle 弃用提示。未检测到 Android 设备，未安装或进行真机验收，未发布。

---

## 六、M5：统一架构的三轨书源浏览与导入（A + B + C 共存）

### 6.1 架构判断：三类书源可以共存，前提是「离线物化」
- **单一离线阅读引擎**　OPDS 和 WebDAV 下载标准文件，RSS、规则站及兼容来源生成本地 EPUB 与按书隔离的元数据。追更前保留旧版本，按稳定章节 ID、正文摘要和锚点重映射进度、书签、批注，验证完再替换。仅保留文件路径无法保证定位正确。
- **长书检索**　目前 EPUB 搜索最多读取 16 MiB 文件、前 200 个章节和 2 MiB 提取文本。已验证 3,000 章样本可打开第 201 章和末章。M5.3 已在检索明细显示实际覆盖范围，后续评估分章增量索引。
- **网络与核心彻底隔离**：[crates/reader-core/Cargo.toml](../crates/reader-core/Cargo.toml) 保持 100% 纯离线零网络依赖；新建独立 crate **`crates/reed-sources`**，统一使用跨平台 `reqwest` + `rustls`（Windows 与 Android 共用一套，无 OpenSSL 原生依赖）。
- **分层安全与配额红线（不放宽 `default-src 'self'` CSP）**：
  - **不内置任何第三方书源**：开箱为空列表，仅提供协议/规则文档与自检工具；
  - **OPDS / WebDAV**：仅允许 `http/https`，默认禁云元数据 `169.254.169.254`；支持**按源显式勾选「允许局域网地址」**（适配家庭 NAS / Calibre-Web / Kavita / Komga）；
  - **规则书源 / RSS / Legado**：强制 `PublicOnly` SSRF 守卫（禁环回、RFC1918 私网、链路本地、ULA、CGNAT 及 IPv4-mapped IPv6）；**每次重定向跳数后重新解析 DNS 并复查 IP**；
  - **配额与净化**：单请求超时 15s、单页响应体上限 2 MiB、最大重定向 5 跳、按域名并发限速、整书最大 3,000 章 / 64 MiB；HTML 正文强制 `ammonia` 净化；远程封面由后端拉取并做光栅魔数校验（≤512 KiB）；
  - **凭据隔离**　使用系统密钥或仅在本次会话内保存，账号、Token 和 Cookie 不进入阅读状态、导出备份或日志。
  - **永久边界**：即使启用可选 `legado-js` 沙箱，也**明确不支持** WebView 模拟点击、验证码破解、反爬绕过或交互式登录墙，导入预检时直接标为「不支持」并说明原因。

```text
  [OPDS 1.2/2.0]   [WebDAV]   [RSS/Atom]   [ReedRule v1]   [Legado v3 子集 / legado-js]
         \            |           |              |                    /
          +-----------+-----------+--------------+-------------------+
                                  |
                         crates/reed-sources
         (统一 SourceProvider + 分级 SSRF 守卫 + 限速/取消 + 封面代理)
                                  |
             +--------------------+--------------------+
             | (直接下载文件)                           | (章节抓取/合并)
     魔数与格式配额校验                      epub_builder.rs (纯 Rust EPUB 3)
             +--------------------+--------------------+
                                  v
            app_data_dir/sources-library/ (+ .reed-source-meta.json)
                                  v
         现有书架 / reader-core / 批注 / 书签 / 词典 / 全文检索（零双套引擎）
```

### 6.2 子阶段拆解（M5.0 → M5.5）

| 子阶段 | 对应方案 | 建议周期 | 交付重点 | 严格非目标 |
| --- | --- | --- | --- | --- |
| **M5.0** | 前置底座 | 3–4 天 | `crates/reed-sources`、`SourceConfig`/`SourceRegistry`、独立凭据文件、跨平台 `reqwest+rustls` 分级 SSRF 守卫、封面安全拉取、取消令牌、纯 Rust `epub_builder.rs`（EPUB 3）、最小 Tauri 骨架 `commands/sources.rs` + `src/lib/sourcesApi.ts` | 不改 `App.svelte`、不做 UI、不解析具体协议 |
| **M5.1** | **方案 A1** | 4–5 天 | `opds.rs`（Atom XML OPDS 1.2 复用 `roxmltree` + JSON Feed OPDS 2.0 + OpenSearch + Basic/Bearer）；下载落盘 `sources-library/` + 进度/取消事件；`SourceBrowserModal.svelte` 与 `MobileSourcesView.svelte`（`App.svelte` ≤ 80 行） | 暂不做 WebDAV/RSS/HTML 规则 |
| **M5.2** | **方案 A2** | 4–5 天 | `webdav.rs`（`PROPFIND` Depth 1 目录浏览、11 格式筛选、流式下载防 `..`）与 `rss.rs`（RSS 2.0/Atom 单篇保存或**多选打包本地 EPUB 合集**） | 不做 WebDAV 双向批注同步（归 M6.2） |
| **M5.3** | **方案 B** | 5–7 天 | `docs/source-rule-v1.md`（纯 CSS 选择器 + 线性时间 Rust `regex` + 无 JS）、`rule_engine.rs`、`crawler.rs`（选章/全本、断点续抓、单章重试、`.reed-source-meta.json` **原地增量追更**）、`SourceRuleEditorModal.svelte`（导入导出 + 实时规则测试器） | 不解析 Legado 语法、不引入 JS 引擎、不内置源 |
| **M5.4** | **方案 C1** | 5–7 天 | `legado/schema.rs` + `preflight.rs`（静态分类：`supported` / `needs_js` / `unsupported`）+ `transpiler.rs`（`@css:`、`class.`/`tag.`/`id.`、`@json:`、`##regex##replacement`、`{{key}}`/`{{page}}`）；导入预览展示兼容统计并支持「仅导入可直接用」 | 不执行任何 JS、不模拟 WebView、不处理登录验证 |
| **M5.5** | **方案 C2（可选）** | 7–10 天 | 先评估 `rquickjs`/`boa_engine` 在 Win+Android 的交叉编译与 APK 增量（目标 ≤+4 MiB），再以独立 Cargo feature `legado-js` 实现纯计算沙箱（500ms 超时、16 MiB 堆上限、零文件/IPC、`java.ajax` 走 SSRF 守卫）；多源聚合搜书（并发 4）与书架换源续抓 | 永久不做 WebView 过盾/验证码破解 |

- **M5 关键验收要点**：
  - M5.0：本地 `TcpListener` 覆盖非 HTTP(S)、环回/私网/`169.254.169.254`/IPv4-mapped IPv6、`AllowLan`、重定向跳内网、超限响应体、取消与伪造封面魔数；`epub_builder` 输出可被 `reader-core::parse_epub_file` 完整解析并提取目录与封面。
  - M5.1–M5.2：OPDS 1.2/2.0、WebDAV（中文/空格/`..`/401）与 RSS（`<script>` 净化 + 多篇合并 EPUB）mock 端到端通过；凭据不出现在 `sources.json` 或备份 JSON。
  - M5.3 覆盖翻页、重试、追加、插章、删章及重排。更新后定位原段落或明确提示待核对，异常退出可恢复旧书和标注。
  - M5.4：合成 Legado JSON 测试集分类 100% 准确，非 JS 源可完整搜书→目录→抓取→EPUB 入库。
  - M5.5 为独立可选研究项。完成静态兼容并收集真实需求后再评估维护、安装包及运行成本，默认关闭，不作为主线发布条件。
- **M5 GPT 提示词模板**：
  > 请阅读 `docs/iteration-plan.md` 第六节，**仅执行 M5.0（或 M5.1 / M5.2 / M5.3 / M5.4 / M5.5 评估原型）**。保持 `reader-core` 零网络依赖、不放宽 CSP、`App.svelte` 改动 ≤ 80 行（M5.0 为 0 行），不内置第三方书源，凭据不得写入 `state.json` 或备份包。不要改版本号、不要提交推送，完成后按第九节分层验证。

### 6.3 M5.0 实现与验证

- **接入范围**　[reed-sources](../crates/reed-sources/src/lib.rs) 提供 `SourceProvider` 接口与受策略约束的 `SourceSession`。书源模块在应用启动时只注册状态，默认书源为空，不发起请求。[Tauri 命令](../src-tauri/src/commands/sources.rs)和[前端 API](../src/lib/sourcesApi.ts)提供列表、保存、移除、写入或清除凭据、拉取封面、按请求 ID 取消。前端仅接收校验后的封面 data URL。未改 `App.svelte` 和 CSP，未引入任何协议解析或浏览界面。
- **保存与撤销**　[注册表](../crates/reed-sources/src/config.rs)按源 ID 存储配置。基础 URL 不接受内嵌用户信息、查询参数或片段。2.0.0 稳定性修复后，宿主在单次保存里提交配置与凭据引用，Windows 使用 DPAPI，Android 使用 Keystore。也可仅保存在会话内。旧版 `source-credentials.json` 按书源核对并迁移，未匹配或迁移失败时保留旧文件。仅支持为 HTTPS 源设置 Basic、Bearer 或 Cookie，前端无读取接口。有凭据的书源更换入口或类型时，需要明确清除凭据或重新登录。
- **网络边界**　[地址策略](../crates/reed-sources/src/policy.rs)默认只允许公网。OPDS 与 WebDAV 可按源开放同源 RFC1918 和 IPv6 ULA 地址。跨域后整条请求链只访问公网且不再发送凭据。[请求实现](../crates/reed-sources/src/http.rs)逐跳校验全部 DNS 结果、固定解析结果并核对连接地址，禁用系统代理和自动重定向，拒绝 HTTPS 重定向降级。每域名最多 2 个并行请求，启动间隔至少 250 ms。页面和封面请求限 15 秒，包含域名排队和最多 5 次跳转。直接下载整书限 30 分钟，连续等待读取限 30 秒。页面原始数据和解码后文本各限 2 MiB。[封面](../crates/reed-sources/src/cover.rs)限 512 KiB，检查 PNG、JPEG、GIF、WebP 的容器结构、尺寸、像素和动画帧预算，不执行完整解码。
- **离线成书**　[EPUB 3 生成器](../crates/reed-sources/src/epub_builder.rs)用 `ammonia` 仅保留正文排版标签，去除脚本、外部资源及属性，生成本地章节、目录、书脊和可选封面。限制 3,000 章，原始正文、展开内容和成书分别受 64 MiB 限制。首版语言元数据默认为中文。
- **专项验证**　[本地 HTTP 测试](../crates/reed-sources/src/http/tests.rs)使用模拟 DNS 和本机监听器，覆盖混合或变更的地址、跳转、限流、超时、取消、分块超限和伪造封面。[成书测试](../crates/reed-sources/tests/epub_roundtrip.rs)用现有阅读器读回两章、目录和封面。[备份回归](../src-tauri/src/commands/tests/backup_v2.rs)检查阅读状态、v1 和 v2 完整备份。[前端测试](../tests/sources-api.test.ts)覆盖凭据分离、取消、迟到结果及监听器清理。
- **全量回归**　Svelte 检查零错误零警告，测试类型检查、前端 431 项、生产构建、Rust 格式、Rust 466 项、桌面和 Android ARM64 严格 Clippy 通过。大书架基准 1 项按惯例未执行。双端运行依赖树确认 `reader-core` 保持离线，`reed-sources` 未引入 OpenSSL。仍有既有 MinGW 清单合并、Mermaid 注释和 Vite 分块提示。
- **Android 验证**　为交叉检查配置 NDK 的 Clang 与归档器，本地解析了工作流，未运行远端 CI。已在隔离副本构建并验签 `target/Reed-1.9.1-M5.0-arm64-debug.apk`，核对 ARM64 库、六个书源命令和前端资源。双端开发版本保持 `1.9.1`。未检测到连接的 Android 设备，真机安装与实际服务联调待验。
- **阶段边界**　M5.0 当时只交付底层接口。双端入口和单独的文件下载配额已在 M5.1 接入。

设计参考包括 [OWASP 的 SSRF 防护建议](https://cheatsheetseries.owasp.org/cheatsheets/Server_Side_Request_Forgery_Prevention_Cheat_Sheet.html)、[reqwest ClientBuilder](https://docs.rs/reqwest/latest/reqwest/struct.ClientBuilder.html) 和 [EPUB 3.3 规范](https://www.w3.org/TR/epub-33/)。

### 6.4 双端开发版 2.0.0 交付记录

| 阶段 | 本地交付 | 边界与证据 |
| --- | --- | --- |
| M5.1 | [目录与搜索](../crates/reed-sources/src/opds.rs)、[桌面弹窗](../src/lib/components/SourceBrowserModal.svelte)、[移动视图](../src/lib/mobile/MobileSourcesView.svelte)。管理书源、分页、封面、Basic / Bearer、取消、进度和离线入库。 | 解析 [OPDS 1.2](https://specs.opds.io/opds-1.2) 与 [OPDS 2.0](https://specs.opds.io/opds-2.0) 的常用字段。分别处理 OpenSearch 和关键词 URI 模板。无搜索接口时仅筛选本页。只处理直接获取或开放获取。 |
| M5.2 | [WebDAV](../crates/reed-sources/src/webdav.rs) 在同源根目录下按层浏览并筛选 11 类格式。[RSS / Atom](../crates/reed-sources/src/rss.rs) 支持单篇和按订阅顺序多选打包。 | 使用 [WebDAV PROPFIND](https://www.rfc-editor.org/rfc/rfc4918.html) 深度 1。按阅读器各格式上限流式下载，Markdown 要求 UTF-8，其他文本复用相应的本地解码器。订阅只使用源内正文或摘要，不自动抓取站外全文。 |
| M5.3 | [ReedRule v1 文档](source-rule-v1.md)、[编辑与离线测试](../src/lib/components/SourceRuleEditorModal.svelte)、[章节抓取](../crates/reed-sources/src/crawler.rs)、[增量更新与回滚](../src-tauri/src/commands/sources/serial.rs)。 | 支持目录和正文分页、选章、全本、续抓、重试和手动重抓。章节文件名与排列顺序解耦。无可靠匹配时保留旧书。3,000 章样本可直接打开第 201 章和末章，检索显示完整提取 200 / 3,000 章。 |
| M5.4 | [Legado 静态预检与转换](../crates/reed-sources/src/legado/mod.rs)，区分可用、需脚本、不支持，默认只导入可用项。 | 合成样本 4/4 分类一致。静态规则从中文搜书、两页目录、跨页正文到 EPUB 读回均有测试。不代表全部第三方规则兼容。 |
| M5.5 | 聚合搜索最多同时处理 4 个书源，单源失败独立显示。支持从本地连载选书，指向新源目录再确认换源。[可选脚本原型](../crates/reed-sources/src/legado/sandbox.rs)只开放正文转换。 | QuickJS 独立构建及 Android ARM64 功能构建通过。脚本默认关闭，网络只接受受控的单个字面量 GET。未开放 WebView、交互登录、验证码或动态网络脚本。 |

双端复用同一套源配置和导入逻辑，未放宽 CSP。[首次全项目审核](audit-2.0.0.md)保留当时的风险和数据，后续修复及交付见[稳定性记录](stability-2.0.0.md)和[分批修复与验证](audit-2.0.0-fix-plan.md)。

### 6.5 2.0.0 稳定性收尾

- 书源配置和凭据使用一次保存操作，失败保留旧配置。凭据可仅在本次使用，或通过 Windows DPAPI 和 Android Keystore 加密保存。兼容旧版迁移。
- Android 更新序号统一为 `2000000`，构建后直接检查 APK 的版本、签名和 ABI，阻止测试证书用于正式发布。
- 连载更新以阅读状态中的更新编号为提交依据，恢复时核对清单和正文摘要。异常待恢复的文件不会被缓存清理删除。
- 连载缓存采用跨书共用的 256 MiB 额度。双端「本地容量」展示用量与可回收字节数，清理要求二次确认。
- Android 阅读工具栏缩小，进度、页码和翻页操作合并，隐藏工具栏后按原偏好显示阅读状态。修复系统栏遮挡、小高度横屏分页和工具栏收放后的段落定位。
- 首搜只并发校验少量文件，解析、命中上限和取消仍按原顺序处理。实测结果采用同一机器交替运行的基准。

### 6.6 2.0.0 发布候选

- 双端版本保持 `2.0.0`，Android 更新序号保持 `2000000`。候选包供测试，继续冻结新增功能。
- Android 听书由系统离线语音引擎合成短片段，Reed 播放。检查系统实际选择的媒体会话、同一应用的音轨、后台和息屏全局暂停与恢复。
- [RC 检查记录](release-2.0.0-rc.md)分列自动化、升级、原生窗口、设备兼容性和签名结果。正式发布前核对未完成项。

---

## 七、M6：无账号跨设备同步闭环

先定义跨设备记录的来源设备 ID、稳定记录 ID、逻辑修订号、删除标记与确认水位。M1.1 为这些字段预留位置，M6 再启用变更跟踪和双向传播。验证两台设备离线编辑、删除与修改冲突、主动重读、系统时钟偏差和重复投递。按设备和日期去重阅读时长，禁止依赖单一时间戳或最远阅读进度裁决冲突。
### M6.1：局域网扫码快传与记录合并
- **交付范围**：PC 启动一次性随机令牌（Token）的临时本地 HTTP 服务并展示二维码；手机同 Wi-Fi 扫码后直接互传书籍文件并合并 `.reed/` 批注与 M1 的 v2 记录（冲突双版本保留），关闭页面立即停服。
- **安全边界**：绑定局域网接口、高熵临时 Token、单次会话过期、严格限制只访问用户勾选的书籍与记录，不开放任意目录列举。

### M6.2：自托管 WebDAV 双向增量同步
- **交付范围**：复用 M5.0 的 HTTP/SSRF（支持勾选允许局域网）与 M5.2 的 WebDAV 鉴权；仅同步用户指定的远程目录中的 `.reed/` 批注与 v2 加密/普通记录包（可选端到端密码保护），复用两阶段清单与冲突双版本合并策略，兼容坚果云、Nextcloud、NAS。
- **验收标准**：断网、冲突编辑、401/403、远程删除不误删本地未同步批注、连续同步两次零重复。
- **GPT 提示词模板**：
  > 请阅读 `docs/iteration-plan.md` 第七节，**仅执行 M6.1（或 M6.2）**。复用 M1.1 合并规则与 M5.0 网络/SSRF 底座，凭据独立存储，不要改版本号、不要提交推送。完成后按第九节分层验证。

---

## 八、产品克制边界（明确不做）

- **不做官方云账号 / 在线书城**：守住“无账号、离线优先、隐私优先”的核心定位。
- **不做重型所见即所得编辑器**：保持阅读器定位，编辑继续交由“在外部编辑器中打开”。
- **暂不内嵌本地 AI / LLM**：避免安装包体积（当前 Win ~8 MiB、Android ~16 MiB）与内存占用失控。
- **永久不做 WebView 模拟过盾 / 验证码破解 / 反爬绕过**：相关站点直接向用户说明不支持。

---

## 九、GPT 执行纪律、避坑清单与真机抽检附录

### 9.1 GPT 执行红线（基于本仓多轮实测）
1. **一次只执行 1 个子阶段**（如 `M1.1` 或 `M5.0`），严禁跨阶段顺手重构无关代码。
2. **`src/App.svelte` 接线红线**：M2.1 完成前，单个功能子阶段对 `App.svelte` 的改动控制在 **≤ 60–80 行**；新状态、异步队列与弹窗必须独立封装。
3. **Windows 8.3 短路径规范（防本地全绿、CI 挂红）**：GitHub Windows Runner 的 `TempDir::new()` 位于 `C:\Users\RUNNER~1\...`。所有 Rust 测试凡涉及 `TempDir` 且与 `path_compare_key`、`contains_file`、`paths_equal` 或 `read_file_bounded` 交互的，**必须从规范根目录派生**：
   ```rust
   let temp = TempDir::new().unwrap();
   let root = reader_core::canonical_display_path(temp.path());
   ```
4. **Windows 本地沙盒构建临时目录**：执行 `npm run build` / `node scripts/verify.mjs` 时将 `TEMP`、`TMP`、`TMPDIR` 指向仓内 `target\.tmp`（`scripts/run-cargo.mjs` 已自动处理，Vite/esbuild 需会话变量）：
   ```powershell
   $tmp = Join-Path (Get-Location) 'target\.tmp'
   New-Item -ItemType Directory -Force -Path $tmp | Out-Null
   $env:TEMP = $tmp; $env:TMP = $tmp; $env:TMPDIR = $tmp
   ```
5. **每阶段强制全量验证命令（PowerShell 5.1 语法，用 `;` 不用 `&&`）**：
   ```powershell
   npm run check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
   npm run check:tests; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
   npm test; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
   npm run build; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
   npm run fmt:rust; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
   npm run lint:rust; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
   npm run test:rust; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
   # M5.0 起，ring 需要 Android NDK。NDK_HOME 指向已安装的 NDK 目录。
   $llvm = Join-Path $env:NDK_HOME 'toolchains/llvm/prebuilt/windows-x86_64/bin'
   $env:CC_aarch64_linux_android = Join-Path $llvm 'aarch64-linux-android24-clang.cmd'
   $env:AR_aarch64_linux_android = Join-Path $llvm 'llvm-ar.exe'
   node scripts/run-cargo.mjs clippy --target aarch64-linux-android --workspace --locked -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    git diff -- src-tauri/gen/schemas/
   ```
6. **版本、Git 与凭据纪律**：
   - 开工前记录已有变更。构建后先检查生成文件差异，只处理本轮产生且能确认归属的内容，保留原有修改。版本号按第 1.3 节同步，不擅自升级、打标签、提交或推送。
   - Android Rust 跨目标检查只覆盖 Rust。修改 Kotlin、插件、Manifest 或构建脚本时，还需运行 `.github/workflows/android.yml` 对应的 APK 构建和安装验证。环境缺失时标明未执行，禁止记作通过。
   - 任何书源账号、Token、Cookie、WebDAV 密码不得写入 `state.json`、可导出备份包、测试快照或日志输出。

### 9.2 发版前真机抽检清单（自动化无法替代）
- [ ] **Windows**：全新安装与上一版覆盖升级；文件关联、退出重开、书签/批注保存、离线目录重连、嵌套图片与分屏。
- [ ] **Android（低内存 + 常用机各一台）**：记录机型/系统/WebView 版本；检查新 `38dp` 矢量图标在桌面各形状裁切下的观感；验证冷启动进书架、点继续阅读、外部 `VIEW` 打开、连续分享、硬件返回、SAF 断开/部分枚举/权限撤回/空间不足/再次同步收敛。
- [ ] **Android 启动屏与桌面入口**。在 Android 12 以上和旧系统各测一台，核对浅色和深色冷启动、图标裁切、普通启动进书架。分别在应用已退出及阅读中长按图标进入最近阅读、书架、全局批注，检查返回和进度。添加、调整、移除小组件，验证空书架、已有进度、文件缺失、返回桌面再进入，以及同时收到外部打开和分享时不串书。
- [ ] **远程书源（M5.1 界面接入后）**　在双端用受控测试源验证 HTTPS 登录、局域网开关、切换源后凭据清除、取消与离线重启。核对备份不含凭据，导入后的书在断网时仍能打开。
- [ ] **macOS 与 Linux 预览**。工作流可用后手动构建两端。解压后核对架构、权限、应用图标和本地文件打开，测试重启恢复、托盘及退出。macOS 核对临时签名，Linux 核对 AppImage 独立启动并记录系统、WebKitGTK 与 FUSE 环境。
- [ ] **Android 翻页和状态栏**。记录机型、系统、WebView 版本及导航方式。横竖屏分别从左右边缘向内滑动并取消或完成返回，确认没有翻页或亮度变化。从正文滑至边缘、快速反向翻页、点击翻页、使用音量键和日漫模式，核对三种动效、章末跳转与重开位置。检查系统减少动效、状态栏开关、全书进度、前后台时间与电量，以及窄屏和安全区遮挡。
- [ ] **Android 选区协同**。记录机型、系统及 WebView 版本。在 EPUB、TXT、Markdown、PDF 文字层长按选词、跨行拖动手柄并停留 10 秒，确认只显示一条菜单。核对复制内容、高亮位置、查词及正文批注。点「更多」复查系统全选、复制。测试返回、切书、切到后台再回来、再选另一段文字。输入框和批注编辑区应正常剪切粘贴，图片和链接仍有独立菜单。
- [ ] **Android 本地字体**。从系统文件、本地下载和返回数字 URI 的文档提供方选取中英文字体。核对取消、重复导入、伪扩展名、超过 32 MiB、解码失败、冷启动恢复和删除后回退。观察低内存机连续换字体后的内存。
- [ ] **Android PDF 重排与摘录**。检查中英正文、双栏、表格、公式与扫描页。重排后翻页、快速跳页、切书、返回原版。两种视图都跨行选字并保存摘录、附加笔记、重启回访，核对引文、页码、选区手柄和软键盘遮挡。
- [ ] **Android CBZ**。两本漫画分别设置条漫、单双页、左右方向和不同缩放。检查横竖屏、奇数末页、跨节、双指捏合与取消、双击还原、放大平移、边缘返回、切书和冷启动恢复。
- [ ] **Android 后台听书**。安装后选有多段长文的章节。锁屏跨段，测试通知和耳机的播放、暂停、上下段，再解锁核对高亮。分别接听来电、拔出耳机或断开蓝牙，确认暂停且无外放。验证定时取消、15/30/60 分钟到点及本章完停止。朗读中切书、快速停止后重开、返回书架和移除任务，检查旧语音和通知消失，新书进度不变。记录机型、系统版本、语音引擎及电池优化设置。
- [ ] **双端备份往返**。在 Windows 导出八类记录，经 Android 系统文件选择器恢复，随后反向导回。检查未导入原书、同名异书、保留本地或采用备份、取消和重复恢复。核对批注副本、章节、统计及容量，重启后复查。
- [ ] **双端检索与大书架**。在大型 PDF、EPUB 中途停止，立即换词复搜，分别记录停止更新与后台退出耗时。修复损坏文件后从明细单独重试。Windows 打开 20 个目录和一本独立书，核对监听名额切换与单目录断开重连。Android 核对手动刷新和扫描不全提示。
- [ ] **双端阅读连续性**。用有重复引文的 EPUB、分节 TXT 和混合页高 PDF，依次调字号、切换横竖屏、重启、插章和删除原章。记录实际页码、段落偏差和待核对批注。Android 在同设备同文件上连续滚动 100 页，反复开关缩略图和裁边，对比升级前后 WebView 峰值及关闭文档后内存回落。
- [ ] **任一平台出现静默丢数据、错书写入、原文件被意外改动或无法启动时，立即暂停发版并补充自动化回归用例。**
