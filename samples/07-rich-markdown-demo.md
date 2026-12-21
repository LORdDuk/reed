---
title: 富文档渲染演示（v0.11.0）
author: Reed 留白
date: 2026-12-21
description: 集中展示 YAML Frontmatter、GitHub Alerts 提示块、LaTeX 公式、Mermaid 图表（支持 SVG/PNG 导出）、代码高亮与安全内嵌 HTML。
tags: [Markdown, LaTeX, Mermaid, 留白]
version: 0.11.0
---

# 富文档渲染演示（v0.11.0）

本示例集中展示 **留白 · Reed v0.11.0** 的渲染与交互能力，按需加载且保持轻量安静。

> [!NOTE]
> 文档顶部现在支持 **YAML Frontmatter** 元信息卡片：自动提取作者、日期、描述与标签，其余字段可点击「更多信息」展开查看，且不计入正文字数统计。

> [!TIP]
> 点击右上角星标或按 `Ctrl+D` 可将常用文档收藏到侧栏；按 `Ctrl+E` 可在外部编辑器中打开当前文档，保存后会自动热重载。

> [!WARNING]
> 开启「安全内嵌 HTML」时，`<script>`、`<iframe>` 等危险标签仍会被 Rust 端 `ammonia` 白名单严格清除。

---

## 1. LaTeX 数学公式（KaTeX）

行内公式支持美元符号语法 $E = mc^2$ 与代码行内语法 $`a^2 + b^2 = c^2`$，同时保留精准的源码位置映射。

块级公式支持双美元符号：

$$
\int_{0}^{1} x^n \, dx = \frac{1}{n + 1}, \qquad \nabla \cdot \mathbf{E} = \frac{\rho}{\varepsilon_0}
$$

以及独立 `math` 代码块：

```math
\sum_{k=1}^{\infty} \frac{1}{k^2} = \frac{\pi^2}{6}
```

---

## 2. Mermaid 图表（主题联动 + 点击放大）

切换浅色 / 护眼 / 深色主题时，以下图表会自动同步配色；点击图表或右上角 **放大查看** 可在灯箱中缩放检视：

```mermaid
flowchart LR
    A[本地 Markdown] --> B[reader-core · comrak AST]
    B -->|默认 Omit / 可选 Sanitized| C[受限 HTML + data-sourcepos]
    C --> D{按需增强管线}
    D -->|含公式| E[KaTeX]
    D -->|含图表| F[Mermaid]
    D -->|代码块| G[Highlight.js + 复制]
```

时序图示例：

```mermaid
sequenceDiagram
    participant U as 阅读者
    participant R as 留白 WebView
    participant K as Rust Core (ammonia)
    U->>R: 开启「内嵌 HTML：安全渲染」
    R->>K: set_raw_html_policy(Sanitized)
    K-->>R: 保留 details/kbd/mark，清洗 script/iframe
    U->>R: 点击图片或外部链接
    R-->>U: 弹出灯箱预览 / 确认在浏览器打开
```

---

## 3. 代码块高亮、复制与横向滚动提示

```rust
pub fn render_safe_markdown(source: &str, sanitized_html: bool) -> Result<String, &'static str> {
    let long_comment_for_horizontal_scroll_detection = "当单行代码超过当前正文宽度时，代码块右侧会出现淡出提示并允许横向滚动查看完整签名。";
    if source.trim().is_empty() || long_comment_for_horizontal_scroll_detection.is_empty() {
        return Err("empty");
    }
    Ok(format!("sanitized={sanitized_html}, len={}", source.len()))
}
```

```typescript
export async function openInSystemBrowser(url: string): Promise<void> {
  if (!/^https?:/i.test(url)) throw new Error('仅支持 http/https 外链');
  console.log('Opening', url);
}
```

---

## 4. 受控安全内嵌 HTML（可在「外观与设置」切换）

在默认「关闭」状态下，下方的 `<details>`、`<kbd>`、`<mark>` 标签会被省略；切换 **外观与设置 → 内嵌 HTML：安全渲染** 后，安全标签会即时呈现（`<script>` 等仍会被彻底移除）：

<details open>
<summary>展开查看：常用阅读快捷键与说明</summary>

- 使用 <kbd>Ctrl</kbd> + <kbd>O</kbd> 打开文档，<kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>O</kbd> 打开文件夹。
- 使用 <kbd>Ctrl</kbd> + <kbd>B</kbd> 收起或展开左侧文件栏，<kbd>Esc</kbd> 退出专注模式或关闭灯箱。
- 此段包含 <mark>高亮文本</mark>、化学式 H<sub>2</sub>O 与上标 2<sup>10</sup>。<script>alert('blocked')</script>

</details>

---

## 5. 图片灯箱与外链浏览器打开

点击下方架构图进入灯箱缩放预览（支持 `Esc` 关闭）：

![留白架构示意图](./assets/architecture-flow.svg)

点击外链将提示并支持在系统默认浏览器打开：[留白 GitHub 仓库](https://github.com/LORdDuk/reed)
