use std::path::Path;

use serde::{Deserialize, Serialize};

pub const MARKDOWN_EXTENSIONS: &[&str] = &["md", "markdown", "mdown", "mkd"];
pub const TXT_EXTENSIONS: &[&str] = &["txt"];
pub const EPUB_EXTENSIONS: &[&str] = &["epub"];

/// Supported document format kinds routed through `reader-core`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum DocumentFormat {
    #[default]
    Markdown,
    PlainText,
    Epub,
}

impl DocumentFormat {
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?;
        if MARKDOWN_EXTENSIONS
            .iter()
            .any(|supported| ext.eq_ignore_ascii_case(supported))
        {
            return Some(Self::Markdown);
        }
        if TXT_EXTENSIONS
            .iter()
            .any(|supported| ext.eq_ignore_ascii_case(supported))
        {
            return Some(Self::PlainText);
        }
        if EPUB_EXTENSIONS
            .iter()
            .any(|supported| ext.eq_ignore_ascii_case(supported))
        {
            return Some(Self::Epub);
        }
        None
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Markdown => "Markdown",
            Self::PlainText => "TXT",
            Self::Epub => "EPUB",
        }
    }
}

/// Return true if `path` has a supported Markdown extension.
pub fn is_markdown_file(path: &Path) -> bool {
    matches!(DocumentFormat::from_path(path), Some(DocumentFormat::Markdown))
}

/// Return true if `path` has a supported plain-text (`.txt`) extension.
pub fn is_txt_file(path: &Path) -> bool {
    matches!(
        DocumentFormat::from_path(path),
        Some(DocumentFormat::PlainText)
    )
}

/// Return true if `path` has a supported EPUB (`.epub`) extension.
pub fn is_epub_file(path: &Path) -> bool {
    matches!(DocumentFormat::from_path(path), Some(DocumentFormat::Epub))
}

/// Return true if `path` matches any document format supported by Reed.
pub fn is_supported_document_file(path: &Path) -> bool {
    DocumentFormat::from_path(path).is_some()
}
