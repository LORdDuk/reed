<div align="center">

<img src="./assets/logo.svg" width="72" alt="留白 · Reed" />

# 留白 · Reed

**安静、纸感、隐私优先的本地多格式阅读器，基于 Rust + Tauri 2 + Svelte 5。**

*A quiet, paper-like offline reader for Markdown, Office documents, ebooks, and PDFs.*

[![Version](https://img.shields.io/badge/version-v1.5.3-4a6b5d?style=flat-square)](https://github.com/LORdDuk/reed/releases)
[![License](https://img.shields.io/badge/license-MIT-6c757d?style=flat-square)](./LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows%20x64%20%7C%20Android-0078d4?style=flat-square)](#下载与使用)
[![Stack](https://img.shields.io/badge/stack-Rust%20%2B%20Tauri%202%20%2B%20Svelte%205-b7410e?style=flat-square)](#本地开发)

[简介](#简介) · [支持格式](#支持格式) · [核心特性](#核心特性) · [下载与使用](#下载与使用) · [常用快捷键](#常用快捷键) · [本地开发](#本地开发) · [未来规划](#未来规划)

</div>

---

## 简介

**留白（Reed）** 是一款专注长文阅读的本地离线阅读器。**留白**是让文字与空间呼吸，**Reed** 既是 *read* 的谐音，也是古代造纸的芦苇。没有账号、没有云端依赖，也不堆砌编辑工具栏，把注意力还给正文与纸感排版。

## 支持格式

覆盖 **10 大格式 / 18 种扩展名**，打开文件、文件夹或直接拖入窗口即可阅读：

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

## 核心特性

- **纸感排版与阅读模式**：浅色 / 暖纸 / 深色 / 系统自适应与专注模式；支持字号、行距、段距、版心、本机字体、首行缩进、盘古间距与离线繁简转换；提供滚动 / 翻页 / 双栏、双文档分屏对照、自动滚屏与离线听书。
- **书架管理与知识联动**：多根目录书架、收藏 / 标签 / 阅读状态筛选与本地阅读统计；支持文内查找、跨工作区全文检索、`[[双链]]`与反链，以及离线查词（StarDict / TSV / JSON 本地词库）。
- **非侵入式批注与书签**：四色划词高亮、PDF 文本层摘录与位置书签，支持应用数据目录或工作区 `.reed/` 便携同步，并可导出为 Markdown 笔记。
- **桌面沉浸与原生导出**：无边框沉浸（`Alt+B`）、背景 / 全部透明、窗口置顶（`Alt+T`）与鼠标穿透锁定（`Ctrl+Alt+L`）；内置原生 PDF 导出 / 打印、PDF 页面提取及 Ed25519 签名自动更新。
- **本地隐私与安全边界**：纯 Rust 核心 `reader-core` 统一解析、检索与资源配额限制，HTML 经白名单净化，本地资源仅通过受限自定义协议加载。

## 下载与使用

前往 [GitHub Releases](https://github.com/LORdDuk/reed/releases) 下载最新版本（当前为 **v1.5.3**）：

| 发布包 | 说明 |
| :--- | :--- |
| `Reed_1.5.3_x64-setup.exe` | Windows x64 安装包（NSIS，支持应用内自动更新） |
| `reed-v1.5.3-win-x64-portable.zip` | Windows x64 绿色便携版（解压即用） |
| `reed-android-aarch64-apk` | Android `arm64-v8a` APK（随大版本或手动触发 Actions 构建） |

> Windows 端需要 Microsoft Edge WebView2 Runtime（Windows 10/11 通常已预装）。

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

## 本地开发

环境要求：Node.js 22+、Rust 工具链（Windows 需可用链接器与 WebView2 Runtime）。

```powershell
npm ci                                   # 安装前端依赖
npm run tauri dev                        # 启动桌面开发窗口
npm run verify                           # 完整门禁（类型、测试、构建、fmt、clippy、cargo test）
npx tauri build --bundles nsis -- --locked  # 打包 Windows NSIS 安装包
```

<details>
<summary>更多构建说明（Android / 无签名本地打包）</summary>

本地未配置 `TAURI_SIGNING_PRIVATE_KEY` 打包时，可附加 `--config '{"bundle":{"createUpdaterArtifacts":false}}'` 跳过更新器签名产物生成。

Android 目标交叉检查与 APK 构建（需 JDK 17 + Android SDK/NDK）：

```powershell
node scripts/run-cargo.mjs check -p reader-core --target aarch64-linux-android
try {
  node scripts/prepare-android-cargo.mjs
  npx tauri android init --ci
  npx tauri android build --apk --target aarch64
} finally {
  node scripts/prepare-android-cargo.mjs --restore
}
```

> `scripts/prepare-android-cargo.mjs` 会临时修改 `src-tauri/Cargo.toml`，构建结束后务必执行 `--restore` 还原。

</details>

## 未来规划

- **近期 `v1.6.x`（体验打磨与知识联动增强）**：延续开始界面重构（续读进度条与拖拽引导优化）；书架增加格式与目录快捷筛选、批量标签与自定义元信息；增强全文检索上下文与 PDF 跨文档搜索；完善双链别名 / 块引用与全局批注聚合浏览导出。
- **中期 `v1.7.x`（架构减负、格式深修与 Android 对齐）**：按领域模块化拆分 `App.svelte` 与 `commands.rs` 以降低回归风险；优化 EPUB / PDF 搜索定位与长文档虚拟化、XLSX 多表与公式展示，探索可选 Markdown 轻校对与批注回写；Android 端补齐书架首页、批注、书签与双链能力。
- **长期 `v2.0`（跨桌面平台、轻量扩展与本地优先同步）**：适配 macOS 与 Linux 桌面打包（`.dmg` / `AppImage` / `.deb`）；基于 `reader-core` 扩展槽开放主题包、排版预设、词典与解析器扩展；探索零账号、本地优先的 WebDAV / 同步目录（iCloud / OneDrive / Syncthing / Git）进度与批注无冲突合并同步。

<details>
<summary>历史版本记录（v0.1.0 – v1.5.3）</summary>

完整变更记录与安装包请查看 [GitHub Releases](https://github.com/LORdDuk/reed/releases)。

- **v1.5.3**：精简 GitHub `README` 与简介，将自带示例收敛为单份《留白 · Reed 使用指南》；重构空状态/初装欢迎开始界面；补全书架卡片/文件夹/空白处右键菜单与「清空最近阅读记录 / 清空书架 / 重置阅读进度」，修复独立打开书籍移出书架不生效的问题。
- **v1.5.0 – v1.5.2**：双链/反链、LOG 着色与 Tail 跟踪、CSV/TSV 排序筛选、PDF 缩略图与页面提取、离线查词，以及全栈安全加固与竞态修复。
- **v1.4.0 – v1.4.1**：书签、书架标签与状态筛选、阅读统计、系统字体枚举、自动滚屏、离线听书、界面字体缩放与窗口几何记忆。
- **v1.2.0 – v1.3.1**：扩展至 10 大格式 / 18 种扩展名，重构为二阶书架首页 + 专注阅读页，支持真实封面提取与持久化排序。
- **v1.0.0 – v1.1.0**：正式发布 v1.0.0，新增桌面端无边框沉浸、透明护字、窗口置顶与鼠标穿透锁定。
- **v0.1.0 – v0.13.0**：从纯 Rust Markdown 核心起步，陆续落地 TXT / EPUB / PDF、KaTeX / Mermaid、自动更新、多根目录书架、全文检索、批注高亮、PDF 导出、双文档分屏与 Android 端适配。

</details>

## 开源协议

本项目基于 [MIT License](./LICENSE) 开源。
