//! Extension points for Reed (留白).
//!
//! `SearchEngine`, `AnnotationStore`, `DocumentHook`, and `PdfExporter` are implemented by
//! `crate::search::WorkspaceSearchEngine`, `crate::annotations::FileAnnotationStore`,
//! `DocumentHookPipeline`, and the Tauri desktop shell respectively.
//! The remaining trait (`FileWatcher`) is reserved for future milestones.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::format::DocumentFormat;
use crate::markdown::{compute_reading_minutes, RenderedDocument};

/// Post-parse hook for AST/HTML transforms, title resolution, or metadata enrichment.
pub trait DocumentHook: Send + Sync {
    fn name(&self) -> &'static str;
    fn on_rendered(&self, _doc: &mut RenderedDocument) -> Result<(), CoreError> {
        Ok(())
    }
}

/// Built-in hook that promotes YAML frontmatter `title` when a Markdown document has no H1 heading.
#[derive(Debug, Default)]
pub struct FrontMatterTitleHook;

impl DocumentHook for FrontMatterTitleHook {
    fn name(&self) -> &'static str {
        "front-matter-title"
    }

    fn on_rendered(&self, doc: &mut RenderedDocument) -> Result<(), CoreError> {
        if doc.format != DocumentFormat::Markdown {
            return Ok(());
        }
        let has_h1 = doc
            .toc
            .iter()
            .any(|item| item.level == 1 && !item.title.trim().is_empty());
        if has_h1 {
            return Ok(());
        }
        if let Some(fm_title) = doc
            .front_matter
            .as_ref()
            .and_then(|fm| fm.title.as_deref())
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            doc.title = fm_title.to_string();
        }
        Ok(())
    }
}

/// Built-in hook that ensures `stats.reading_minutes` is populated when word counts are present.
#[derive(Debug, Default)]
pub struct ReadingTimeHook;

impl DocumentHook for ReadingTimeHook {
    fn name(&self) -> &'static str {
        "reading-time"
    }

    fn on_rendered(&self, doc: &mut RenderedDocument) -> Result<(), CoreError> {
        if doc.stats.words > 0 && doc.stats.reading_minutes == 0 {
            if doc.stats.cjk_chars == 0 && doc.stats.latin_words == 0 {
                doc.stats.reading_minutes = compute_reading_minutes(0, doc.stats.words);
            } else {
                doc.stats.reading_minutes =
                    compute_reading_minutes(doc.stats.cjk_chars, doc.stats.latin_words);
            }
        }
        Ok(())
    }
}

/// Ordered pipeline of post-parse `DocumentHook` implementations.
#[derive(Default)]
pub struct DocumentHookPipeline {
    hooks: Vec<Box<dyn DocumentHook>>,
}

impl DocumentHookPipeline {
    pub fn new() -> Self {
        Self { hooks: Vec::new() }
    }

    pub fn with_default_hooks() -> Self {
        let mut pipeline = Self::new();
        pipeline.register(Box::new(FrontMatterTitleHook));
        pipeline.register(Box::new(ReadingTimeHook));
        pipeline
    }

    pub fn register(&mut self, hook: Box<dyn DocumentHook>) {
        self.hooks.push(hook);
    }

    pub fn len(&self) -> usize {
        self.hooks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.hooks.is_empty()
    }

    pub fn run(&self, doc: &mut RenderedDocument) -> Result<(), CoreError> {
        for hook in &self.hooks {
            hook.on_rendered(doc)?;
        }
        Ok(())
    }
}

/// Full-text search hit returned by `SearchEngine`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub path: String,
    pub file_name: String,
    pub title: String,
    pub format: DocumentFormat,
    pub line: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section_index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub context_before: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub context_after: Vec<String>,
    pub snippet: String,
    pub snippet_before: String,
    pub snippet_match: String,
    pub snippet_after: String,
}

/// Interface for workspace full-text indexing and search.
pub trait SearchEngine: Send + Sync {
    fn index_workspace(&self, root: &Path) -> Result<(), CoreError>;
    fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>, CoreError>;
}

/// Anchor payload for sidecar JSON annotations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationAnchor {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section_id: Option<String>,
    pub exact: String,
    pub prefix: String,
    pub suffix: String,
    pub source_line: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section_index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading_title: Option<String>,
}

/// Storage interface for document highlights and margin notes.
pub trait AnnotationStore: Send + Sync {
    fn list_for_file(&self, path: &Path) -> Result<Vec<AnnotationAnchor>, CoreError>;
}

/// Reserved interface for live filesystem change watching (`notify`).
#[allow(dead_code)]
pub trait FileWatcher: Send + Sync {
    fn watch_workspace(&self, root: &Path) -> Result<(), CoreError>;
    fn unwatch_all(&self) -> Result<(), CoreError>;
}

/// Target paper size for native WebView PDF export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum PaperSize {
    #[default]
    A4,
    Letter,
}

