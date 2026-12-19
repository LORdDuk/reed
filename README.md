<div align="center">

<img src="./assets/logo.svg" width="76" alt="留白 · Reed" />

# 留白 · Reed

**一款安静、有纸感、以 Rust 为核心的本地多格式阅读器（Markdown / TXT / EPUB / PDF）**

*A quiet, paper-like local reader for Markdown, TXT, EPUB, and PDF built on a Rust core.*

[![Version](https://img.shields.io/badge/version-v0.7.0-4a6b5d?style=flat-square)](https://github.com/LORdDuk/reed/releases)
[![License](https://img.shields.io/badge/license-MIT-6c757d?style=flat-square)](./LICENSE)
[![Rust](https://img.shields.io/badge/core-Rust%20%2B%20comrak-b7410e?style=flat-square)](#项目架构与扩展槽位)
[![Tauri](https://img.shields.io/badge/shell-Tauri%202%20%2B%20Svelte%205-24c8db?style=flat-square)](#本地开发与打包windows)
[![Platform](https://img.shields.io/badge/platform-Windows%20x64-0078d4?style=flat-square)](#下载与使用)

[简介与理念](#简介与设计理念) · [核心特性](#核心特性) · [下载与使用](#下载与使用) · [方言与安全边界](#markdown-方言与安全边界) · [项目架构](#项目架构与扩展槽位) · [本地构建](#本地开发与打包windows) · [演进路线](#演进路线)

</div>

---

## 简介与设计理念

很多 Markdown 工具把重心放在“编辑”与“全能工作台”上：界面被边框、按钮、卡片和标签页塞满，真正用于长篇阅读的留白与质感反而退居其次。

**留白（Reed）** 想做的是一件更克制的事——**把注意力还给文字本身**（**留白**，是让正文与空间呼吸；**Reed**，既是 *read* 的谐音，也是古代造纸的芦苇）：

- **纸面层次与低干扰排版**：浅色、暖纸护眼、深色、专注四套阅读预设配合字号、行高与版心宽度调节，弱化边框与阴影，让正文字体与留白成为视觉中心，而不是“像后台管理系统一样堆满卡片”。
- **一个 Rust 核心统领解析与安全边界**：将 Markdown 解析、目录抽取、路径沙箱校验、资源额度限制与持久化状态统一收敛到独立 crate [`reader-core`](./crates/reader-core)，前端（Svelte 5）只负责轻量展示与交互。解析出的 HTML 与大纲（TOC）源自同一次 `comrak` AST 遍历，避免“目录跳转与正文锚点对不上”。
- **桌面端极轻体积，向跨平台核心演进**：Windows 桌面壳基于 Tauri 2 + 系统 WebView2，核心编译启用尺寸优化与裁剪（含按需懒加载 KaTeX、Mermaid、`highlight.js`、`pdf.js` 与完整 CJK CMap 字体映射）；NSIS 安装程序约 **5.47 MiB**，绿色版主程序仅约 **10.16 MiB**。同时在 `reader-core` 中为后续的全文检索、批注与 PDF 导出预留了扩展 trait。

---

## 核心特性

### 阅读体验与界面布局
- **Markdown / TXT / EPUB / PDF 多格式与富文档渲染**：支持打开 `.md` / `.markdown` / `.mdown` / `.mkd` / `.txt` / `.epub` / `.pdf` 文件或整个本地文档目录，并支持**窗口拖拽打开与命令行/文件关联双击直达**，内置 `samples/` 示例文档（含 `07-rich-markdown-demo.md`）；Markdown 原生启用 **LaTeX 数学公式**（按需懒加载 KaTeX）、**Mermaid 图表**（懒加载 + 主题联动 + 灯箱放大）、**26+ 语言代码块高亮/复制/横向溢出提示**、**图片点击灯箱缩放**、**外链一键在默认浏览器打开**，以及可选的**安全内嵌 HTML 开关**（经 Rust `ammonia` HTML5 白名单清洗）；TXT 支持 UTF-8 / UTF-16 / GBK / GB18030 自动编码识别与按章分页（上限 `50 MiB`）；EPUB 支持 EPUB 3 (`nav.xhtml`) 与 EPUB 2 (`toc.ncx`) 目录抽取、HTML5 消毒与内嵌插图渲染（上限 `100 MiB`）；PDF 支持基于 HTTP `Range` 分片流的按需渲染（上限 `200 MiB`）、CJK CMap 字体兼容、可复制文本层、缩放/旋转/夜间柔和反色及书签目录联动。
- **双侧栏联动与窄窗自适应**：左侧文件树（含最近阅读列表与格式角标）与右侧大纲目录实时同步阅读章节与页码；窄窗口下自动切换为抽屉模式，不挤压正文阅读宽度。
- **可调排版、专注模式与系统托盘**：支持浅色 / 护眼 / 深色主题切换、专注模式（一键隐去干扰）、字号 / 行距 / 正文宽度调节，自动记忆上次阅读的文档、章节/页码位置、滚动位置与标题锚点；支持单实例运行、右下角系统托盘常驻与可记忆的关闭行为确认。

### 安全性、稳定性与性能约束
- **事务化工作区切换与持久化**：状态文件写入采用 `NamedTempFile::persist` 原子替换策略，配合后端请求序号校验，避免快速切换文档或工作区时旧请求覆盖新状态，也防止启动恢复覆盖用户刚打开的文档。
- **严格沙箱与受限本地资源加载**：默认禁用原始 HTML 渲染（`RawHtmlPolicy::Omit`），开启「安全内嵌 HTML」时亦统一经 `ammonia` HTML5 白名单清洗；EPUB 章节同样经 `ammonia` 清洗，仅通过受限自定义协议加载工作区内授权资源（`mdasset://` 图片、`bookasset://` EPUB 内嵌插图、`pdfdoc://` 带严格范围校验的 PDF `Range` 分片流），不开放全局 `file://` 权限；外链仅允许 `http://` / `https://` / `mailto:` 经用户确认后调用系统浏览器打开；PDF、KaTeX、Mermaid 与高亮引擎均按需懒加载且禁用 `eval`。
- **明确的读取与扫描上限**：针对超大仓库、巨型文档或压缩包提供防卡死、虚拟化分页卸载及防 ZIP 炸弹边界保护，保障界面响应流畅。

---

## 下载与使用

> 当前发布版本为 **v0.7.0（Windows x64）**，需要 Windows 10/11 环境下可用的 Microsoft Edge WebView2 Runtime（现代 Windows 系统通常已内置）。

前往 [GitHub Releases](https://github.com/LORdDuk/reed/releases) 下载对应构建产物：

| 发布包 | 说明 | 适用场景 |
|---|---|---|
| `Reed_0.7.0_x64-setup.exe` | Windows x64 安装程序（NSIS） | 希望直接安装、创建快捷方式使用 |
| `reed-v0.7.0-win-x64-portable.zip` | Windows x64 绿色便携版（解压即用） | 免安装运行，内含主程序、`WebView2Loader.dll` 与 `samples/` |

### 快速上手
1. 启动 **留白 · Reed** 后，可直接点击界面上的 **示例文档** 浏览内置的架构与方言说明。
2. 点击 **打开文件** 或 **打开文件夹** 加载本地 Markdown 文档库；状态与阅读进度保存在系统应用数据目录中。
3. 在阅读单文件时若点击指向同级或其它目录的相对 `.md` 链接，受单文件权限边界保护不会静默越界读取；如需跨文件跳转，请以 **打开文件夹** 方式开启工作区。

---

## Markdown 方言与安全边界

为了确保文档解析可预期、大纲同步一致以及本地阅读安全，当前版本固定采用 [`gfm-commonmark`](./crates/reader-core/src/dialect.rs) 解析配置：

### 1. 支持与保留的语法能力

| 能力项 | 当前状态 | 说明 |
|---|---|---|
| CommonMark 基础语法 | 已启用 | 标题、列表、引用、代码块、链接、图片等 |
| GFM 扩展 | 已启用 | `table`、`tasklist`、`strikethrough`、`autolink`、`footnotes` |
| 源码位置与标题锚点 | 已启用 | 启用 `sourcepos`（`data-sourcepos`）与 `header_id_prefix`，与 TOC 共用一次遍历 |
| LaTeX 数学公式 / Mermaid | **已启用** | `math_dollars` + `math_code` 启用，前端按需懒加载 KaTeX 与主题联动 Mermaid |
| 原始内嵌 HTML | **可选（默认关闭）** | 默认 `omit`；开启「安全渲染」后经 `ammonia` HTML5 白名单清洗（支持 `<details>`、`<kbd>`、`<mark>` 等）并过滤脚本与危险标签 |

### 2. 资源配额与沙箱边界

所有文件读取与资源访问均由 [`workspace.rs`](./crates/reader-core/src/workspace.rs) 统一裁决：

| 保护项 | 默认阈值 / 规则 | 用途 |
|---|---|---|
| 最大目录扫描深度 | `12` 层（`MAX_SCAN_DEPTH`） | 防止深层嵌套或符号链接循环扫描 |
| 最大收录 Markdown 文件数 | `5,000` 篇（`MAX_SCAN_FILES`） | 超过后标记 `truncated` 并向前端提示 |
| 单次扫描遍历条目上限 | `50,000` 条（`MAX_SCAN_ENTRIES`） | 避免含大量非 Markdown 文件的目录拖慢枚举 |
| 单篇 Markdown 大小上限 | `10 MiB`（`MAX_DOCUMENT_BYTES`） | 防止超大文本一次性阻塞解析与 WebView 渲染 |
| 单个 TXT / EPUB / PDF 上限 | `50 MiB` / `100 MiB` / `200 MiB` | TXT 超过 `256 KiB` 自动分页；EPUB 按章解压（单章 `8 MiB`）；PDF 通过 `pdfdoc://` 单次分片上限 `8 MiB` |
| 单个本地/内嵌图片资源上限 | `20 MiB`（`MAX_ASSET_BYTES`） | 通过 `mdasset://` 与 `bookasset://` 协议读取并严格防 ZIP 炸弹，限制在工作区白名单内 |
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
│           ├── plaintext.rs  # TXT 编码探测、章节识别与分页渲染
│           ├── epub.rs       # 纯 Rust ZIP/OPF/NCX/XHTML 解析、ammonia 消毒与内嵌资源校验
│           ├── pdf.rs        # 纯 Rust PDF 魔数校验与 HTTP Range 沙箱分片读取
│           ├── workspace.rs  # 工作区扫描、路径沙箱、配额限制
│           ├── state.rs      # 阅读位置/偏好持久化 (NamedTempFile::persist)
│           ├── extensions.rs # 未来能力 trait 槽位定义
│           └── error.rs      # 统一错误类型
├── src-tauri/                # Tauri 2 桌面宿主层（IPC 命令、单实例、托盘、自定义资源协议）
│   └── src/
│       ├── commands.rs       # 前端调用命令与工作区切换事务
│       ├── protocol.rs       # mdasset://、bookasset:// 与 pdfdoc:// (Range + CORS) 协议处理器
│       ├── state.rs          # 进程内并发与请求序号状态
│       └── tray.rs           # 无底自适应系统托盘与优雅退出协调
├── src/                      # Svelte 5 + Vite + TypeScript 轻量阅读界面
│   ├── App.svelte
│   ├── app.css               # 纸感主题、排版变量与窄窗响应式规则
│   └── lib/components/       # Toolbar, FileTree, MarkdownView, PdfView (懒加载), TocSidebar 等
└── samples/                  # 内置示例文档与架构图资源
```

[`crates/reader-core/src/extensions.rs`](./crates/reader-core/src/extensions.rs) 已预留以下核心扩展接口（当前尚未启用运行时实现）：

- `DocumentHook`：文档渲染前后钩子（用于后续接入 KaTeX 数学公式、Mermaid 图表与代码高亮增强）
- `SearchEngine`：工作区全文检索接口
- `AnnotationStore`：本地划词批注与高亮存储接口
- `FileWatcher`：本地文档变更监听（如接入 `notify`）
- `PdfExporter`：导出带排版与批注的 PDF 文档

---

## 本地开发与打包（Windows）

### 环境要求
- **Node.js**（建议 20 LTS 或以上）与 `npm`
- **Rust 工具链**（`rustc` / `cargo`，需搭配可用的 Windows 链接器；开发调试与当前 CI/打包配置同样兼容 MinGW GNU 工具链，见 [`src-tauri/Cargo.toml`](./src-tauri/Cargo.toml) 中桌面端 `rlib` 配置说明）
- **Microsoft Edge WebView2 Runtime**（Windows 10/11 通常已预装）

### 常用命令

```powershell
# 1. 安装前端依赖
npm install

# 2. 启动桌面开发窗口（热重载）
npm run tauri dev

# 3. 类型检查、前端构建与 Rust 核心+宿主单元测试（88 项测试）
npm run check
npm run build
cargo test --workspace --locked

# 4. 打包 Windows 安装程序与独立可执行文件
npx tauri build --bundles nsis -- --locked
```

打包产物位于 `target/release/reed.exe` 与 `target/release/bundle/nsis/Reed_0.7.0_x64-setup.exe`。

> 开发者在未配置 `TAURI_SIGNING_PRIVATE_KEY` 环境变量的本地环境打包时，可附加 `--config '{"bundle":{"createUpdaterArtifacts":false}}'` 跳过更新器签名产物生成（不影响 `npm run tauri dev` 与 `cargo test`）。

---

## 演进路线

- [x] **v0.1.0**：Rust 单核解析与 TOC 同步、纸感多主题与排版调节、窄屏自适应、安全路径沙箱与 `mdasset://` 图片协议、阅读进度持久化、Windows x64 安装包与绿色版发布
- [x] **v0.2.0**：无边框融合标题栏与嵌入式圆角阅读画布、全新几何书脊 R 品牌标识（C1）与无底深浅自适应托盘图标（N1）、单实例保护、系统托盘与关闭确认弹窗（含不再提醒及设置重设）、历史路径规范化去重
- [x] **v0.3.0**：核心多格式文档抽象 `DocumentFormat`，支持 TXT 阅读（UTF-8 / UTF-16 / GBK / GB18030 自动编码识别、中英文章节 TOC 提取、>256 KiB 长文本按章分页与跨节跳转/进度恢复）
- [x] **v0.4.0**：接入 EPUB 电子书阅读（纯 Rust ZIP/OPF/nav.xhtml/toc.ncx 目录抽取、ammonia HTML5 消毒、`bookasset://` 内嵌插图安全协议与跨章节引用跳转）
- [x] **v0.5.0 – v0.5.3**：接入 PDF 固定版式阅读（Rust `pdfdoc://` Range 分片流协议、CORS/CSP 防护、懒加载 `pdf.js` 虚拟化高 DPI 渲染与书签大纲联动），并完成 TXT/EPUB/PDF 稳定性、混合页面尺寸坐标对齐及托盘/关闭进度保护打磨
- [x] **v0.6.0 – v0.6.2**：接入 LaTeX 数学公式（KaTeX 懒加载）、Mermaid 图表（主题联动与灯箱缩放）、代码块语法高亮/复制/横向滚动提示、图片与图表灯箱预览、外链在默认浏览器打开、受控安全内嵌 HTML 开关（`ammonia` 白名单）、窗口拖拽及 CLI/单实例直接打开文档，并完成主题重绘、Mermaid SVG ID 隔离、灯箱缩放滚动与热启动状态清理打磨，并完成全面安全、并发与前端渲染审计加固
- [x] **v0.7.0**：接入 Tauri 官方签名应用内自动更新（Ed25519 验签、NSIS 安装版一键下载安装重启、便携版降级引导、启动延迟静默检查开关）与 GitHub Actions 签名发版流水线（自动生成 `latest.json` 与 `.sig`）
- [ ] **检索、批注与跨平台**：`Ctrl+F` 文内查找、工作区全文检索、文件变更监听（`notify`）、非侵入式划词批注、原生导出 PDF 与 Android 适配

---

## 开源协议

本项目基于 [MIT License](./LICENSE) 开源。欢迎通过 Issue 反馈问题、提出排版与功能建议，或参与后续模块共建。
