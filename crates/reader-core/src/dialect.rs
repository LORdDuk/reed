use comrak::Options;
use serde::{Deserialize, Serialize};

/// Canonical identifier for the v0.1 Markdown dialect.
pub const DIALECT_ID: &str = "gfm-commonmark";

/// Human-readable name for the v0.1 Markdown dialect.
pub const DIALECT_NAME: &str = "CommonMark + GFM";

/// Policy governing raw HTML blocks and inline HTML inside Markdown documents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum RawHtmlPolicy {
    /// Safe-by-default: raw HTML and unsafe URLs are omitted (`<!-- raw HTML omitted -->`).
    #[default]
    Omit,
    /// Render embedded HTML after strict `ammonia` HTML5 whitelist sanitization.
    #[serde(alias = "allow-raw")]
    Sanitized,
}

/// Single authoritative Markdown dialect configuration used by Rust parsing and UI metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkdownDialect {
    pub raw_html: RawHtmlPolicy,
    pub math: bool,
    pub sourcepos: bool,
    pub header_id_prefix: String,
}

impl Default for MarkdownDialect {
    fn default() -> Self {
        Self {
            raw_html: RawHtmlPolicy::Omit,
            math: true,
            sourcepos: true,
            header_id_prefix: String::new(),
        }
    }
}

/// Serializable dialect summary exposed to the frontend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DialectInfo {
    pub id: String,
    pub name: String,
    pub raw_html_policy: RawHtmlPolicy,
    pub extensions: Vec<String>,
}

impl MarkdownDialect {
    /// Build `comrak::Options` for the configured dialect.
    pub fn to_comrak_options(&self) -> Options<'static> {
        let mut options = Options::default();

        // CommonMark + GFM extensions enabled in v0.1
        options.extension.strikethrough = true;
        options.extension.table = true;
        options.extension.autolink = true;
        options.extension.tasklist = true;
        options.extension.footnotes = true;
        options.extension.header_id_prefix = Some(self.header_id_prefix.clone());

        // Enable frontmatter metadata extraction and GitHub-style alerts (`> [!NOTE]`, etc.).
        options.extension.front_matter_delimiter = Some("---".to_owned());
        options.extension.alerts = true;
        options.extension.wikilinks_title_after_pipe = true;

        // Enable LaTeX `$...$` / `$$...$$` / ``$`...`$`` / ```` ```math ```` when `math` is active.
        options.extension.math_dollars = self.math;
        options.extension.math_code = self.math;

        // Emit `data-sourcepos` for future annotation anchoring and line mapping.
        options.render.sourcepos = self.sourcepos;
        options.render.r#unsafe = matches!(self.raw_html, RawHtmlPolicy::Sanitized);

        options
    }

    /// Return serializable dialect metadata for display in the reader UI.
    pub fn info(&self) -> DialectInfo {
        let mut extensions = vec![
            "tables".to_string(),
            "tasklist".to_string(),
            "strikethrough".to_string(),
            "autolink".to_string(),
            "footnotes".to_string(),
            "header-ids".to_string(),
            "sourcepos".to_string(),
            "front-matter".to_string(),
            "alerts".to_string(),
            "wikilinks".to_string(),
        ];
        if self.math {
            extensions.push("math".to_string());
        }
        DialectInfo {
            id: DIALECT_ID.to_string(),
            name: DIALECT_NAME.to_string(),
            raw_html_policy: self.raw_html,
            extensions,
        }
    }
}
