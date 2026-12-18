# Markdown 方言规范（v0.6）

为避免“同一份 Markdown 在 Rust 目录提取和前端正文渲染里理解不一致”，**留白（Reed）** 明确采用 **单一解析来源 + 明确方言定义**。

## 方言标识

- **方言 ID**：`gfm-commonmark`
- **方言名称**：`CommonMark + GFM`
- **解析引擎**：`comrak`（Rust）

## 默认启用的语法扩展

| 扩展项 | 状态 | 说明 |
| :--- | :--- | :--- |
| CommonMark 基础语法 | 启用 | 标题、段落、列表、引用、代码块、链接、图片 |
| GFM 表格（`table`） | 启用 | 支持列对齐与标准管道表格 |
| 任务列表（`tasklist`） | 启用 | 支持 `- [ ]` 与 `- [x]` |
| 删除线（`strikethrough`） | 启用 | 支持 `~~text~~` |
| 自动链接（`autolink`） | 启用 | 自动识别裸露 URL |
| 脚注（`footnotes`） | 启用 | 支持 `[^id]` 定义与文末汇总 |
| 标题锚点（`header_ids`） | 启用 | 通过 `comrak::Anchorizer` 生成确定性 ID |
| 源码行号映射（`sourcepos`） | 启用 | 为块级节点注入 `data-sourcepos` 属性 |
| 数学公式（`math_dollars` / `math_code`） | 启用 | 解析 `$...$`、`$$...$$`、``$`...`$`` 与 ```` ```math ````，前端按需懒加载 KaTeX 渲染 |
| 内嵌 HTML（`raw_html_policy`） | 可选（默认关闭） | 默认 `omit`；开启「安全渲染」后经 Rust `ammonia` HTML5 白名单清洗，禁用脚本与危险事件 |

## 单一解析来源的保障方式

1. 目录提取（`TocItem`）与 HTML 输出（`format_html`）共用**同一轮 `comrak::parse_document` 产出的 AST**。
2. `TocItem.id` 与 HTML 中生成的标题锚点均由 `comrak::Anchorizer` 以相同输入文本和相同遍历顺序生成，因此中文标题、行内代码标题以及重复标题都能精确对应。
3. 单元测试会在每次 `cargo test --workspace` 时校验：**所有 TOC 条目的 `id` 必须真实存在于同一轮生成的 HTML 中**。
