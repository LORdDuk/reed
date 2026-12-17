# 欢迎使用 MD Reader

MD Reader 是一个面向开源与自用场景的轻量级 Markdown 阅读器骨架，基于 **Tauri 2 + Rust Core + Svelte 5** 构建。

> **架构核心原则**：文档解析严格保留**唯一解析来源**——所有 Markdown 均由 Rust 侧 `reader-core`（基于 `comrak`）在单次 AST 解析中生成 HTML、标题锚点与目录树（TOC），前端零 Markdown 解析依赖。

![MD Reader 单一解析与受限资源加载架构](./assets/architecture-flow.svg)

## 快速上手

你可以在顶部工具栏完成以下基础阅读操作：

1. 点击 **打开文件** 或 **打开文件夹**，浏览本地 Markdown 文档或目录树。
2. 在左侧边栏切换文件夹中的不同文档，或从 **最近阅读** 快速回跳。
3. 在右侧 **目录（TOC）** 点击任意标题，正文会平滑滚动到对应段落并同步当前章节高亮。
4. 在右上角切换 **跟随系统 / 浅色 / 护眼 / 深色** 四种阅读主题。
5. 滚动阅读后切换文件或重启应用，系统会自动恢复每篇文档的最近阅读位置。

## 支持的 Markdown 方言能力

v0.1 明确采用 **CommonMark + GFM（GitHub Flavored Markdown）**，以下是常用语法示例。

### 表格与排版格式

支持**粗体**、*斜体*、~~删除线~~、`行内代码` 以及自动链接 https://commonmark.org 。

| 模块 | 职责 | 所在位置 | v0.1 状态 |
| :--- | :--- | :--- | :--- |
| `reader-core` | 方言定义、AST 解析、目录提取、状态持久化 | `crates/reader-core` | 已实现 |
| `src-tauri` | Tauri 2 桌面宿主、文件对话与状态命令 | `src-tauri` | 已实现 |
| `ui` | Svelte 5 阅读视图、主题切换与滚动同步 | `src` | 已实现 |

### 任务列表

- [x] 打开单个 Markdown 文件或递归扫描文件夹
- [x] 唯一 Rust 解析来源（`comrak` 单次 AST + `data-sourcepos`）
- [x] 标题大纲提取与目录双向联动跳转
- [x] 浅色 / 护眼 / 深色 / 跟随系统主题持久化
- [x] 分文档保存与恢复最近阅读滚动位置
- [ ] KaTeX 数学公式渲染（已预留扩展插槽）
- [ ] Mermaid 图表渲染（已预留扩展插槽）
- [ ] 目录全文检索与本地批注（已预留 Trait 接口）

### 代码块

```rust
use reader_core::{parse_markdown, MarkdownDialect};

fn preview(source: &str) {
    let doc = parse_markdown(source, None, &MarkdownDialect::default())
        .expect("valid markdown");
    println!("title={}, headings={}", doc.title, doc.toc.len());
}
```

### 脚注示例

Markdown 中的脚注会在文末自动生成双向跳转引用[^1]。同时，为保证本地文档阅读安全，默认策略会过滤原始 HTML 脚本[^2]。

## 重复标题与锚点测试

本节用于演示与验证 Rust 侧 `Anchorizer` 与 TOC 提取的完全一致性，同时也提供足够的正文长度以便测试滚动位置记忆。

### 常见阅读场景

长文档阅读时，通常需要在不同章节之间来回跳转，或者中途切去参考另一份文档再切回来。MD Reader 会按文档路径分别保存 `scrollTop`、`scrollRatio` 以及当前活跃标题 ID。

### 常见阅读场景

即使文档里出现完全同名的子标题（例如两个“常见阅读场景”），`comrak::Anchorizer` 也会为它们生成确定性的唯一锚点 ID（如 `#常见阅读场景-1`），目录点击不会跳错位置。

### 常见阅读场景

你可以尝试滚动到这一段后：

- 切换到左侧目录中的 [02-architecture.md](02-architecture.md)（或直接点击左侧文件树中的其他文件）
- 再切换回本文件
- 观察页面是否准确恢复到你刚才停留的位置与百分比进度

## 长文档滚动测试段

下面保留几段用于测试桌面端滚动条、阅读百分比指示与右侧 TOC 高亮跟随的示例说明。

### 第一节：为什么先做阅读闭环

在规划复杂功能（公式、图表、全文索引、批注、PDF 导出）之前，先确保文件树、目录树、解析方言与阅读状态保存稳定可靠，可以避免后续扩展时出现多套解析器状态撕裂的问题。

### 第二节：关于目录树扫描规则

打开文件夹时，`reader-core` 会自动忽略 `.git`、`.` 开头的隐藏目录以及 `node_modules`、`target`、`dist` 等构建产物目录，只保留包含 `.md` / `.markdown` / `.mdown` / `.mkd` 文件的目录分支。

### 第三节：关于本地安全策略

在 v0.1 中，原始 HTML 默认采用 `RawHtmlPolicy::Omit` 策略：任何内嵌 `<script>` 或未受信任的裸 HTML 会被安全忽略，而不会在 WebView 中执行。后续可在信任工作区模式下结合前端消毒管线按需开启。

---

[^1]: 脚注内容由 `comrak` 的 `extension.footnotes` 原生解析并在文末渲染。
[^2]: 详见 `samples/guides/03-markdown-dialect.md` 中的方言与安全说明。