impl PaperSize {
    /// Returns `(width_inches, height_inches)` in portrait orientation.
    pub fn dimensions_inches(self) -> (f64, f64) {
        match self {
            Self::A4 => (8.27, 11.69),
            Self::Letter => (8.5, 11.0),
        }
    }
}

/// Page orientation for native WebView PDF export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum PageOrientation {
    #[default]
    Portrait,
    Landscape,
}

fn default_include_backgrounds() -> bool {
    true
}

fn default_pdf_margin_in() -> f64 {
    0.55
}

fn sanitize_pdf_margin(val: f64) -> f64 {
    if !val.is_finite() {
        default_pdf_margin_in()
    } else if val == 0.0 {
        0.0
    } else {
        val.clamp(0.0, 2.0)
    }
}

/// PDF export settings for native WebView print/PDF adapters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfExportOptions {
    pub output_path: String,
    #[serde(default)]
    pub paper_size: PaperSize,
    #[serde(default)]
    pub orientation: PageOrientation,
    #[serde(default = "default_include_backgrounds")]
    pub include_backgrounds: bool,
    #[serde(default = "default_pdf_margin_in")]
    pub margin_top_in: f64,
    #[serde(default = "default_pdf_margin_in")]
    pub margin_bottom_in: f64,
    #[serde(default = "default_pdf_margin_in")]
    pub margin_left_in: f64,
    #[serde(default = "default_pdf_margin_in")]
    pub margin_right_in: f64,
}

impl PdfExportOptions {
    pub fn sanitized(&self) -> Self {
        Self {
            output_path: self.output_path.clone(),
            paper_size: self.paper_size,
            orientation: self.orientation,
            include_backgrounds: self.include_backgrounds,
            margin_top_in: sanitize_pdf_margin(self.margin_top_in),
            margin_bottom_in: sanitize_pdf_margin(self.margin_bottom_in),
            margin_left_in: sanitize_pdf_margin(self.margin_left_in),
            margin_right_in: sanitize_pdf_margin(self.margin_right_in),
        }
    }
}

/// Interface for Windows WebView2 / Android PDF export bridges.
pub trait PdfExporter: Send + Sync {
    fn export_pdf(&self, options: &PdfExportOptions) -> Result<(), CoreError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paper_size_and_pdf_export_options_sanitize_and_round_trip() {
        assert_eq!(PaperSize::A4.dimensions_inches(), (8.27, 11.69));
        assert_eq!(PaperSize::Letter.dimensions_inches(), (8.5, 11.0));

        let opts: PdfExportOptions =
            serde_json::from_str(r#"{"outputPath":"C:/tmp/a.pdf"}"#).expect("defaults");
        assert_eq!(opts.paper_size, PaperSize::A4);
        assert_eq!(opts.orientation, PageOrientation::Portrait);
        assert!(opts.include_backgrounds);
        assert!((opts.margin_top_in - 0.55).abs() < f64::EPSILON);

        let dirty = PdfExportOptions {
            output_path: "C:/tmp/a.pdf".to_string(),
            paper_size: PaperSize::Letter,
            orientation: PageOrientation::Landscape,
            include_backgrounds: false,
            margin_top_in: -0.0,
            margin_bottom_in: 5.0,
            margin_left_in: f64::NAN,
            margin_right_in: -1.0,
        };
        let clean = dirty.sanitized();
        assert!(clean.margin_top_in.is_sign_positive());
        assert_eq!(clean.margin_top_in, 0.0);
        assert_eq!(clean.margin_bottom_in, 2.0);
        assert!((clean.margin_left_in - 0.55).abs() < f64::EPSILON);
        assert_eq!(clean.margin_right_in, 0.0);

        let json = serde_json::to_string(&clean).unwrap();
        assert!(json.contains("\"paperSize\":\"letter\""));
        assert!(json.contains("\"orientation\":\"landscape\""));
    }

    #[test]
    fn document_hook_pipeline_runs_default_and_custom_hooks() {
        struct TagTitleHook;
        impl DocumentHook for TagTitleHook {
            fn name(&self) -> &'static str {
                "tag-title"
            }
            fn on_rendered(&self, doc: &mut RenderedDocument) -> Result<(), CoreError> {
                doc.title = format!("[hook] {}", doc.title);
                Ok(())
            }
        }

        let mut pipeline = DocumentHookPipeline::with_default_hooks();
        assert_eq!(pipeline.len(), 2);
        assert!(!pipeline.is_empty());
        pipeline.register(Box::new(TagTitleHook));

        let mut doc = crate::markdown::parse_markdown_with_hooks(
            "---\ntitle: YAML Title\n---\n\nSome content here.\n",
            None,
            None,
            &crate::dialect::MarkdownDialect::default(),
            &pipeline,
        )
        .expect("parse with hooks");

        assert_eq!(doc.title, "[hook] YAML Title");
        doc.stats.reading_minutes = 0;
        DocumentHookPipeline::with_default_hooks()
            .run(&mut doc)
            .expect("rerun default hooks");
        assert!(doc.stats.reading_minutes >= 1);
    }
}
