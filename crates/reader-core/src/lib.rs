pub mod dialect;
pub mod error;
pub mod extensions;
pub mod markdown;
pub mod state;
pub mod workspace;

pub use dialect::{DialectInfo, MarkdownDialect, RawHtmlPolicy, DIALECT_ID, DIALECT_NAME};
pub use error::CoreError;
pub use markdown::{
    parse_markdown, parse_markdown_with_scope, DocumentStats, RenderedDocument, TocItem,
};
pub use state::{
    CloseBehavior, PersistedState, ReaderPreferences, ReadingPosition, RecentEntry, StateStore,
    ThemeMode, WorkspaceTarget,
};
pub use workspace::{
    asset_url_for_relative_posix, canonical_display_path, contains_file, image_mime_for_path,
    inspect_relative_markdown, is_markdown_file, normalize_display_path, open_target,
    open_target_with_limit, open_target_with_limits, path_is_within, paths_equal,
    percent_decode_str, percent_encode_path_segments, read_document, read_document_in_scope,
    read_document_in_scope_with_limit, read_scoped_asset, read_scoped_asset_with_limit,
    resolve_relative_markdown, rewrite_relative_image, ImageRewrite, RelativeMarkdownResolution,
    ScanLimits, ScopedAsset, WorkspaceKind, WorkspaceNode, WorkspaceScope, WorkspaceSnapshot,
    ASSET_PROTOCOL_SCHEME, MAX_ASSET_BYTES, MAX_DOCUMENT_BYTES, MAX_SCAN_DEPTH, MAX_SCAN_ENTRIES,
    MAX_SCAN_FILES,
};
