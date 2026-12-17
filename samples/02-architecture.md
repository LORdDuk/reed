# 架构设计与扩展预留

本文档介绍 `md-reader` 的分层结构，以及为后续版本预留的扩展位置。

## 1. 整体分层

项目分为三层，职责边界清晰：

1. **`crates/reader-core`（纯 Rust 核心库）**
   - 不依赖 Tauri，也不依赖特定 GUI 框架。
   - 负责 Markdown 方言配置、`comrak` 解析、工作区目录扫描、主题与阅读位置持久化。
   - 可直接运行 `cargo test --workspace` 做单元测试，未来也可直接复用到移动端或 CLI 工具。
2. **`src-tauri`（Tauri 2 桌面宿主）**
   - 仅作为薄桥接层，暴露 `bootstrap_session`、`open_workspace_target`、`read_markdown_file`、`save_reading_position`、`set_theme` 等命令。
   - 使用 `tauri-plugin-dialog` 提供原生文件与目录选择器。
3. **`src/`（Svelte 5 + Vite + TypeScript 前端）**
   - 只负责渲染 Rust 返回的 HTML、展示文件树与 TOC、管理主题变量并上报滚动位置。
   - **不引入任何前端 Markdown 解析器**。

## 2. 已预留的扩展插槽

虽然 v0.1 刻意不实现重型功能，但已经在核心与前端留好了清晰接缝：

### Rust 侧扩展接口（`crates/reader-core/src/extensions.rs`）

- `DocumentHook`：解析后文档增强钩子（用于扩展元信息或后处理）。
- `SearchEngine`：工作区全文检索接口（未来可接入 `SQLite FTS5` 或 `tantivy`）。
- `AnnotationStore`：文档批注存储接口（`comrak` 已输出 `data-sourcepos`，可直接配合 text-quote 锚定）。
- `FileWatcher`：文件变更监听接口（未来可接入 `notify` 实现实时刷新）。
- `PdfExporter`：导出 PDF 接口（未来在 Windows 调用 WebView2 `PrintToPdf`，在 Android 调用 `PrintDocumentAdapter`）。

### 前端侧扩展管线（`src/lib/renderPipeline.ts`）

`MarkdownView.svelte` 在把 HTML 挂载到 DOM 后，会立即调用 `runRenderPipeline(articleEl, doc)`：

- 未来 **KaTeX** 可作为后处理 enhancer 挂载，扫描数学公式节点渲染。
- 未来 **Mermaid** 可作为懒加载 enhancer 挂载，结合 `IntersectionObserver` 渲染 `language-mermaid` 代码块。
- 未来 **批注高亮** 也可在同一个管线阶段把 `.mdreader/` 中的批注重新锚定到正文 DOM。
