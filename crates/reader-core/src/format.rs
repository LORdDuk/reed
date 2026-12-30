use std::path::Path;

use serde::{Deserialize, Serialize};

pub const MARKDOWN_EXTENSIONS: &[&str] = &["md", "markdown", "mdown", "mkd", "mdx"];
pub const TXT_EXTENSIONS: &[&str] = &["txt", "log"];
pub const TABULAR_EXTENSIONS: &[&str] = &["csv", "tsv"];
pub const HTML_EXTENSIONS: &[&str] = &["html", "htm"];
pub const DOCX_EXTENSIONS: &[&str] = &["docx"];
pub const XLSX_EXTENSIONS: &[&str] = &["xlsx"];
pub const PPTX_EXTENSIONS: &[&str] = &["pptx"];
pub const EPUB_EXTENSIONS: &[&str] = &["epub"];
pub const MOBI_EXTENSIONS: &[&str] = &["mobi", "azw3"];
pub const PDF_EXTENSIONS: &[&str] = &["pdf"];
pub const CBZ_EXTENSIONS: &[&str] = &["cbz"];
pub const ALL_SUPPORTED_EXTENSIONS: &[&str] = &[
    "md", "markdown", "mdown", "mkd", "mdx", "txt", "log", "csv", "tsv", "html", "htm", "docx",
    "xlsx", "pptx", "epub", "mobi", "azw3", "pdf", "cbz",
];

/// Supported document format kinds routed through `reader-core`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum DocumentFormat {
    #[default]
    Markdown,
    PlainText,
    Tabular,
    Html,
    Docx,
    Xlsx,
    Pptx,
    Epub,
    Mobi,
    Pdf,
    Cbz,
}

impl DocumentFormat {
    pub fn from_path(path: &Path) -> Option<Self> {
        Self::from_extension(path.extension()?.to_str()?)
    }

    /// The reader, document importers and direct downloads share one limit.
    pub fn max_bytes(self) -> u64 {
        match self {
            Self::Markdown => crate::MAX_DOCUMENT_BYTES,
            Self::PlainText => crate::MAX_TXT_BYTES,
            Self::Tabular => crate::MAX_TABULAR_BYTES,
            Self::Html => crate::MAX_HTML_BYTES,
            Self::Docx => crate::MAX_DOCX_BYTES,
            Self::Xlsx => crate::MAX_XLSX_BYTES,
            Self::Pptx => crate::MAX_PPTX_BYTES,
            Self::Epub => crate::MAX_EPUB_BYTES,
            Self::Mobi => crate::MAX_MOBI_BYTES,
            Self::Pdf => crate::MAX_PDF_BYTES,
            Self::Cbz => crate::MAX_CBZ_BYTES,
        }
    }

    pub fn from_extension(ext: &str) -> Option<Self> {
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
        if TABULAR_EXTENSIONS
            .iter()
            .any(|supported| ext.eq_ignore_ascii_case(supported))
        {
            return Some(Self::Tabular);
        }
        if HTML_EXTENSIONS
            .iter()
            .any(|supported| ext.eq_ignore_ascii_case(supported))
        {
            return Some(Self::Html);
        }
        if DOCX_EXTENSIONS
            .iter()
            .any(|supported| ext.eq_ignore_ascii_case(supported))
        {
            return Some(Self::Docx);
        }
        if XLSX_EXTENSIONS
            .iter()
            .any(|supported| ext.eq_ignore_ascii_case(supported))
        {
            return Some(Self::Xlsx);
        }
        if PPTX_EXTENSIONS
            .iter()
            .any(|supported| ext.eq_ignore_ascii_case(supported))
        {
            return Some(Self::Pptx);
        }
        if EPUB_EXTENSIONS
            .iter()
            .any(|supported| ext.eq_ignore_ascii_case(supported))
        {
            return Some(Self::Epub);
        }
        if MOBI_EXTENSIONS
            .iter()
            .any(|supported| ext.eq_ignore_ascii_case(supported))
        {
            return Some(Self::Mobi);
        }
        if PDF_EXTENSIONS
            .iter()
            .any(|supported| ext.eq_ignore_ascii_case(supported))
        {
            return Some(Self::Pdf);
        }
        if CBZ_EXTENSIONS
            .iter()
            .any(|supported| ext.eq_ignore_ascii_case(supported))
        {
            return Some(Self::Cbz);
        }
        None
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Markdown => "Markdown",
            Self::PlainText => "TXT",
            Self::Tabular => "CSV/TSV",
            Self::Html => "HTML",
            Self::Docx => "DOCX",
            Self::Xlsx => "XLSX",
            Self::Pptx => "PPTX",
            Self::Epub => "EPUB",
            Self::Mobi => "MOBI/AZW3",
            Self::Pdf => "PDF",
            Self::Cbz => "CBZ",
        }
    }

    /// Return true for formats that are allowed to resolve relative local images via `mdasset:`.
    pub fn supports_relative_local_assets(self) -> bool {
        matches!(self, Self::Markdown | Self::Html)
    }
}

