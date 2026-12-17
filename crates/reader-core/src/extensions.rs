#![allow(dead_code)]

//! Reserved extension points for future milestones (M2–M4).
//!
//! v0.1 intentionally ships none of these concrete implementations:
//! - KaTeX math rendering
//! - Mermaid diagram rendering
//! - Full-text search (`SQLite FTS5` / `tantivy`)
//! - Sidecar annotations anchored with `data-sourcepos` + text quotes
//! - Live file watching (`notify`)
//! - Native PDF export (Windows WebView2 `PrintToPdf` / Android `PrintDocumentAdapter`)

use std::path::Path;

use crate::error::CoreError;
use crate::markdown::RenderedDocument;

/// Post-parse hook for future AST/HTML transforms or metadata extraction.
pub trait DocumentHook: Send + Sync {
    fn name(&self) -> &'static str;
    fn on_rendered(&self, _doc: &mut RenderedDocument) -> Result<(), CoreError> {
        Ok(())
    }
}

/// Future full-text search hit returned by `SearchEngine`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub path: String,
    pub title: String,
    pub snippet: String,
    pub line: usize,
}

/// Reserved interface for workspace full-text indexing and search (e.g. SQLite FTS5).
pub trait SearchEngine: Send + Sync {
    fn index_workspace(&self, root: &Path) -> Result<(), CoreError>;
    fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>, CoreError>;
}

/// Reserved anchor payload for sidecar JSON annotations (`.mdreader/notes/`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnotationAnchor {
    pub exact: String,
    pub prefix: String,
    pub suffix: String,
    pub source_line: usize,
}

/// Reserved storage interface for document highlights and margin notes.
pub trait AnnotationStore: Send + Sync {
    fn list_for_file(&self, path: &Path) -> Result<Vec<AnnotationAnchor>, CoreError>;
}

/// Reserved interface for live filesystem change watching (`notify`).
pub trait FileWatcher: Send + Sync {
    fn watch_workspace(&self, root: &Path) -> Result<(), CoreError>;
    fn unwatch_all(&self) -> Result<(), CoreError>;
}

/// Reserved PDF export settings for native WebView print/PDF adapters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfExportOptions {
    pub output_path: String,
    pub include_backgrounds: bool,
}

/// Reserved interface for Windows WebView2 / Android PDF export bridges.
pub trait PdfExporter: Send + Sync {
    fn export_pdf(&self, options: &PdfExportOptions) -> Result<(), CoreError>;
}
