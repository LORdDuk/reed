<div align="center">

<img src="https://cdn.jsdelivr.net/gh/LORdDuk/reed@main/assets/logo.svg" width="72" alt="留白 · Reed" />

# 留白 · Reed

**安静、纸感、隐私优先的本地多格式阅读器，基于 Rust + Tauri 2 + Svelte 5。**

*A quiet, paper-like offline reader for Markdown, Office documents, ebooks, and PDFs.*

[![Windows](https://img.shields.io/badge/Windows-v2.0.0-233e38?style=flat-square)](https://github.com/LORdDuk/reed/releases/latest)
[![Android](https://img.shields.io/badge/Android-v2.0.0-c86a3b?style=flat-square)](https://github.com/LORdDuk/reed/releases/tag/android-v2.0.0)
[![License](https://img.shields.io/badge/license-MIT-6c757d?style=flat-square)](./LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows%20x64%20%7C%20Android-0078d4?style=flat-square)](#下载与使用)
[![Stack](https://img.shields.io/badge/stack-Rust%20%2B%20Tauri%202%20%2B%20Svelte%205-b7410e?style=flat-square)](#核心特性)

[简介](#简介) · [支持格式](#支持格式) · [核心特性](#核心特性) · [下载与使用](#下载与使用) · [常用快捷键](#常用快捷键) · [历史版本](#历史版本)

</div>

---

## 简介

**留白（Reed）** 是一款专注长文阅读的本地离线阅读器。**留白**是让文字与空间呼吸，**Reed** 既是 *read* 的谐音，也是古代造纸的芦苇。没有账号、没有云端依赖，也不堆砌编辑工具栏，把注意力还给正文与纸感排版。

## 支持格式

覆盖 **11 大格式 / 19 种扩展名**，打开文件、文件夹或直接拖入窗口即可阅读：

| 格式 | 扩展名 | 说明 |
| :--- | :--- | :--- |
| Markdown / MDX | `.md` `.markdown` `.mdown` `.mkd` `.mdx` | YAML Frontmatter、Alerts、LaTeX、Mermaid、代码高亮与可选安全内嵌 HTML |
| 纯文本 / 日志 | `.txt` `.log` | UTF-8 / UTF-16 / GBK / GB18030 自动识别、章节提取、日志着色与 Tail 跟踪 |
| 表格 | `.csv` `.tsv` | 分页表格、宽版横向滚动、排序筛选与单元格复制 |
| 离线网页 | `.html` `.htm` | 编码嗅探、HTML5 白名单净化与相对图片安全加载 |
| Word 文档 | `.docx` | 段落、列表、合并表格、脚注、书签、内嵌图片与封面提取 |
| Excel 表格 | `.xlsx` | 多工作表、合并单元格、超链接、日期与百分比格式化 |
| PowerPoint | `.pptx` | 幻灯片卡片、表格、内嵌图片、演讲者备注与缩略图封面 |
| EPUB 电子书 | `.epub` | EPUB 2 / 3 目录解析、内嵌插图与封面提取 |
| MOBI / AZW3 | `.mobi` `.azw3` | PalmDOC / HUFF-CDIC / KF8 解析、插图与封面提取 |
| PDF | `.pdf` | 分片流按需渲染、文本层复制、双页并排、缩略图与页面提取 |
| CBZ 漫画 | `.cbz` | 纯 Rust ZIP 归档解析、自然页序分页浏览、光栅魔数校验与封面提取 |

## 核心特性

- **纸感排版与阅读模式**：浅色 / 暖纸 / 深色 / 系统自适应，内置宣纸 / 墨绿护眼 / 羊皮纸 / 夜间纯黑 OLED 配色预设与自定义颜色；支持字号、行距、段距、版心、本机/自定义字体、首行缩进、盘古间距与离线繁简转换；提供滚动 / 翻页 / 双栏、极简多标签栏、双文档分屏对照、自动滚屏、PDF 重排视图与离线后台听书（Android 支持媒体通知、线控与蓝牙 AVRCP 媒体键）。
- **远程书库与自定义书源**：书架「＋ → 远程书库」支持添加 OPDS 1.2、WebDAV 与 RSS / Atom 订阅，直接浏览、搜书、追更并下载到本地；支持通过「规则导入」配置 ReedRule v1 与 Legado 静态子集书源（未预置第三方源，默认构建不含 JS 引擎，详见[规则示例与兼容范围](docs/source-rule-v1.md)）。登录凭据可选仅本次会话或由 Windows DPAPI / Android Keystore 加密保护；本地连载共用 256 MiB 缓存额度并支持在「本地容量」中查看与清理。
- **书架管理与知识联动**：书架与浏览记录独立管理，支持收藏、格式/目录快捷筛选、批量标签与移除、自定义元信息、阅读统计与 16 周热力图；支持文内查找、带上下文的跨工作区全文检索（含纯 Rust PDF 搜索）、`[[双链]]` 别名与 `#^block-id` 块引用、悬停预览浮窗、反链，以及离线查词（StarDict / TSV / JSON 本地词库）。
- **非侵入式批注与备份 v2**：四色划词高亮、PDF 文本层摘录与位置书签，支持应用数据目录或工作区 `.reed/` 便携同步，并提供全局批注汇总浏览、筛选、点击跳转与一键导出 Markdown；内置单文件阅读备份与校验恢复（含冲突双版本保留与按需分项恢复，不含书籍原文件、书源和凭据）。
- **桌面沉浸与移动原生体验**：Windows 端支持无边框沉浸（`Alt+B`）、背景 / 全部透明、窗口置顶（`Alt+T`）、鼠标穿透锁定（`Ctrl+Alt+L`）、原生 PDF 导出 / 打印、页面提取及 Ed25519 签名自动更新；Android 端支持 16 KiB 页面对齐、边缘沉浸排版、精简阅读栏、长按划词原生动作栏、桌面小组件与快捷方式。
- **本地隐私与安全边界**：纯 Rust 核心 `reader-core` 与 `reed-sources` 统一解析、检索、SSRF 防护与资源配额限制，HTML 经白名单净化，本地资源仅通过受限自定义协议加载。详见 [2.0.0 稳定性与发布验证记录](docs/stability-2.0.0.md)。

## 下载与使用

前往 [Windows 最新版 (v2.0.0)](https://github.com/LORdDuk/reed/releases/latest) 或 [Android 最新版 (android-v2.0.0)](https://github.com/LORdDuk/reed/releases/tag/android-v2.0.0) 查看说明并下载（所有历史版本见 [GitHub Releases](https://github.com/LORdDuk/reed/releases)）：

| 发布包 | 说明 |
| :--- | :--- |
| [`Reed_2.0.0_x64-setup.exe`](https://github.com/LORdDuk/reed/releases/download/v2.0.0/Reed_2.0.0_x64-setup.exe) | Windows x64 安装包 |
| [`reed-v2.0.0-win-x64-portable.zip`](https://github.com/LORdDuk/reed/releases/download/v2.0.0/reed-v2.0.0-win-x64-portable.zip) | Windows x64 绿色便携版 |
| [`reed-android-v2.0.0-arm64.apk`](https://github.com/LORdDuk/reed/releases/download/android-v2.0.0/reed-android-v2.0.0-arm64.apk) | Android `arm64-v8a` APK（16 KiB 页面兼容） |

自 `v2.0.0` 起 Windows 与 Android 统一版本号，分别通过 `vX.Y.Z` 和 `android-vX.Y.Z` 标签发布。

## 常用快捷键

| 快捷键 | 功能 |
| :--- | :--- |
| `Ctrl + O` / `Ctrl + Shift + O` | 打开文件 / 打开文件夹 |
| `Alt + Home` | 返回开始界面 / 书架 |
| `Ctrl + P` | 快速切换文档 |
| `Ctrl + F` / `Ctrl + Shift + F` | 文内查找 / 工作区全文检索 |
| `Ctrl + Shift + A` / `Ctrl + Shift + B` | 切换批注栏 / 添加书签 |
| `Ctrl + Shift + D` | 划词离线查词 |
| `Ctrl + \` | 开启或关闭双文档分屏对照 |
| `Ctrl + Shift + P` | 导出 PDF / 打印 |
| `Alt + B` / `Alt + T` / `Ctrl + Alt + L` | 无边框沉浸 / 窗口置顶 / 鼠标穿透锁定 |
| `Alt + S` | 自动滚屏 |
| `Alt + ← / →` | 阅读历史后退 / 前进 |
| `Ctrl + /` | 查看完整快捷键列表 |

## 历史版本

<details>
<summary>展开查看历史版本记录（v0.1.0 – v2.0.0）</summary>

完整变更记录与安装包请查看 [GitHub Releases](https://github.com/LORdDuk/reed/releases)。

- **v2.0.0 / Android v2.0.0**：双端统一版本号的里程碑大版本——新增远程书库与书源引擎 `reed-sources`（OPDS 1.2 / WebDAV / RSS & Atom / ReedRule v1 / Legado v3 静态子集，严格 SSRF/重定向/凭据域隔离与系统密钥库加密存储，本地连载 256 MiB 事务型缓存与容量管理）；新增阅读备份 v2（单文件分项导出、SHA-256 核对、冲突双版本保留与 Windows 锁冲突回滚恢复）；深度升级 Android 原生体验（16 KiB ELF/ZIP 兼容、targetSdk 37、前台离线听书与全链路 MediaSession/线控/蓝牙 AVRCP 媒体键控制、精简阅读顶底栏、PDF 重排与漫画阅读、自定义字体导入、长按划词原生动作栏、桌面小组件与快捷方式）；同步完成文档锚点定位、Windows 命令行冷启动文件直开、核心模块解耦与多轮全量安全稳定性审计修复。

- **Android v1.2.2**：修复 Android 自适应启动图标前景 `R` 标过大与传统圆图标裁边问题——将前景与单色层升级为无损 VectorDrawable（`108dp` 画布内缩至 `38dp` 安全区），背景升级为暖宣纸微渐变（`#F8F4EC → #EFE8D8`），并重生成 5 档平滑抗锯齿传统 `ic_launcher.png` / `ic_launcher_round.png`。

- **v1.9.1 / Android v1.2.1**：全面加固书架、备份、同步与检索可靠性（A01–A12）——书签/标签/自定义书目提交前校验容量拒绝超限写入且保留既有记录；分离文件夹与独立文件容量上限（20 文件夹 / 1,000 独立文件），两端书架支持虚拟滚动窗口与滚动锚点记忆并统一路径大小写比较规则；离线目录保留目录条目且支持重连核对与单条移出，活动文档断连后进度写入应用状态并提供失败重试入口；备份引入可选 `contentSha256` 摘要核对、重定位与旧备份确认对话框、全批预检及冲突双版本保留；两端统一漏搜原因提示（解析失败 / 不支持格式 / 无文本 PDF / 过大文件 / 扫描上限）；Android 端 SAF 升级为区分未知长度与零字节的两阶段可恢复清单同步，冷启动直达书架并修复外部 Intent 优先级与连续分享顺序队列。

- **Android v1.2.0**：升级移动端阅读、知识与书架体验——PDF 支持逐页拖动、`缩放与页面 / 阅读设置` 双 Tab 面板（连续调整不关窗、移动端缩略图抽屉可关闭）；知识页内嵌批注/正文实时检索与一键导出（防抖无闪空）；书架外置网格/列表切换并采用内联芦苇湖继续阅读卡片（暗色严格随 App `.mobile-dark` 同步）；新增手动「标记为已读完」及重读/移出自动重置，修复首页跨章/批注跳回定位、阅读底栏动态留白与 Toast 偏移；同时修复 Windows 8.3 短路径下旧版大状态文件只读恢复失败及 `run-cargo.mjs` 本地临时目录自动兜底。

- **Android v1.1.0**：重构独立移动端 UI 壳层（解决阅读工具栏叠层问题），全新「素笺扉页」单标题封面卡片、简洁书架与筛选/排序底栏、时间分组最近阅读、纯净移动端设置页、双 Tab 排版与阅读交互设置及定制松绿滑块；同时修复 Android 全量代码审核发现的 3 项 P1 与多项 P2/P3 问题（草稿发布元数据保护、批量选择与全选可见集隔离、硬件返回补齐全局模态层、SAF 空值与大小写防护、插件有界线程池、WCAG sRGB 亮度对齐、触控热区 44px 与弹层焦点管理、封面队列共享取消修复、继续阅读排除已读完等），并同步合并本地 14 项核心审计修复。

- **v1.9.0 / Android v1.0.0**：全面升级为「现代纸墨 · 方案 D」视觉体系（暖宣纸底色 + 墨青主色 + 陶土红点缀 + 极细发丝描边），书架升级为 Bento 继续阅读条与阅读统计卡片，封面卡片新增阅读进度与索引卡片样式；移动端升级为悬浮胶囊导航栏与独立知识面板，并同步发布 **Android v1.0.0**（独立版本号与 `release-metadata` 签名校验发布通道）。同时修复全局批注便携 sidecar 路径映射、SAF 增量同步配额与防误删、更新器 URL 端口/凭据校验、暗色/OLED 对比度与纸感预设泄漏、Android Kotlin 线程安全等全量审计问题。

- **v1.8.1**：全量代码审计安全与稳定性加固——Windows reparse point/junction 统一校验、分屏协议 `token` 令牌隔离与 `mdasset:`/`bookasset:` `Origin` 校验、Android CBZ/ZIP 嗅探与体积上限、IPv6 非公网段补全、Markdown 块 ID 线性化、PDF 总解压预算/CMap 上限/可取消解析、状态文件 16 MiB 防护、缓存锁毒化恢复、SVG `xlink:href` 与 CSS 注释绕过修复、双链预览竞态/弹窗焦点陷阱/Escape 关闭修复。
- **v1.8.0**：`backlinks` 新增 `mtime + size` 与文件句柄标识增量缓存（别名与出链解析提速）；将 `src-tauri/src/commands.rs` 按领域拆分为 8 个模块并从 `App.svelte` 提取 `tabSession.ts` / `bookCatalog.ts`；新增零依赖纯 Rust `.cbz` 漫画归档阅读器（11 大格式 / 19 种扩展名），支持自然页序分页、光栅魔数安全校验、书架封面提取与文件关联。
- **v1.7.0**：PDF 页面原生四色批注高亮层、自动裁白边与原色/暖纸/护眼/反色四档滤镜；新增极简多文档标签栏与 `[[双链]]` 悬停预览浮窗（支持标题/块引用/别名且无副作用）；新增宣纸/墨绿护眼/羊皮纸/夜间纯黑纸感预设与自定义配色，以及 16 周阅读热力图与书籍耗时排行面板；同时拆分 Vite vendor 分包优化构建性能。
- **v1.6.0**：书架与浏览记录彻底分离并优化欢迎开始界面；新增格式/目录快捷筛选、多选批量打标签/移除与自定义书籍元信息；全文检索支持上下文行预览与零依赖纯 Rust 跨文档 PDF 文本搜索；支持双链 frontmatter `aliases` 别名与 `#^block-id` 块引用跳转，并新增全局批注聚合浏览与 Markdown 导出。
- **v1.5.3**：精简 GitHub `README` 与简介，将自带示例收敛为单份《留白 · Reed 使用指南》；重构空状态/初装欢迎开始界面；补全书架卡片/文件夹/空白处右键菜单与「清空最近阅读记录 / 清空书架 / 重置阅读进度」，修复独立打开书籍移出书架不生效的问题。
- **v1.5.0 – v1.5.2**：双链/反链、LOG 着色与 Tail 跟踪、CSV/TSV 排序筛选、PDF 缩略图与页面提取、离线查词，以及全栈安全加固与竞态修复。
- **v1.4.0 – v1.4.1**：书签、书架标签与状态筛选、阅读统计、系统字体枚举、自动滚屏、离线听书、界面字体缩放与窗口几何记忆。
- **v1.2.0 – v1.3.1**：扩展至 10 大格式 / 18 种扩展名，重构为二阶书架首页 + 专注阅读页，支持真实封面提取与持久化排序。
- **v1.0.0 – v1.1.0**：正式发布 v1.0.0，新增桌面端无边框沉浸、透明护字、窗口置顶与鼠标穿透锁定。
- **v0.1.0 – v0.13.0**：从纯 Rust Markdown 核心起步，陆续落地 TXT / EPUB / PDF、KaTeX / Mermaid、自动更新、多根目录书架、全文检索、批注高亮、PDF 导出、双文档分屏与 Android 端适配。

</details>

## 开源协议

本项目基于 [MIT License](./LICENSE) 开源。