fn has_extension_ci(path: &Path, expected: &str) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case(expected))
}

/// Return true if `path` has a supported Markdown extension (including `.mdx`).
pub fn is_markdown_file(path: &Path) -> bool {
    matches!(
        DocumentFormat::from_path(path),
        Some(DocumentFormat::Markdown)
    )
}

/// Return true if `path` has an `.mdx` extension.
pub fn is_mdx_file(path: &Path) -> bool {
    has_extension_ci(path, "mdx")
}

/// Return true if `path` has a supported plain-text (`.txt` / `.log`) extension.
pub fn is_txt_file(path: &Path) -> bool {
    matches!(
        DocumentFormat::from_path(path),
        Some(DocumentFormat::PlainText)
    )
}

/// Return true if `path` has a `.log` extension.
pub fn is_log_file(path: &Path) -> bool {
    has_extension_ci(path, "log")
}

/// Return true if `path` has a supported tabular (`.csv` / `.tsv`) extension.
pub fn is_tabular_file(path: &Path) -> bool {
    matches!(
        DocumentFormat::from_path(path),
        Some(DocumentFormat::Tabular)
    )
}

/// Return true if `path` has a `.tsv` extension.
pub fn is_tsv_file(path: &Path) -> bool {
    has_extension_ci(path, "tsv")
}

/// Return true if `path` has a supported offline HTML (`.html` / `.htm`) extension.
pub fn is_html_file(path: &Path) -> bool {
    matches!(DocumentFormat::from_path(path), Some(DocumentFormat::Html))
}

/// Return true if `path` has a supported Word (`.docx`) extension.
pub fn is_docx_file(path: &Path) -> bool {
    matches!(DocumentFormat::from_path(path), Some(DocumentFormat::Docx))
}

/// Return true if `path` has a supported Excel (`.xlsx`) extension.
pub fn is_xlsx_file(path: &Path) -> bool {
    matches!(DocumentFormat::from_path(path), Some(DocumentFormat::Xlsx))
}

/// Return true if `path` has a supported PowerPoint (`.pptx`) extension.
pub fn is_pptx_file(path: &Path) -> bool {
    matches!(DocumentFormat::from_path(path), Some(DocumentFormat::Pptx))
}

/// Return true if `path` has a supported EPUB (`.epub`) extension.
pub fn is_epub_file(path: &Path) -> bool {
    matches!(DocumentFormat::from_path(path), Some(DocumentFormat::Epub))
}

/// Return true if `path` has a supported MOBI/AZW3 (`.mobi` / `.azw3`) extension.
pub fn is_mobi_file(path: &Path) -> bool {
    matches!(DocumentFormat::from_path(path), Some(DocumentFormat::Mobi))
}

/// Return true if `path` has an `.azw3` extension.
pub fn is_azw3_file(path: &Path) -> bool {
    has_extension_ci(path, "azw3")
}

