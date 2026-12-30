pub mod annotations;
mod locator;
pub use locator::ParagraphLocator;
pub mod backlinks;
pub mod backup;
pub mod cbz;
pub mod dialect;
pub mod dictionary;
pub mod docx;
pub mod epub;
pub mod error;
pub mod extensions;
pub mod filenames;
pub mod format;
pub mod html;
pub mod markdown;
pub mod mobi;
pub mod pdf;
pub mod pdf_text;
pub mod plaintext;
pub mod pptx;
pub mod search;
pub mod state;
pub mod tabular;
pub mod workspace;
pub mod xlsx;

pub use annotations::{
    export_all_annotations_markdown, export_annotations_markdown, Annotation, DocumentAnnotations,
    FileAnnotationStore, GlobalAnnotationDocumentGroup, GlobalAnnotationsResponse, HighlightColor,
    PortableBackupBundle, PortableDocumentBackup, ANNOTATION_SCHEMA_VERSION, BACKUP_SCHEMA_VERSION,
    MAX_ANNOTATIONS_PER_DOC, MAX_BACKUP_BYTES, MAX_BACKUP_DOCUMENTS, MAX_SIDECAR_BYTES,
    PORTABLE_ANNOTATIONS_SUBDIR, PORTABLE_REED_DIR,
};
pub use backlinks::{
    backlinks_cache_stats, clear_backlinks_cache, extract_markdown_preview_excerpt,
    extract_markdown_title_hint, find_backlinks, resolve_wikilink_target, BacklinkEntry,
    BacklinkKind, BacklinksResponse, WikilinkPreview, WikilinkResolution, MAX_BACKLINKS_PER_FILE,
    MAX_BACKLINK_ITEMS, MAX_BACKLINK_SCAN_BYTES, MAX_BACKLINK_SCAN_FILES,
};
pub use cbz::{
    extract_cbz_cover_image, parse_cbz_file, CBZ_PAGES_PER_SECTION, MAX_CBZ_BYTES, MAX_CBZ_ENTRIES,
    MAX_CBZ_PAGES,
};
pub use dialect::{DialectInfo, MarkdownDialect, RawHtmlPolicy, DIALECT_ID, DIALECT_NAME};
pub use dictionary::{
    extract_stardict_zip_into_dir, load_local_dictionary, DictionaryEntry, DictionaryFormat,
    DictionaryInfo, DictionaryLookupResponse, LoadedDictionary, MAX_DICTIONARY_QUERY_CHARS,
};
pub use docx::{
    extract_docx_cover_image, parse_docx_file, sniff_zip_book_extension, MAX_DOCX_BYTES,
    MAX_DOCX_ENTRIES, MAX_DOCX_XML_BYTES,
};
pub use epub::{
    book_asset_url, extract_epub_cover_image, parse_epub_file, read_scoped_book_asset,
    read_scoped_book_asset_with_limit, read_scoped_epub_asset, read_scoped_epub_asset_with_limit,
    BOOK_ASSET_PROTOCOL_SCHEME, MAX_EPUB_BYTES, MAX_EPUB_CHAPTER_BYTES, MAX_EPUB_XML_BYTES,
};
pub use error::CoreError;
pub use extensions::{
    AnnotationAnchor, AnnotationStore, DocumentHook, DocumentHookPipeline, FrontMatterTitleHook,
    PageOrientation, PaperSize, PdfExportOptions, PdfExporter, ReadingTimeHook, SearchEngine,
    SearchHit,
};
pub use format::{
    is_azw3_file, is_cbz_file, is_docx_file, is_epub_file, is_html_file, is_log_file,
    is_markdown_file, is_mdx_file, is_mobi_file, is_pdf_file, is_pptx_file,
    is_supported_document_file, is_tabular_file, is_tsv_file, is_txt_file, is_xlsx_file,
    DocumentFormat, ALL_SUPPORTED_EXTENSIONS, CBZ_EXTENSIONS, DOCX_EXTENSIONS, EPUB_EXTENSIONS,
    HTML_EXTENSIONS, MARKDOWN_EXTENSIONS, MOBI_EXTENSIONS, PDF_EXTENSIONS, PPTX_EXTENSIONS,
    TABULAR_EXTENSIONS, TXT_EXTENSIONS, XLSX_EXTENSIONS,
};
pub use html::{
    decode_html_bytes, parse_html_bytes_with_scope, MAX_HTML_BYTES, MAX_HTML_DATA_IMAGE_LEN,
};
pub use markdown::{
    extract_frontmatter_aliases, parse_markdown, parse_markdown_with_hooks,
    parse_markdown_with_scope, DocumentFrontMatter, DocumentSectionInfo, DocumentStats,
    FrontMatterField, RenderedDocument, TocItem,
};
pub use mobi::{
    extract_mobi_cover_image, parse_mobi_file, MAX_MOBI_BYTES, MAX_MOBI_RECORDS,
    MAX_MOBI_TEXT_BYTES,
};
pub use pdf::{
    build_pdf_from_jpeg_pages, parse_http_range_header, parse_jpeg_dimensions, parse_pdf_metadata,
    parse_pdf_page_ranges, pdf_doc_url, read_scoped_pdf_slice, validate_pdf_export_path,
    PdfExportStage, PdfRangeRequest, PdfRasterPage, ScopedPdfSlice, MAX_PDF_BYTES,
    MAX_PDF_EXTRACT_PAGES, MAX_PDF_EXTRACT_PAGE_JPEG_BYTES, MAX_PDF_EXTRACT_TOTAL_BYTES,
    MAX_PDF_FULL_GET_BYTES, MAX_PDF_RANGE_BYTES, PDF_PROTOCOL_SCHEME,
};
pub use pdf_text::{
    extract_pdf_pages_text, extract_pdf_pages_text_from_bytes,
    extract_pdf_pages_text_from_bytes_cancellable, MAX_PDF_SEARCH_BYTES, MAX_PDF_SEARCH_PAGES,
};
pub use plaintext::{
    decode_text_bytes, parse_plain_text_bytes, MAX_TXT_BYTES, TXT_FALLBACK_CHUNK_BYTES,
    TXT_SECTION_THRESHOLD_BYTES,
};
pub use pptx::{
    extract_pptx_cover_image, parse_pptx_file, MAX_PPTX_BYTES, MAX_PPTX_ENTRIES, MAX_PPTX_SLIDES,
    MAX_PPTX_XML_BYTES, PPTX_SLIDES_PER_SECTION,
};
pub use search::{
    SearchCoverage, SearchFileGroup, SearchOptions, SearchTruncation, SkipReason, SkippedEntry,
    WorkspaceSearchEngine, WorkspaceSearchResponse, MAX_SKIPPED_ENTRIES,
};
pub use state::{
    sanitize_custom_font_family, sanitize_hex_color, AnnotationStorageMode, BookCustomMeta,
    BookmarkEntry, ChineseVariant, CloseBehavior, CustomThemeColors, FavoriteEntry,
    FontFamilyPreset, PaperPreset, PersistedState, ReaderPreferences, ReadingLayout,
    ReadingPosition, ReadingStats, RecentEntry, SavedWindowBounds, ShelfUsage, StateStore,
    ThemeMode, TransparencyMode, WindowPreferences, WorkspaceTarget, DEFAULT_WINDOW_HEIGHT,
    DEFAULT_WINDOW_WIDTH, MAX_BOOKMARKS_PER_DOC, MAX_CUSTOM_META_BOOKS, MAX_FAVORITE_FILES,
    MAX_OPENED_WORKSPACES, MAX_READING_DELTA_SECONDS, MAX_SHELF_FILES, MAX_TAGS_PER_BOOK,
    MAX_TAG_CHARS,
};
pub use tabular::{
    parse_delimited_records, parse_tabular_bytes, ParsedTable, TabularRow, MAX_TABULAR_BYTES,
    MAX_TABULAR_COLUMNS, MAX_TABULAR_ROWS, TABULAR_ROWS_PER_SECTION,
};
pub use workspace::{
    asset_url_for_relative_posix, canonical_display_path, canonicalize_local_path, contains_file,
    decode_base64_standard, encode_base64_standard, image_mime_for_path, inspect_relative_markdown,
    is_unc_path, normalize_display_path, open_target, open_target_with_limit,
    open_target_with_limits, path_compare_key, path_has_ignored_dir_relative_to, path_is_within,
    paths_equal, percent_decode_str, percent_encode_path_segments, read_document,
    read_document_in_scope, read_document_in_scope_at_position, read_document_in_scope_at_section,
    read_document_in_scope_with_limit, read_file_bounded, read_scoped_asset,
    read_scoped_asset_with_limit, reject_symlink_components_under, resolve_relative_markdown,
    rewrite_relative_image, should_ignore_dir, strip_prefix_components, validate_exported_svg,
    write_safe_export_file, ImageRewrite, RelativeMarkdownResolution, ScanLimits, ScopedAsset,
    WorkspaceKind, WorkspaceNode, WorkspaceScope, WorkspaceSnapshot, ASSET_PROTOCOL_SCHEME,
    MAX_ASSET_BYTES, MAX_DOCUMENT_BYTES, MAX_EXPORT_MEDIA_BYTES, MAX_SCAN_DEPTH, MAX_SCAN_ENTRIES,
    MAX_SCAN_FILES,
};
pub use xlsx::{
    parse_xlsx_file, MAX_XLSX_BYTES, MAX_XLSX_COLUMNS, MAX_XLSX_ENTRIES, MAX_XLSX_ROWS_PER_SHEET,
    MAX_XLSX_SHEETS, MAX_XLSX_XML_BYTES, XLSX_ROWS_PER_SECTION,
};
