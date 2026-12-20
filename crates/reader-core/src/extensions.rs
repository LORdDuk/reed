//! Extension points for Reed (留白).
//!
//! `SearchEngine` and `AnnotationStore` are implemented by `crate::search::WorkspaceSearchEngine`
//! and `crate::annotations::FileAnnotationStore` respectively.
//! The remaining traits (`DocumentHook`, `FileWatcher`, `PdfExporter`) are reserved for future milestones.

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

/// Reserved PDF export settings for native WebView print/PDF adapters.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfExportOptions {
    pub output_path: String,
    pub include_backgrounds: bool,
}

/// Reserved interface for Windows WebView2 / Android PDF export bridges.
#[allow(dead_code)]
pub trait PdfExporter: Send + Sync {
    fn export_pdf(&self, options: &PdfExportOptions) -> Result<(), CoreError>;
}
