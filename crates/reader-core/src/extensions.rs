//! Extension points for Reed (留白).
//!
//! `SearchEngine`, `AnnotationStore`, and `PdfExporter` are implemented by
//! `crate::search::WorkspaceSearchEngine`, `crate::annotations::FileAnnotationStore`,
//! and the Tauri desktop shell respectively.
//! The remaining traits (`DocumentHook`, `FileWatcher`) are reserved for future milestones.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::format::DocumentFormat;
use crate::markdown::RenderedDocument;

/// Post-parse hook for future AST/HTML transforms or metadata extraction.
#[allow(dead_code)]
pub trait DocumentHook: Send + Sync {
    fn name(&self) -> &'static str;
    fn on_rendered(&self, _doc: &mut RenderedDocument) -> Result<(), CoreError> {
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
}
