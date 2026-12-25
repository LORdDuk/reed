<div align="center">

<img src="./assets/logo.svg" width="76" alt="留白 · Reed" />

# 留白 · Reed

**一款安静、纸感、隐私优先的本地多格式阅读器：Markdown、文本文档、表格、Office、电子书与 PDF，基于 Rust + Tauri 2 + Svelte 5。**

*A quiet, paper-like offline reader for Markdown, text and spreadsheets, Office files, ebooks, and PDFs, powered by Rust + Tauri 2 + Svelte 5.*

[![Version](https://img.shields.io/badge/version-v1.5.2-4a6b5d?style=flat-square)](https://github.com/LORdDuk/reed/releases)
[![License](https://img.shields.io/badge/license-MIT-6c757d?style=flat-square)](./LICENSE)
[![Rust](https://img.shields.io/badge/core-Rust%20%2B%20comrak-b7410e?style=flat-square)](#项目架构与扩展槽位)
[![Tauri](https://img.shields.io/badge/shell-Tauri%202%20%2B%20Svelte%205-24c8db?style=flat-square)](#本地开发与打包windows)
[![Platform](https://img.shields.io/badge/platform-Windows%20x64%20%7C%20Android-0078d4?style=flat-square)](#下载与使用)

[简介与理念](#简介与设计理念) · [核心特性](#核心特性) · [下载与使用](#下载与使用) · [方言与安全边界](#markdown-方言与安全边界) · [项目架构](#项目架构与扩展槽位) · [本地构建](#本地开发与打包windows) · [演进路线](#演进路线)

</div>

---

## 简介与设计理念

很多 Markdown 工具把重心放在“编辑”与“全能工作台”上：界面被边框、按钮、卡片和标签页塞满，真正用于长篇阅读的留白与质感反而退居其次。

**留白（Reed）** 想做的是一件更克制的事——**把注意力还给文字本身**（**留白**，是让正文与空间呼吸；**Reed**，既是 *read* 的谐音，也是古代造纸的芦苇）：

从长篇 Markdown 到工作簿和 PDF，Reed 尽量让阅读留在本地、让版心服务于内容：表格优先使用可用阅读宽度，超宽时仍可横向浏览；普通文档则保留适合长文阅读的版心。

- **二阶书架首页与去卡片化无边框层次**：启动进入安静的书架首页（`LibraryHome`，默认详细信息列表视图、支持网格切换与 EPUB/MOBI 真实封面按需提取），点击文档进入专注阅读页（`Alt+Home` 返回）；全界面弱化边框与阴影，以柔和底色色块区分模块，聚合设置弹窗（`AppSettingsModal`）与阅读设置三标签面板（`ReaderSettingsPopover`），让正文字体与留白成为视觉中心。
- **纸面层次、自定义字体与低干扰排版**：浅色、暖纸护眼、深色、系统自适应与专注模式配合字号、行距、**段距（`0.50`–`2.00em`）**、版心宽度、**字体预设（无衬线 / 衬线 / 楷体 / 等宽）、本机系统字体枚举与搜索选择**、**首行两字缩进、中英盘古间距、离线繁简转换**调节；支持**无边框沉浸模式（`Alt+B`）、背景透明 / 全部透明（含低透明度柔光护字）、窗口置顶（`Alt+T`）与窗口穿透锁定（`Ctrl+Alt+L`）**。
- **宽屏双栏翻页与原生 PDF 导出**：重排格式（Markdown / MDX / TXT / LOG / CSV / TSV / HTML / DOCX / EPUB / MOBI / AZW3）支持**滚动 / 翻页 / 双栏**三种阅读模式（宽屏自动双栏、窄屏自动回退单栏翻页，支持键盘与滚轮翻页及跨章节衔接），PDF 支持**双页并排**浏览；内置基于 Windows WebView2 `PrintToPdf` 的**原生 PDF 导出与 `@media print` 纸面打印样式**（`Ctrl+Shift+P`）。
- **一个 Rust 核心统领 10 大格式解析、检索、批注与安全边界**：将全部 18 种扩展名解析、目录抽取、全文检索、非侵入式批注存储、路径沙箱校验、资源额度限制与持久化状态统一收敛到独立 crate [`reader-core`](./crates/reader-core)，前端（Svelte 5）只负责轻量展示与交互。解析出的 HTML 与大纲（TOC）源自同一次 `comrak` AST 遍历，避免“目录跳转与正文锚点对不上”。
- **桌面端与移动端一致的沉浸体验**：Windows 桌面壳基于 Tauri 2 + 系统 WebView2，支持 Ed25519 签名自动更新、无边框融合标题栏与系统托盘；移动端提供沉浸纸感触控界面（顶部/底部半透明栏、半屏抽屉、轻点呼出与水平滑动翻页）及 Android SAF 流式导入/导出桥接（Android APK 随大版本 `v*.0.0` 或手动触发 Actions 构建）。核心编译启用尺寸优化与裁剪（按需懒加载 KaTeX、Mermaid、`highlight.js`、`pdf.js` 与完整 CJK CMap 字体映射）。

---

## 核心特性

### 阅读体验与界面布局
- **全格式本地阅读与富文档渲染（18 种扩展名 / 10 大格式）**：支持打开文件、整个本地文档目录、**窗口拖拽多文件打开与命令行/文件关联双击直达**，内置 `samples/` 示例文档：
  - **Markdown / MDX**（`.md` / `.markdown` / `.mdown` / `.mkd` / `.mdx`，上限 `10 MiB`）：YAML Frontmatter 元信息卡片、GitHub Alerts 提示块、LaTeX 数学公式（按需懒加载 KaTeX）、Mermaid 图表（懒加载 + 主题联动 + 灯箱放大 + **安全 SVG/PNG 导出**）、26+ 语言代码块高亮/复制/横向溢出提示、多图灯箱左右切换、外链确认打开、预计阅读时长统计，以及可选的**安全内嵌 HTML 开关**（经 Rust `ammonia` HTML5 白名单清洗）；
  - **纯文本 / 日志**（`.txt` / `.log`，上限 `50 MiB`）：UTF-8 / UTF-16 / GBK / GB18030 自动编码识别、章节 TOC 提取与超长文档按章分页；
  - **表格**（`.csv` / `.tsv`，上限 `20 MiB`）：RFC 4180 流式解析、多行引用转义、按页分段展示与表头冻结；滚动模式下使用宽版阅读区，超宽表格可横向滚动；
  - **离线网页**（`.html` / `.htm`，上限 `16 MiB`）：编码嗅探、`ammonia` HTML5 严格白名单消毒与相对图片安全重写（外部编辑禁止用浏览器直开本地 HTML）；
  - **Word 文档**（`.docx`，上限 `50 MiB`）：纯 Rust 解析段落样式、列表、多表头/合并表格、脚注、内部书签跳转、**真实封面提取**与内嵌图片（按 `H1` 自动分页）；
  - **Excel 表格**（`.xlsx`，上限 `50 MiB`）：纯 Rust 解析多工作表、共享字符串（忽略 `<rPh>` 注音）、1900/1904 日期与百分比格式、合并单元格与超链接，复用排序/筛选/单元格复制工具栏；表格版心跟随可用阅读区宽度，超宽列仍可横向滚动；
  - **PowerPoint 演示文稿**（`.pptx`，上限 `80 MiB`）：纯 Rust 将幻灯片渲染为柔和卡片（标题、列表、表格、SmartArt 文本、内嵌图片、跨页/外链跳转与可折叠演讲者备注），支持提取缩略图封面；
  - **EPUB 电子书**（`.epub`，上限 `100 MiB`）：EPUB 3 (`nav.xhtml`) 与 EPUB 2 (`toc.ncx`) 目录抽取、HTML5 消毒、**真实封面提取**与内嵌插图渲染；
  - **MOBI / AZW3 电子书**（`.mobi` / `.azw3`，上限 `80 MiB`）：支持 PalmDOC / HUFF-CDIC 解压与复合 KF8 电子书解析、真实封面与内嵌插图渲染（含 BMP 嗅探与 `rec/` 回退）；
  - **PDF 固定版式文档**（`.pdf`，上限 `200 MiB`）：基于 HTTP `Range` 分片流的按需渲染、CJK CMap 字体兼容、可复制文本层、缩放/旋转/夜间柔和反色及书签目录联动。
- **二阶书架首页、多根目录管理与实时文件监听**：启动默认展示详细信息列表视图（`LibraryHome`，可切换网格视图），仅在书籍自带真实封面时展示封面图（EPUB / MOBI / DOCX 按需提取，后端 `Semaphore` 并发限流 + 前端 `inFlightCovers` 去重与 LRU 缓存），支持**全部 / 收藏 / 最近 / 文件夹**筛选、**阅读状态筛选（未读 / 在读 / 已读）**、**书籍标签管理（`#tag` 筛选与编辑弹窗）**、实时搜索与右键操作；阅读页左侧文件树支持**同时挂载多个文件夹与独立文件**（上限 20 个根）、格式徽标、**收藏/置顶文档**（`Ctrl+D`）、按**名称/修改时间**排序与**拖拽调整侧栏宽度**；全局设置收拢于 `AppSettingsModal`（含本地**阅读统计**：今日 / 近 7 天 / 累计时长），阅读页排版/窗口/应用收拢于 `ReaderSettingsPopover`；内置基于 `notify` 的有界实时文件监听。
- **书签、自动滚屏与离线听书（v1.4.0）**：右侧栏升级 **`目录 | 批注 | 书签`** 三标签，支持 `Ctrl+Shift+B` 一键添加/跳转/删除位置书签（每篇上限 `100` 条）；支持 **`Alt+S` 无级变速自动滚屏**（`rAF` 平滑驱动，手滚自动暂停）；支持基于系统 `speechSynthesis` 的**离线听书**（悬浮控制条 + 当前朗读段落柔和底色高亮，无外部联网请求）。
- **无边框、透明与窗口穿透锁定（Windows 桌面端）**：
  - **无边框沉浸阅读**（`Alt+B`）：隐藏标题栏与侧栏，仅在鼠标悬停顶部时浮出轻量控制条（`BorderlessHoverBar`）；
  - **背景透明 / 全部透明**：可自由调节不透明度（`Ctrl+Alt+↑/↓`），背景低透明度时自动叠加柔光护字；全局模态框独立置于透明容器之外，确保可读性与层级不被遮挡；
  - **窗口置顶**（`Alt+T`）与**鼠标穿透锁定**（`Ctrl+Alt+L` 全局热键，或托盘右键解锁）：锁定后保留顶部可拖拽手柄（`LockedDragHandle`）与快捷菜单，兼顾摸鱼/对照阅读与随时拖动调整位置。
- **文内查找与工作区全文检索**：
  - `Ctrl+F` **文内查找**：基于 CSS Custom Highlight API（无损 DOM），支持全部文本/电子书/表格/PDF 格式、`Aa` 区分大小写与 `F3 / Shift+F3` 步进。
  - `Ctrl+Shift+F` **工作区全文检索**：跨所有已打开工作区检索 `MD / MDX / TXT / LOG / CSV / TSV / HTML / DOCX / XLSX / PPTX / EPUB / MOBI / AZW3` 正文（17 种扩展名 / 9 大格式，PDF 除外），支持大小写、格式芯片与文件夹/子目录范围筛选、LRU 缓存、实时取消、Unicode 安全折叠与章节/行号直达。
- **非侵入式侧车批注与高亮（`Ctrl+Shift+A`，支持 PDF）**：
  - 支持**应用数据目录**（`<app_data_dir>/annotations/<sha256>.json`）与**工作区便携同步模式**（`<root>/.reed/annotations/<sha256>.json`，便于随 Git/网盘跨设备同步，写时自动从应用目录迁入并拒绝符号链接）；
  - 支持 Markdown / TXT / EPUB 划词悬浮条快速四色高亮（暖黄 / 苔绿 / 靛蓝 / 绛粉）与 **PDF 文本层划词摘录 + 页级批注**，右侧栏 **`目录 | 批注`** 双标签管理（按颜色筛选、跳回原文/页码、孤立标记提示、内联编辑）；
  - 重命名文档自动迁移批注侧车，移入回收站自动清理；支持一键**复制或原生对话框导出 `.md` 批注笔记**，以及**配置与批注 JSON 备份导出/导入**（不包含 `raw_html_policy` 安全策略以防跨机提权）。
- **双文档分屏对照（`Ctrl+\`）**：
  - 宽屏（`>= 900px`）下支持左右并排阅读两篇文档（Markdown / TXT / EPUB / PDF 任意组合），可拖拽调节比例并记住偏好、一键交换左右文档、独立切换章节与实时文件监听同步；
  - 副窗格自定义协议 URL 自动附加 `?pane=secondary` 隔离至独立 `secondary_scope`，导出/打印 PDF 时自动隐藏副窗格。
- **原生 PDF 导出与纸面打印（`Ctrl+Shift+P`）**：
  - 桌面端基于 Windows WebView2 `ICoreWebView2_7::PrintToPdf` 实现 `PdfExporter` 接口，配合原子暂存与 `%PDF-` 文件头校验，安全导出当前 Markdown / TXT / EPUB 章节；
  - 支持 A4 / Letter 纸张、纵向 / 横向、纯白纸面 / 暖纸护眼风格、背景底色开关（保留底色 / 极简省墨），导出或系统打印时自动将 Mermaid 图表切换至浅色纸面配色并在结束后无损恢复。
- **高效导航与自动更新**：支持阅读历史前进/后退（`Alt+←/→`、鼠标侧键）、快速切换文档（`Ctrl+P`）、快捷键速查（`Ctrl+/`）、专注模式、系统托盘常驻、自定义 NSIS 安装包品牌图标与向导图，以及 **Ed25519 签名应用内自动更新**。

### 安全性、稳定性与性能约束
- **事务化工作区切换与持久化**：状态文件、批注侧车与 Markdown 导出均采用 `NamedTempFile::persist` 原子替换策略，配合后端请求序号校验避免并发竞态；损坏或不可读的批注侧车拒绝覆盖写，防止数据丢失。
- **严格沙箱与受限本地资源加载**：默认禁用原始 HTML 渲染（`RawHtmlPolicy::Omit`），开启「安全内嵌 HTML」时统一经 `ammonia` HTML5 白名单清洗；仅通过受限自定义协议加载授权工作区资源（`mdasset://`、`bookasset://`、`pdfdoc://`），不开放全局 `file://` 权限；文档、搜索、解析器与内嵌资源读取在范围校验后复用已验证文件句柄，配合有界读取严拒忽略目录、UNC/网络路径、路径替换竞态与符号链接绕过；导出 SVG 经 `roxmltree` 严格校验，应用内更新器仅允许 GitHub 官方 HTTPS 域名与 `128 MiB` 上限。
- **明确的读取、扫描与解压上限**：针对超大仓库、巨型文档与压缩包提供防卡死、虚拟化分页卸载、EPUB 累计原始解压字节预算及防 ZIP 炸弹保护。

---

## 下载与使用

> 当前桌面端发布版本为 **v1.5.2 正式版（Windows x64）**，需要 Microsoft Edge WebView2 Runtime（现代系统通常已内置）；Android 端 `aarch64` APK 随大版本（如 `v1.0.0`）发布或通过 GitHub Actions 手动触发构建。

前往 [GitHub Releases](https://github.com/LORdDuk/reed/releases) 下载对应构建产物：

| 发布包 | 说明 | 适用场景 |
|---|---|---|
| `Reed_1.5.2_x64-setup.exe` | Windows x64 安装程序（NSIS，支持应用内一键自动更新） | 希望直接安装、创建快捷方式与文件关联 |
| `reed-v1.5.2-win-x64-portable.zip` | Windows x64 绿色便携版（解压即用） | 免安装运行，内含主程序、`WebView2Loader.dll` 与 `samples/` |
| `reed-android-aarch64-apk`（大版本 / Actions Artifact） | Android `arm64-v8a` 测试签名 APK | 移动端体验沉浸纸感触控阅读与 SAF 文档导入 |

### 常用快捷键
| 快捷键 | 功能 |
|---|---|
| `Ctrl + O` / `Ctrl + Shift + O` | 打开文件 / 打开文件夹 |
| `Alt + Home` | 返回二阶书架首页 |
| `Ctrl + P` | 快速切换文档、收藏与最近阅读 |
| `Ctrl + D` / `Ctrl + E` | 收藏/取消收藏当前文档 / 在外部编辑器中打开 |
| `Ctrl + Shift + P` | 导出为 PDF / 系统打印 |
| `Ctrl + F` | 当前文档内查找（含 PDF） |
| `Ctrl + Shift + F` | 工作区全文搜索（17 种扩展名 / 9 大格式，PDF 除外） |
| `Ctrl + Shift + A` / `Ctrl + Shift + B` | 打开或切换右侧批注栏 / 为当前位置添加书签 |
| `Ctrl + Shift + D` | 划词离线查词（StarDict / TSV / JSON 本地词库） |
| `Alt + S` | 开启/暂停自动滚屏阅读 |
| `← / → / PgUp / PgDn` | 分页/双栏模式翻页（PDF 同步支持） |
| `Ctrl + B` / `Ctrl + \` | 展开/收起左侧文件栏 / 开启或关闭双文档分屏对照 |
| `Alt + B` / `Alt + T` | 切换无边框沉浸模式 / 切换窗口置顶 |
| `Ctrl + Alt + L` | 全局热键锁定/解锁窗口鼠标穿透 |
| `Ctrl + Alt + ↑ / ↓` | 透明模式下微调不透明度 |
| `Alt + ← / →`（或鼠标侧键） | 阅读历史后退 / 前进 |
| `F3 / Shift + F3` | 下一个 / 上一个查找匹配 |
| `Ctrl + /` | 打开快捷键速查 |

---

## Markdown 方言与安全边界

为了确保文档解析可预期、大纲同步一致以及本地阅读安全，当前版本固定采用 [`gfm-commonmark`](./crates/reader-core/src/dialect.rs) 解析配置：

### 1. 支持与保留的语法能力

| 能力项 | 当前状态 | 说明 |
|---|---|---|
| CommonMark 基础语法 | 已启用 | 标题、列表、引用、代码块、链接、图片等 |
| GFM 扩展 | 已启用 | `table`、`tasklist`、`strikethrough`、`autolink`、`footnotes` |
| 源码位置与标题锚点 | 已启用 | 启用 `sourcepos`（`data-sourcepos`）与 `header_id_prefix`，与 TOC 共用一次遍历 |
| LaTeX 数学公式 / Mermaid | **已启用** | `math_dollars` + `math_code` 启用，前端按需懒加载 KaTeX 与主题联动 Mermaid（支持 SVG/PNG 导出） |
| YAML Frontmatter / Alerts | **已启用** | `front_matter_delimiter` (`---`) 抽取可折叠元信息卡片；`alerts` 支持 `NOTE`/`TIP`/`IMPORTANT`/`WARNING`/`CAUTION` |
| 原始内嵌 HTML | **可选（默认关闭）** | 默认 `omit`；开启「安全渲染」后经 `ammonia` HTML5 白名单清洗（支持 `<details>`、`<kbd>`、`<mark>` 等）并过滤脚本与危险标签 |

### 2. 资源配额与沙箱边界

所有文件读取、检索与资源访问均由 [`workspace.rs`](./crates/reader-core/src/workspace.rs)、[`search.rs`](./crates/reader-core/src/search.rs) 与 [`annotations.rs`](./crates/reader-core/src/annotations.rs) 统一裁决：

| 保护项 | 默认阈值 / 规则 | 用途 |
|---|---|---|
| 最大目录扫描深度 | `12` 层（`MAX_SCAN_DEPTH`） | 防止深层嵌套或符号链接循环扫描 |
| 最大收录文档数 | `5,000` 篇（`MAX_SCAN_FILES`） | 超过后标记 `truncated` 并向前端提示 |
| 单次扫描遍历条目上限 | `50,000` 条（`MAX_SCAN_ENTRIES`） | 避免含大量非文档文件的目录拖慢枚举 |
| 单篇 Markdown / MDX 大小上限 | `10 MiB`（`MAX_DOCUMENT_BYTES`） | 防止超大文本一次性阻塞解析与渲染 |
| 单个 TXT/LOG / 表格 / HTML 上限 | `50 MiB` / `20 MiB` / `16 MiB` | TXT 超 `256 KiB` 自动分页；CSV/TSV 限 `200,000` 行 / `256` 列 |
| 单个 DOCX / MOBI/AZW3 / EPUB / PDF 上限 | `50 MiB` / `80 MiB` / `100 MiB` / `200 MiB` | EPUB 单章 `8 MiB`；MOBI/AZW3 含 HUFF/CDIC 与 DAG 步数预算；PDF 分片 `8 MiB` |
| 全文搜索安全预算 | 单次 `2,000` 文件 / 未缓存扫描 `128 MiB` / EPUB 累计解压 `16 MiB` / LRU 缓存 `64 MiB` | 防止搜索内存暴涨与 EPUB 压缩炸弹 |
| 批注限制 | 单篇最多 `500` 条（单条引文 `4,000` 字符、备注 `10,000` 字符，侧车文件上限 `4 MiB`） | 侧车 JSON 原子写入、导出限定绝对路径 Markdown 扩展名 |
| 单个本地/内嵌图片资源上限 | `20 MiB`（`MAX_ASSET_BYTES`） | 通过 `mdasset://` 与 `bookasset://` 协议读取并严格防 ZIP 炸弹 |
| 允许的本地图片扩展名 | `png` `jpg` `jpeg` `gif` `webp` `svg` `bmp` `ico` `avif` | 非白名单或跨出工作区路径一律拒绝 |

---

## 项目架构与扩展槽位

```text
reed/
├── assets/                   # 品牌矢量 Logo 与自适应系统托盘原稿
├── crates/
│   └── reader-core/          # 与 UI 无关的纯 Rust 核心库
│       └── src/
│           ├── dialect.rs    # gfm-commonmark 方言与安全配置
│           ├── format.rs     # 多格式文件类型路由 (DocumentFormat)
│           ├── markdown.rs   # comrak 单次 AST 解析与 TOC 抽取
│           ├── plaintext.rs  # TXT/LOG 编码探测、章节识别、分页渲染与检索分段提取
│           ├── tabular.rs    # CSV/TSV RFC 4180 流式解析与分页表格渲染
│           ├── html.rs       # HTML 编码嗅探、ammonia 消毒与相对资源重写
│           ├── docx.rs       # 纯 Rust DOCX 结构/表格/脚注/内嵌图片解析与分页
│           ├── epub.rs       # 纯 Rust ZIP/OPF/NCX/XHTML 解析、封面提取与消毒
│           ├── mobi.rs       # 纯 Rust PalmDOC/HUFF-CDIC/KF8 解析、封面与插图读取
│           ├── pdf.rs        # 纯 Rust PDF 魔数校验与 HTTP Range 沙箱分片读取
│           ├── search.rs     # 工作区全文检索引擎 (SearchEngine 实现 + LRU 缓存)
│           ├── annotations.rs # 非侵入式侧车批注存储 (AnnotationStore 实现 + SHA-256 + 导出)
│           ├── workspace.rs  # 工作区扫描、路径沙箱、SVG 导出校验与配额限制
│           ├── state.rs      # 多根目录/阅读位置/窗口与偏好持久化 (NamedTempFile::persist)
│           ├── extensions.rs # 扩展 trait 定义
│           └── error.rs      # 统一错误类型
├── src-tauri/                # Tauri 2 桌面宿主层（IPC、监听、更新、托盘、自定义协议）
│   └── src/
│       ├── commands.rs       # 前端调用命令、工作区事务、封面提取、安全重命名/回收站、检索、批注与 PDF 导出
│       ├── window_mode.rs    # 无边框/透明/置顶/穿透锁定与全局热键状态机
│       ├── pdf_export.rs     # Windows WebView2 PrintToPdf 导出器 (PdfExporter 实现)
│       ├── mobile_io.rs      # Android SAF (content://) 导入/导出桥接与魔数识别
│       ├── protocol.rs       # mdasset://、bookasset:// 与 pdfdoc:// (Range + CORS) 协议处理器
│       ├── watcher.rs        # notify 多根目录有界实时文件变更监听（桌面端条件编译）
│       ├── updater.rs        # Ed25519 签名自动更新器（GitHub HTTPS 白名单 + 128 MiB 上限）
│       ├── state.rs          # 进程内并发、授权令牌、分屏作用域与请求序号状态
│       └── tray.rs           # 无底自适应系统托盘与优雅退出协调（桌面端条件编译）
├── src/                      # Svelte 5 + Vite + TypeScript 轻量阅读界面
│   ├── App.svelte
│   ├── app.css               # 纸感主题、无边框色块层次、透明/护字与 @media print 样式
│   └── lib/
│       ├── annotations.ts    # DOM 文本引文锚定、重定位与高亮优先级控制
│       ├── findInDocument.ts # 文内查找与 CSS Custom Highlight API 封装
│       ├── navigationHistory.ts # 阅读历史栈
│       ├── renderPipeline.ts # KaTeX / Mermaid（含 SVG 清洗） / 代码高亮 / 批注增强管线
│       ├── typography.ts     # 字体预设栈与自定义字体安全清洗
│       └── components/       # LibraryHome, BookCoverCard, AppSettingsModal, ReaderSettingsPopover,
│                             # Toolbar, FileTree, MarkdownView, PdfView, TocSidebar,
│                             # BorderlessHoverBar, LockedDragHandle, WindowModePopover,
│                             # ExportPdfDialog, WorkspaceSearchModal, AnnotationsPanel,
│                             # FindBar, QuickSwitcher, ContextMenu, RenameDialog, ShortcutsDialog 等
└── samples/                  # 内置示例文档与架构图资源
```

[`crates/reader-core/src/extensions.rs`](./crates/reader-core/src/extensions.rs) 中，`SearchEngine`（`WorkspaceSearchEngine`）、`AnnotationStore`（`FileAnnotationStore`）、`DocumentHook`（`DocumentHookPipeline`：内置 `FrontMatterTitleHook`、`ReadingTimeHook`）、文件监听（`watcher.rs`）以及 `PdfExporter`（`WebView2PdfExporter`）均已正式落地。

---

## 本地开发与打包（Windows）

### 环境要求
- **Node.js**（建议 22 LTS 或以上）与 `npm`
- **Rust 工具链**（`rustc` / `cargo`，需搭配可用的 Windows 链接器；本地开发支持 MinGW GNU 工具链，GitHub Actions CI 与 Release 使用 MSVC 工具链，见 [`src-tauri/Cargo.toml`](./src-tauri/Cargo.toml) 中桌面端 `rlib` 配置说明）
- **Microsoft Edge WebView2 Runtime**（Windows 10/11 通常已预装）

### 常用命令

```powershell
# 1. 安装前端依赖
npm ci

# 2. 启动桌面开发窗口（热重载）
npm run tauri dev

# 清理可再生成的 Rust/Vite/PDF.js 产物（不会删除 node_modules/ 或 release/）
npm run clean

# 3. 一键执行完整本地门禁（svelte-check、测试类型检查、Vitest 前端/组件测试、构建、rustfmt、Clippy、Rust 单元测试）
npm run verify

# 也可按需分步运行：
npm run verify:fast   # 跳过 vite build，加速开发迭代
npm run check         # svelte-check
npm run check:tests   # tsc -p tsconfig.test.json --noEmit
npm test              # Vitest + happy-dom（前端与 Svelte 5 组件测试）
npm run test:watch    # Vitest 监听模式
npm run lint:rust     # cargo clippy --workspace --all-targets --locked -- -D warnings（自动探测本地 Rust/MinGW）
npm run fmt:rust      # cargo fmt --all -- --check
npm run test:rust     # cargo test --workspace --locked（Rust 单元与集成测试）

# 4. 打包 Windows 安装程序与独立可执行文件
npx tauri build --bundles nsis -- --locked

# 5. Android 目标交叉检查与 APK 构建（需安装 JDK 17 + Android SDK/NDK）
node scripts/run-cargo.mjs check -p reader-core --target aarch64-linux-android
try {
  node scripts/prepare-android-cargo.mjs
  npx tauri android init --ci
  npx tauri android build --apk --target aarch64
} finally {
  # 无论成功失败都还原被临时改写的 src-tauri/Cargo.toml
  node scripts/prepare-android-cargo.mjs --restore
}
```

打包产物位于 `target/release/reed.exe` 与 `target/release/bundle/nsis/Reed_1.5.2_x64-setup.exe`；Android APK 亦可通过 [`.github/workflows/android.yml`](./.github/workflows/android.yml) 手动触发或打 `v*.0.0` 大版本标签由 GitHub Actions 自动构建。

> `scripts/prepare-android-cargo.mjs` 会临时改写被 Git 跟踪的 `src-tauri/Cargo.toml` 的 `crate-type`；本地构建结束后请运行 `node scripts/prepare-android-cargo.mjs --restore` 还原（GitHub Actions 的 Android 工作流已用 `trap ... EXIT` 与 `always()` 步骤自动还原）。

> 开发者在未配置 `TAURI_SIGNING_PRIVATE_KEY` 环境变量的本地环境打包时，可附加 `--config '{"bundle":{"createUpdaterArtifacts":false}}'` 跳过更新器签名产物生成（不影响 `npm run tauri dev` 与 `cargo test`）。

---

## 演进路线

- [x] **v0.1.0**：Rust 单核解析与 TOC 同步、纸感多主题与排版调节、窄屏自适应、安全路径沙箱与 `mdasset://` 图片协议、阅读进度持久化、Windows x64 安装包与绿色版发布
- [x] **v0.2.0**：无边框融合标题栏与嵌入式圆角阅读画布、全新几何书脊 R 品牌标识（C1）与无底深浅自适应托盘图标（N1）、单实例保护、系统托盘与关闭确认弹窗、历史路径规范化去重
- [x] **v0.3.0**：核心多格式文档抽象 `DocumentFormat`，支持 TXT 阅读（UTF-8 / UTF-16 / GBK / GB18030 自动编码识别、中英文章节 TOC 提取、>256 KiB 长文本按章分页与跨节进度恢复）
- [x] **v0.4.0**：接入 EPUB 电子书阅读（纯 Rust ZIP/OPF/nav.xhtml/toc.ncx 目录抽取、ammonia HTML5 消毒、`bookasset://` 内嵌插图安全协议与跨章节引用跳转）
- [x] **v0.5.0 – v0.5.3**：接入 PDF 固定版式阅读（Rust `pdfdoc://` Range 分片流协议、CORS/CSP 防护、懒加载 `pdf.js` 虚拟化高 DPI 渲染与书签大纲联动），打磨多格式稳定性与关闭进度保护
- [x] **v0.6.0 – v0.6.2**：接入 LaTeX 数学公式（KaTeX）、Mermaid 图表（主题联动与灯箱缩放）、代码高亮/复制/横向溢出提示、图片灯箱、外链默认浏览器确认打开、受控安全内嵌 HTML 开关、拖拽与 CLI 打开，并完成全量安全与并发审计加固
- [x] **v0.7.0**：接入 Tauri 官方 Ed25519 签名应用内自动更新与 GitHub Actions 签名发版流水线（自动生成 `latest.json` 与 `.sig`）
- [x] **v0.8.0**：多根目录书架、右键菜单与安全文件操作（重命名/资源管理器定位/系统回收站）、NSIS 安装包品牌图标与向导图、实时文件监听（`notify`）、文内查找（`Ctrl+F` 含 PDF）、阅读历史前进/后退、快速切换（`Ctrl+P`）、快捷键速查（`Ctrl+/`）及 CI 流水线
- [x] **v0.9.0**：工作区全文检索（`Ctrl+Shift+F`，跨多根目录搜索 MD / TXT / EPUB，LRU 缓存与 Unicode 安全匹配）、非侵入式侧车批注与四色高亮（`Ctrl+Shift+A`，支持选区悬浮条、编辑弹层、重命名迁移、删除清理及复制/导出 Markdown 笔记），并完成全量安全与并发自检修复
- [x] **v0.10.0 – v0.10.1**：原生 WebView2 PDF 导出与 `@media print` 纸面打印样式（`Ctrl+Shift+P`，支持 A4/Letter、纵横向、纯白/暖纸风格、背景开关与 Mermaid 浅色自动切换）、字体预设/安全自定义系统字体与段距自定义（`0.50`–`2.00em`）、宽屏双栏/翻页阅读模式（含窄屏自适应与跨章节衔接）及 PDF 双页并排浏览，并完成全量审计加固
- [x] **v0.11.0**：YAML Frontmatter 可折叠元信息卡片、GitHub Alerts 提示块、`DocumentHookPipeline` 扩展管线、中英混合字数与预计阅读时长、侧栏 `MD` 格式徽标、收藏置顶（`Ctrl+D`）、文件树按名称/修改时间排序、侧栏拖拽调宽、外部编辑器打开（`Ctrl+E`）、同文档多图/图表灯箱左右切换及 Mermaid SVG/PNG 导出
- [x] **v0.12.0**：双文档分屏对照（`Ctrl+\`，`?pane=secondary` 协议范围隔离、拖拽比例、交换与实时监听同步）、工作区 `.reed/annotations/` 便携批注同步模式与配置/批注 JSON 备份导出导入（剔除 `raw_html_policy`）、PDF 文本层划词摘录与页级批注、以及基于 Node 原生运行器的前端单元测试（`npm test`）与 CI 接入
- [x] **v0.13.0**：宿主层桌面/移动平台解耦（`cfg(desktop)` vs `cfg(mobile)` 与能力拆分）、Android SAF (`content://`) 流式导入/导出桥接与魔数格式识别（`mobile_io.rs`）、移动端沉浸纸感触控界面（`MobileChrome`、顶部/底部浮层与半屏抽屉、轻点呼出与水平滑动翻页、安全区适配）、Vitest + happy-dom + Svelte 5 组件测试升级、以及 Android 目标交叉检查与 GitHub Actions APK 构建流水线
- [x] **v1.0.0 正式版**：全栈安全与并发深度自审加固（跨窗格 `mdasset` / `?pane=secondary` 协议严格隔离、`secondary_scope` 全生命周期回收、便携批注侧车 `4 MiB` 读取上限与防复活/防越界、导出路径绝对路径与符号链接防御、YAML Frontmatter 块标量与行内注释完善、分屏副窗格 `CSS.highlights` 与快捷键隔离、移动端浮层防遮挡 / 硬件返回键 `popstate` / 弹窗无障碍修复、Android SAF `persist_noclobber` 与格式校验加固、Android 零警告交叉编译及 CI/Release/Android 流水线统一），正式发布 `v1.0.0`
- [x] **v1.1.0**：桌面端无边框模式（`Alt+B` 悬浮微条）、背景透明与全部透明模式（含低透明度柔光护字与 `Ctrl+Alt+↑/↓` 调节）、窗口置顶（`Alt+T`）及窗口鼠标穿透锁定（`Ctrl+Alt+L` 全局热键 + 可拖拽手柄与快捷菜单）
- [x] **v1.2.0**：纯 Rust 多格式引擎大幅扩展，新增 MDX、LOG、CSV/TSV（RFC 4180 分页表格）、HTML/HTM（编码探测与 HTML5 消毒）、DOCX（Word 结构/表格/脚注/图片）以及 MOBI/AZW3（PalmDOC/HUFF-CDIC/KF8 电子书），全面接入全文检索与阅读进度
- [x] **v1.3.0**：全新二阶界面（书架首页 `LibraryHome` → 专注阅读页）、默认详细信息列表视图与 EPUB/MOBI 真实封面按需提取、去卡片化无边框色块层次、设置入口聚合（`AppSettingsModal` + `ReaderSettingsPopover`），并完成全栈安全、并发、解析器与前端交互三轮对抗式自审全量加固
- [x] **v1.3.1**：终审遗留项稳固收口——`validate_exported_svg` 升级严格元素/命名空间/CSS/PI 白名单、Mermaid SVG 改为惰性 `DOMParser` 解析净化后入 DOM、已删除文档关闭/隐藏至托盘不再误报保存错误、书架首页搜索框中文输入法 `Escape` 防误清空、新增持久化排序菜单（最近阅读 / 名称 / 进度 / 格式）与最近记录单项移出/失效清理，并将 GitHub Actions 升至 Node 24 主版本
- [x] **v1.4.0**：阅读功能与书架体验进阶——新增位置书签（`Ctrl+Shift+B`、`目录 | 批注 | 书签` 三标签）、书架标签管理（`#tag` 筛选/编辑弹窗）与阅读状态筛选（未读 / 在读 / 已读）、本地阅读统计（今日 / 近 7 天 / 累计，90 天日度记录）、DOCX 真实封面按需提取、Windows 注册表系统字体枚举与搜索、首行两字缩进与中英盘古间距、离线繁简转换、自动滚屏（`Alt+S`）及系统 `speechSynthesis` 离线听书
- [x] **v1.4.1**：设置体验与窗口细节打磨——设置页「检查更新」改为弹窗内联交互（展示检查中、最新状态、错误提示及新版本说明/下载进度，下载期防误关；侧栏/阅读设置改为轻提示）；新增**界面字体与字号设置（12–18px）**（系统/无衬线/衬线/楷体 + 本机字体搜索 + 全局 `--ui-font-scale` 独立缩放）、**记住窗口大小与位置**（含多显示器安全恢复与一键重置默认尺寸）、重设计右上角**圆角柔光窗口控制按钮**（柔和关闭悬停态与统一 16px 描边图标），并包含 Windows 8.3 短路径删除态展开修复
- [x] **v1.5.0**：知识联动与专业格式精修——接入 **`[[双链]]` 解析跳转与工作区反向链接**（`目录` 栏底部折叠反链抽屉 + `目录` 关键词筛选）、**LOG 日志级别着色/筛选（含堆栈跟踪继承）与 Tail 实时跟踪**、**CSV/TSV 表头点击排序（数字+中文）/列筛选/单元格快捷复制**、**PDF 页面缩略图抽屉（按需懒渲染）与页面范围提取导出（纯 Rust JPEG-to-PDF 原子写入）**，以及**纯本地离线查词**（支持 StarDict `.ifo/.idx/.dict/.dict.dz` dictzip 随机解压及 TSV/JSON 词库、`Ctrl+Shift+D` 与「存为批注」）
- [x] **v1.5.1**：安全与稳定性维护更新——文档、搜索、容器解析及内嵌资源统一复用范围校验后的文件句柄，降低路径替换竞态风险；补强 DOCX/XLSX/PPTX/EPUB/MOBI/PDF 的边界校验、搜索缓存与异常输入回归测试；完善 PDF 提取/旋转、词典与反链交互；XLSX/CSV/TSV 滚动阅读改用宽版版心，超宽表格仍可横向滚动，并新增可再生成产物清理命令 `npm run clean`。
- [x] **v1.5.2**：全栈审计安全加固与竞态修复——状态文件在非 `NotFound` 读错误及损坏备份失败时进入只读降级拒覆保护并采用唯一 `.corrupt` 备份；更新器增加重定向主机/跳数校验与 `128 MiB` 流式下载即时中止；移除 `app_data_dir()` 失败时共享临时目录回退；前后端同步拦截回环/链路本地/私网外链并统一校验更新与确认栏入口；Mermaid `<style>` 严格按 SVG ID 限定作用域并拦截 `fixed`/`sticky` 定位，Markdown 正文与灯箱 SVG 增加客户端 `sanitizeRenderedHtml` / SVG 二次净化防御深度；EPUB 索引缓存加入首尾内容指纹且仅对外链追加 `noopener noreferrer`，DOCX 脚注增加独立 `2 MiB` 输出上限，PDF 导出改用 `persist_noclobber`，重命名改用原子 `rename_no_replace` 并显式上报回滚错误，Windows 路径组件匹配统一 Unicode 小写折叠与词典绝对路径校验，补充 `CoInitializeEx` 失败早退与 CSP `frame-ancestors 'none'`；修复 `watcher` 溢出置脏与统一锁中毒恢复策略，前端改用非阻塞事件订阅、补齐窗口模式/阅读时长/最大化/`PdfView` 动态导入竞态守卫、完善 TTS 异常保护与回退 `voiceURI` 同步，并将 `LibraryHome` 封面抓取并发限流与缓存失效上移至模块级共享队列。

---

## 开源协议

本项目基于 [MIT License](./LICENSE) 开源。欢迎通过 Issue 反馈问题、提出排版与功能建议，或参与后续模块共建。