/// Return true if `path` has a supported PDF (`.pdf`) extension.
pub fn is_pdf_file(path: &Path) -> bool {
    matches!(DocumentFormat::from_path(path), Some(DocumentFormat::Pdf))
}

/// Return true if `path` has a supported CBZ comic archive (`.cbz`) extension.
pub fn is_cbz_file(path: &Path) -> bool {
    matches!(DocumentFormat::from_path(path), Some(DocumentFormat::Cbz))
}

/// Return true if `path` matches any document format supported by Reed.
pub fn is_supported_document_file(path: &Path) -> bool {
    DocumentFormat::from_path(path).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_phase1_extensions_case_insensitively() {
        assert_eq!(
            DocumentFormat::from_path(Path::new("guide.MDX")),
            Some(DocumentFormat::Markdown)
        );
        assert!(is_mdx_file(Path::new("guide.MDX")));
        assert_eq!(
            DocumentFormat::from_path(Path::new("app.LOG")),
            Some(DocumentFormat::PlainText)
        );
        assert!(is_log_file(Path::new("app.log")));
        assert_eq!(
            DocumentFormat::from_path(Path::new("data.csv")),
            Some(DocumentFormat::Tabular)
        );
        assert_eq!(
            DocumentFormat::from_path(Path::new("data.TSV")),
            Some(DocumentFormat::Tabular)
        );
        assert!(is_tsv_file(Path::new("data.TSV")));
        assert_eq!(
            DocumentFormat::from_path(Path::new("page.html")),
            Some(DocumentFormat::Html)
        );
        assert_eq!(
            DocumentFormat::from_path(Path::new("page.HTM")),
            Some(DocumentFormat::Html)
        );
        assert_eq!(
            DocumentFormat::from_path(Path::new("doc.DOCX")),
            Some(DocumentFormat::Docx)
        );
        assert!(is_docx_file(Path::new("doc.docx")));
        assert_eq!(
            DocumentFormat::from_path(Path::new("sheet.XLSX")),
            Some(DocumentFormat::Xlsx)
        );
        assert!(is_xlsx_file(Path::new("sheet.xlsx")));
        assert_eq!(
            DocumentFormat::from_path(Path::new("deck.PPTX")),
            Some(DocumentFormat::Pptx)
        );
        assert!(is_pptx_file(Path::new("deck.pptx")));
        assert_eq!(
            DocumentFormat::from_path(Path::new("book.mobi")),
            Some(DocumentFormat::Mobi)
        );
        assert_eq!(
            DocumentFormat::from_path(Path::new("book.AZW3")),
            Some(DocumentFormat::Mobi)
        );
        assert!(is_mobi_file(Path::new("book.mobi")));
        assert!(is_azw3_file(Path::new("book.AZW3")));
        assert!(!is_azw3_file(Path::new("book.mobi")));
        assert!(DocumentFormat::Markdown.supports_relative_local_assets());
        assert!(DocumentFormat::Html.supports_relative_local_assets());
        assert!(!DocumentFormat::Docx.supports_relative_local_assets());
        assert!(!DocumentFormat::Xlsx.supports_relative_local_assets());
        assert!(!DocumentFormat::Pptx.supports_relative_local_assets());
        assert!(!DocumentFormat::PlainText.supports_relative_local_assets());
        assert!(!DocumentFormat::Tabular.supports_relative_local_assets());
        assert!(!DocumentFormat::Epub.supports_relative_local_assets());
        assert!(!DocumentFormat::Mobi.supports_relative_local_assets());
        assert!(!DocumentFormat::Pdf.supports_relative_local_assets());
        assert_eq!(
            DocumentFormat::from_path(Path::new("comic.CBZ")),
            Some(DocumentFormat::Cbz)
        );
        assert!(is_cbz_file(Path::new("comic.cbz")));
        assert!(!DocumentFormat::Cbz.supports_relative_local_assets());
    }
}
