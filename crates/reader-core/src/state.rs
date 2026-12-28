use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::dialect::RawHtmlPolicy;
use crate::error::CoreError;
use crate::workspace::{
    canonical_display_path, is_unc_path, normalize_display_path, path_compare_key,
    path_has_ignored_dir_relative_to, path_is_within, WorkspaceKind,
};

const STATE_SCHEMA_VERSION: u32 = 1;
const MAX_RECENT_FILES: usize = 15;
pub const MAX_FAVORITE_FILES: usize = 50;
const MAX_SAVED_POSITIONS: usize = 1_000;
/// Only folder roots require recursive scans. Independent documents have
/// exact-file scopes and a separate budget aligned with saved positions.
pub const MAX_OPENED_WORKSPACES: usize = 20;
pub const MAX_SHELF_FILES: usize = MAX_SAVED_POSITIONS;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ShelfUsage {
    pub files: usize,
    pub folders: usize,
}

impl ShelfUsage {
    pub fn from_kinds(kinds: impl IntoIterator<Item = WorkspaceKind>) -> Self {
        let mut usage = Self::default();
        for kind in kinds {
            match kind {
                WorkspaceKind::Folder => usage.folders += 1,
                WorkspaceKind::SingleFile => usage.files += 1,
            }
        }
        usage
    }

    pub fn validate(self) -> Result<(), String> {
        if self.folders > MAX_OPENED_WORKSPACES {
            return Err(format!(
                "文件夹数量为 {}，上限为 {MAX_OPENED_WORKSPACES} 个。请先移出部分文件夹，独立文件不占文件夹名额。",
                self.folders
            ));
        }
        if self.files > MAX_SHELF_FILES {
            return Err(format!(
                "独立文件数量为 {}，上限为 {MAX_SHELF_FILES} 个。可改为导入文件夹或先移出部分独立文件。",
                self.files
            ));
        }
        Ok(())
    }
}
pub const DEFAULT_WINDOW_WIDTH: u32 = 1280;
pub const DEFAULT_WINDOW_HEIGHT: u32 = 820;
const MIN_SAVED_WINDOW_WIDTH: u32 = 840;
const MAX_SAVED_WINDOW_WIDTH: u32 = 7_680;
const MIN_SAVED_WINDOW_HEIGHT: u32 = 560;
const MAX_SAVED_WINDOW_HEIGHT: u32 = 4_320;
const MAX_SAVED_WINDOW_COORD: i32 = 32_768;
pub const MAX_BOOKMARKS_PER_DOC: usize = 100;
const MAX_BOOKMARK_DOCS: usize = 500;
const MAX_BOOKMARK_LABEL_CHARS: usize = 80;
pub const MAX_TAGS_PER_BOOK: usize = 10;
pub const MAX_TAG_CHARS: usize = 24;
const MAX_TAGGED_BOOKS: usize = 1_000;
pub const MAX_CUSTOM_META_TITLE_CHARS: usize = 160;
pub const MAX_CUSTOM_META_AUTHOR_CHARS: usize = 120;
pub const MAX_CUSTOM_META_DESC_CHARS: usize = 500;
pub const MAX_CUSTOM_META_BOOKS: usize = 1_000;
// One daily counter is small. Keep a lifetime of history for streaks and the
// 16-week heatmap, with an independent hard limit for imported state.
const MAX_READING_STATS_DAYS: usize = 36_525;
const MAX_READING_STATS_DOCS: usize = 1_000;
pub const MAX_READING_DELTA_SECONDS: u64 = 120;

/// Reader color theme options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Sepia,
    Dark,
}

/// Where non-invasive annotation sidecar JSON files are persisted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum AnnotationStorageMode {
    #[default]
    AppData,
    WorkspacePortable,
}

/// Window close action preference when the user closes the main window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum CloseBehavior {
    #[default]
    Ask,
    MinimizeToTray,
    Exit,
}

/// Built-in font family presets for the reader viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum FontFamilyPreset {
    #[default]
    System,
    Serif,
    Sans,
    Kai,
    Mono,
}

/// Reading layout mode for reflowable documents (Markdown / TXT / EPUB).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ReadingLayout {
    #[default]
    Scroll,
    Paged,
    Dual,
}

/// Optional Chinese script conversion mode applied non-destructively at render time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ChineseVariant {
    #[default]
    Original,
    Simplified,
    Traditional,
}

fn default_paragraph_spacing() -> f64 {
    1.05
}

fn default_ui_font_size() -> u16 {
    14
}

const MAX_CUSTOM_FONT_CHARS: usize = 64;

fn is_disallowed_font_char(ch: char) -> bool {
    matches!(
        ch,
        '"' | '\''
            | '\\'
            | ';'
            | '{'
            | '}'
            | '('
            | ')'
            | '<'
            | '>'
            | '/'
            | '*'
            | '\0'
            | '\u{00AD}'
            | '\u{061C}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

/// Strip control, bidi/zero-width format characters, and CSS syntax metacharacters
/// from a user-supplied font family name.
pub fn sanitize_custom_font_family(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_ws = false;
    let mut char_count = 0usize;
    for ch in raw.chars() {
        if is_disallowed_font_char(ch) {
            continue;
        }
        if ch.is_whitespace() {
            if !out.is_empty() && !prev_ws {
                prev_ws = true;
            }
            continue;
        }
        if ch.is_control() {
            continue;
        }
        if prev_ws {
            if char_count + 1 >= MAX_CUSTOM_FONT_CHARS {
                break;
            }
            out.push(' ');
            char_count += 1;
            prev_ws = false;
        }
        if char_count >= MAX_CUSTOM_FONT_CHARS {
            break;
        }
        out.push(ch);
        char_count += 1;
    }
    out.trim().to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum PaperPreset {
    #[default]
    Default,
    Xuanzhi,
    Eyecare,
    Parchment,
    Oled,
    Custom,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CustomThemeColors {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg_app: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg_paper: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_primary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_accent: Option<String>,
}

pub fn sanitize_hex_color(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.len() != 7 || !trimmed.starts_with('#') {
        return None;
    }
    if !trimmed[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(trimmed.to_ascii_lowercase())
}

impl CustomThemeColors {
    pub fn sanitized(self) -> Self {
        Self {
            bg_app: sanitize_hex_color(self.bg_app.as_deref()),
            bg_paper: sanitize_hex_color(self.bg_paper.as_deref()),
            text_primary: sanitize_hex_color(self.text_primary.as_deref()),
            text_accent: sanitize_hex_color(self.text_accent.as_deref()),
        }
    }
}

/// Persisted typography and layout preferences for the reader viewport.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReaderPreferences {
    pub font_size: u16,
    pub line_height: f64,
    pub content_width: u16,
    #[serde(default = "default_paragraph_spacing")]
    pub paragraph_spacing: f64,
    #[serde(default)]
    pub font_family: FontFamilyPreset,
    #[serde(default)]
    pub custom_font_family: String,
    #[serde(default)]
    pub reading_layout: ReadingLayout,
    #[serde(default)]
    pub paragraph_indent: bool,
    #[serde(default)]
    pub cjk_spacing: bool,
    #[serde(default)]
    pub chinese_variant: ChineseVariant,
    #[serde(default)]
    pub ui_font_family: FontFamilyPreset,
    #[serde(default)]
    pub custom_ui_font_family: String,
    #[serde(default = "default_ui_font_size")]
    pub ui_font_size: u16,
    #[serde(default)]
    pub paper_preset: PaperPreset,
    #[serde(default)]
    pub custom_theme_colors: CustomThemeColors,
}

impl Default for ReaderPreferences {
    fn default() -> Self {
        Self {
            font_size: 16,
            line_height: 1.85,
            content_width: 760,
            paragraph_spacing: default_paragraph_spacing(),
            font_family: FontFamilyPreset::System,
            custom_font_family: String::new(),
            reading_layout: ReadingLayout::Scroll,
            paragraph_indent: false,
            cjk_spacing: false,
            chinese_variant: ChineseVariant::Original,
            ui_font_family: FontFamilyPreset::System,
            custom_ui_font_family: String::new(),
            ui_font_size: default_ui_font_size(),
            paper_preset: PaperPreset::Default,
            custom_theme_colors: CustomThemeColors::default(),
        }
    }
}

impl ReaderPreferences {
    pub fn sanitized(self) -> Self {
        let font_size = self.font_size.clamp(13, 24);
        let line_height = if self.line_height.is_finite() {
            (self.line_height.clamp(1.4, 2.2) * 100.0).round() / 100.0
        } else {
            1.85
        };
        let content_width = self.content_width.clamp(640, 1120);
        let paragraph_spacing = if self.paragraph_spacing.is_finite() {
            (self.paragraph_spacing.clamp(0.5, 2.0) * 100.0).round() / 100.0
        } else {
            default_paragraph_spacing()
        };
        let custom_font_family = sanitize_custom_font_family(&self.custom_font_family);
        let custom_ui_font_family = sanitize_custom_font_family(&self.custom_ui_font_family);
        let ui_font_size = self.ui_font_size.clamp(12, 18);
        Self {
            font_size,
            line_height,
            content_width,
            paragraph_spacing,
            font_family: self.font_family,
            custom_font_family,
            reading_layout: self.reading_layout,
            paragraph_indent: self.paragraph_indent,
            cjk_spacing: self.cjk_spacing,
            chinese_variant: self.chinese_variant,
            ui_font_family: self.ui_font_family,
            custom_ui_font_family,
            ui_font_size,
            paper_preset: self.paper_preset,
            custom_theme_colors: self.custom_theme_colors.sanitized(),
        }
    }
}

/// Last opened workspace target (single file or folder).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceTarget {
    pub kind: WorkspaceKind,
    pub path: String,
}

/// Recently opened Markdown document metadata including originating workspace context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentEntry {
    pub path: String,
    pub title: String,
    pub file_name: String,
    pub last_opened_at: u64,
    #[serde(default)]
    pub workspace_kind: Option<WorkspaceKind>,
    #[serde(default)]
    pub workspace_root: Option<String>,
}

/// Saved reading progress for a specific file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadingPosition {
    pub scroll_top: f64,
    pub scroll_ratio: f64,
    pub active_heading_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section_index: Option<usize>,
    /// Keep chapter-local scroll_ratio for restoring the viewport.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section_total: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_offset_ratio: Option<f64>,
    pub updated_at: u64,
}

fn default_auto_check_updates() -> bool {
    true
}

/// Pinned/favorite document metadata including originating workspace context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteEntry {
    pub path: String,
    pub title: String,
    pub file_name: String,
    pub pinned_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_kind: Option<WorkspaceKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_root: Option<String>,
}

/// Window transparency rendering mode for desktop hosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum TransparencyMode {
    #[default]
    Off,
    Background,
    Full,
}

fn default_background_opacity() -> u8 {
    25
}

fn default_full_opacity() -> u8 {
    65
}

fn default_true() -> bool {
    true
}

/// Persisted desktop window appearance and lock preferences.
/// Runtime-only states (`borderless`, `window_locked`) are intentionally excluded
/// so relaunching the app never traps the user in click-through or borderless mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowPreferences {
    #[serde(default)]
    pub transparency_mode: TransparencyMode,
    #[serde(default = "default_background_opacity")]
    pub background_opacity: u8,
    #[serde(default = "default_full_opacity")]
    pub full_opacity: u8,
    #[serde(default = "default_true")]
    pub text_halo: bool,
    #[serde(default)]
    pub always_on_top: bool,
    #[serde(default = "default_true")]
    pub click_through_on_window_lock: bool,
}

impl Default for WindowPreferences {
    fn default() -> Self {
        Self {
            transparency_mode: TransparencyMode::Off,
            background_opacity: default_background_opacity(),
            full_opacity: default_full_opacity(),
            text_halo: true,
            always_on_top: false,
            click_through_on_window_lock: true,
        }
    }
}

impl WindowPreferences {
    pub fn sanitized(self) -> Self {
        Self {
            transparency_mode: self.transparency_mode,
            background_opacity: self.background_opacity.min(95),
            full_opacity: self.full_opacity.clamp(15, 95),
            text_halo: self.text_halo,
            always_on_top: self.always_on_top,
            click_through_on_window_lock: self.click_through_on_window_lock,
        }
    }
}

/// Persisted desktop window dimensions, position, and maximized state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedWindowBounds {
    pub width: u32,
    pub height: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<i32>,
    #[serde(default)]
    pub maximized: bool,
}

impl SavedWindowBounds {
    pub fn sanitized(self) -> Self {
        let width = self
            .width
            .clamp(MIN_SAVED_WINDOW_WIDTH, MAX_SAVED_WINDOW_WIDTH);
        let height = self
            .height
            .clamp(MIN_SAVED_WINDOW_HEIGHT, MAX_SAVED_WINDOW_HEIGHT);
        let (x, y) = match (self.x, self.y) {
            (Some(x), Some(y))
                if x.unsigned_abs() <= MAX_SAVED_WINDOW_COORD as u32
                    && y.unsigned_abs() <= MAX_SAVED_WINDOW_COORD as u32 =>
            {
                (Some(x), Some(y))
            }
            _ => (None, None),
        };
        Self {
            width,
            height,
            x,
            y,
            maximized: self.maximized,
        }
    }
}

/// Saved lightweight bookmark pointing to a reading position inside a document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BookmarkEntry {
    pub id: String,
    pub label: String,
    pub scroll_top: f64,
    pub scroll_ratio: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section_index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_number: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_offset_ratio: Option<f64>,
    pub created_at: u64,
}

/// Purely local reading duration statistics.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadingStats {
    #[serde(default)]
    pub total_seconds: u64,
    #[serde(default)]
    pub daily_seconds: BTreeMap<String, u64>,
    #[serde(default)]
    pub document_seconds: HashMap<String, u64>,
}

/// User-customized metadata overriding a document's detected title/author/description.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BookCustomMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl BookCustomMeta {
    pub fn is_empty(&self) -> bool {
        self.title.is_none() && self.author.is_none() && self.description.is_none()
    }
}

/// Full JSON-persisted reader state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedState {
    pub version: u32,
    pub theme: ThemeMode,
    #[serde(default)]
    pub preferences: ReaderPreferences,
    #[serde(default)]
    pub window_preferences: WindowPreferences,
    #[serde(default)]
    pub close_behavior: CloseBehavior,
    #[serde(default)]
    pub raw_html_policy: RawHtmlPolicy,
    #[serde(default)]
    pub annotation_storage: AnnotationStorageMode,
    #[serde(default = "default_auto_check_updates")]
    pub auto_check_updates: bool,
    #[serde(default = "default_true")]
    pub remember_window_bounds: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_window_bounds: Option<SavedWindowBounds>,
    /// Durable shelf catalog, including temporarily unavailable local items.
    /// Preserve the v1 wire name. Entries are not live authorization scopes.
    #[serde(default)]
    pub opened_targets: Vec<WorkspaceTarget>,
    pub last_target: Option<WorkspaceTarget>,
    pub last_active_file: Option<String>,
    pub recent_files: Vec<RecentEntry>,
    #[serde(default)]
    pub favorite_files: Vec<FavoriteEntry>,
    pub positions: HashMap<String, ReadingPosition>,
    #[serde(default)]
    pub bookmarks: HashMap<String, Vec<BookmarkEntry>>,
    #[serde(default)]
    pub book_tags: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub book_metadata: HashMap<String, BookCustomMeta>,
    #[serde(default)]
    pub reading_stats: ReadingStats,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dictionary_path: Option<String>,
}

impl Default for PersistedState {
    fn default() -> Self {
        Self {
            version: STATE_SCHEMA_VERSION,
            theme: ThemeMode::System,
            preferences: ReaderPreferences::default(),
            window_preferences: WindowPreferences::default(),
            close_behavior: CloseBehavior::Ask,
            raw_html_policy: RawHtmlPolicy::Omit,
            annotation_storage: AnnotationStorageMode::AppData,
            auto_check_updates: true,
            remember_window_bounds: true,
            saved_window_bounds: None,
            opened_targets: Vec::new(),
            last_target: None,
            last_active_file: None,
            recent_files: Vec::new(),
            favorite_files: Vec::new(),
            positions: HashMap::new(),
            bookmarks: HashMap::new(),
            book_tags: HashMap::new(),
            book_metadata: HashMap::new(),
            reading_stats: ReadingStats::default(),
            dictionary_path: None,
        }
    }
}

impl PersistedState {
    pub fn set_theme(&mut self, theme: ThemeMode) {
        self.theme = theme;
    }

    pub fn set_preferences(&mut self, preferences: ReaderPreferences) {
        self.preferences = preferences.sanitized();
    }

    pub fn set_window_preferences(&mut self, preferences: WindowPreferences) {
        self.window_preferences = preferences.sanitized();
    }

    pub fn set_close_behavior(&mut self, behavior: CloseBehavior) {
        self.close_behavior = behavior;
    }

    pub fn set_raw_html_policy(&mut self, policy: RawHtmlPolicy) {
        self.raw_html_policy = policy;
    }

    pub fn set_annotation_storage(&mut self, mode: AnnotationStorageMode) {
        self.annotation_storage = mode;
    }

    pub fn set_auto_check_updates(&mut self, enabled: bool) {
        self.auto_check_updates = enabled;
    }

    pub fn set_remember_window_bounds(&mut self, enabled: bool) {
        self.remember_window_bounds = enabled;
        if !enabled {
            self.saved_window_bounds = None;
        }
    }

    pub fn set_saved_window_bounds(&mut self, bounds: Option<SavedWindowBounds>) {
        self.saved_window_bounds = bounds.map(SavedWindowBounds::sanitized);
    }

    pub fn set_dictionary_path(&mut self, path: Option<String>) {
        self.dictionary_path = sanitize_dictionary_path(path);
    }

    pub fn record_open_target(&mut self, target: WorkspaceTarget) {
        self.add_opened_target(target);
    }

    pub fn shelf_usage(&self) -> ShelfUsage {
        ShelfUsage::from_kinds(self.opened_targets.iter().map(|target| target.kind))
    }

    pub fn add_opened_target(&mut self, mut target: WorkspaceTarget) {
        target.path = normalize_persisted_path(&target.path);
        let target_key = path_compare_key(&target.path);

        match target.kind {
            WorkspaceKind::SingleFile => {
                let target_path = Path::new(&target.path);
                let covering_folder = self
                    .opened_targets
                    .iter()
                    .filter(|existing| existing.kind == WorkspaceKind::Folder)
                    .filter_map(|existing| {
                        let root_path = Path::new(&existing.path);
                        if path_is_within(target_path, root_path)
                            && !path_has_ignored_dir_relative_to(target_path, root_path)
                            && scanned_folder(root_path).is_some_and(|snapshot| {
                                crate::contains_file(&snapshot, &target.path)
                            })
                        {
                            Some((root_path.components().count(), existing.clone()))
                        } else {
                            None
                        }
                    })
                    .max_by_key(|(depth, _)| *depth)
                    .map(|(_, ws)| ws);
                if let Some(folder) = covering_folder {
                    self.last_target = Some(folder);
                    return;
                }
                self.last_target = Some(target.clone());
                if !self.opened_targets.iter().any(|existing| {
                    existing.kind == WorkspaceKind::SingleFile
                        && path_compare_key(&existing.path) == target_key
                }) {
                    self.opened_targets.push(target);
                }
            }
            WorkspaceKind::Folder => {
                self.last_target = Some(target.clone());
                let folder_path = Path::new(&target.path);
                if let Some(snapshot) = scanned_folder(folder_path) {
                    let visible = snapshot.visible_file_keys();
                    self.opened_targets.retain(|existing| {
                        existing.kind != WorkspaceKind::SingleFile
                            || !visible.contains(&path_compare_key(&existing.path))
                    });
                }
                if !self.opened_targets.iter().any(|existing| {
                    existing.kind == WorkspaceKind::Folder
                        && path_compare_key(&existing.path) == target_key
                }) {
                    self.opened_targets.push(target);
                }
            }
        }

        // Keep the complete candidate until the transaction is validated.
        // A folder later in the same batch can absorb single-file roots.
    }

    pub fn remove_opened_target(&mut self, root_path: &str) -> bool {
        let canonical_key = persisted_path_compare_key(root_path);
        let raw_key = path_compare_key(root_path);
        let matches = |candidate: &str| {
            let ck = persisted_path_compare_key(candidate);
            let rk = path_compare_key(candidate);
            ck == canonical_key || rk == raw_key || ck == raw_key || rk == canonical_key
        };

        let mut removed_folder_roots: Vec<PathBuf> = Vec::new();
        let before = self.opened_targets.len();
        self.opened_targets.retain(|t| {
            if matches(&t.path) {
                if t.kind == WorkspaceKind::Folder {
                    removed_folder_roots.push(PathBuf::from(normalize_persisted_path(&t.path)));
                }
                false
            } else {
                true
            }
        });
        let removed = self.opened_targets.len() != before;
        let last_invalid = self.opened_targets.is_empty()
            || self.last_target.as_ref().is_some_and(|t| {
                matches(&t.path)
                    || removed_folder_roots.iter().any(|fr| {
                        t.kind == WorkspaceKind::SingleFile
                            && path_is_within(Path::new(&normalize_persisted_path(&t.path)), fr)
                    })
            });
        if last_invalid {
            self.last_target = self.opened_targets.first().cloned();
        }
        removed
    }

    pub fn remove_recent_file(&mut self, path: &str) -> bool {
        let canonical_key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        let before = self.recent_files.len();
        self.recent_files.retain(|entry| {
            let ek = path_compare_key(&entry.path);
            let eck = persisted_path_compare_key(&entry.path);
            ek != canonical_key && ek != raw_key && eck != canonical_key && eck != raw_key
        });
        self.recent_files.len() != before
    }

    pub fn clear_recent_files(&mut self) -> usize {
        let count = self.recent_files.len();
        self.recent_files.clear();
        count
    }

    pub fn clear_position(&mut self, path: &str) -> bool {
        let canonical_key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        let removed_canonical = self.positions.remove(&canonical_key).is_some();
        let removed_raw = if raw_key != canonical_key {
            self.positions.remove(&raw_key).is_some()
        } else {
            false
        };
        removed_canonical || removed_raw
    }

    /// Removes an imported single-file bookshelf item.
    ///
    /// Only the matching `SingleFile` entry in `opened_targets` is removed (plus a
    /// `last_target` fallback). Browsing/reading records (`recent_files`,
    /// `favorite_files`, `positions`, `bookmarks`, `book_tags`) are intentionally
    /// preserved so removing a shelf import never erases reading history.
    pub fn remove_single_file_library_item(&mut self, path: &str) {
        self.remove_single_file_library_items([path]);
    }

    /// Traverse the catalog only once when removing a large selection.
    pub fn remove_single_file_library_items<'a>(
        &mut self,
        paths: impl IntoIterator<Item = &'a str>,
    ) {
        let mut keys = HashSet::new();
        for path in paths {
            keys.insert(path_compare_key(path));
            keys.insert(persisted_path_compare_key(path));
        }
        if keys.is_empty() {
            return;
        }
        let matches = |candidate: &str| {
            keys.contains(&path_compare_key(candidate))
                || keys.contains(&persisted_path_compare_key(candidate))
        };

        self.opened_targets
            .retain(|t| !(t.kind == WorkspaceKind::SingleFile && matches(&t.path)));
        if self
            .last_target
            .as_ref()
            .is_some_and(|t| t.kind == WorkspaceKind::SingleFile && matches(&t.path))
        {
            self.last_target = self.opened_targets.first().cloned();
        }
    }

    /// Clears imported bookshelf roots only (`opened_targets` / `last_target`).
    ///
    /// Browsing history (`recent_files`) is cleared separately by
    /// [`Self::clear_recent_files`]; `favorite_files` are also preserved here.
    pub fn clear_library_records(&mut self) {
        self.opened_targets.clear();
        self.last_target = None;
    }

    pub fn remove_file_history(&mut self, path: &str) {
        let canonical_key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        let matches = |candidate: &str| {
            let ck = persisted_path_compare_key(candidate);
            let rk = path_compare_key(candidate);
            ck == canonical_key || rk == raw_key || ck == raw_key || rk == canonical_key
        };
        let matches_lexical = |candidate: &str| {
            let rk = path_compare_key(candidate);
            rk == canonical_key || rk == raw_key
        };

        self.recent_files.retain(|entry| !matches(&entry.path));
        self.favorite_files.retain(|entry| !matches(&entry.path));
        self.positions.retain(|k, _| !matches_lexical(k));
        self.bookmarks.retain(|k, _| !matches_lexical(k));
        self.book_tags.retain(|k, _| !matches_lexical(k));
        self.book_metadata.retain(|k, _| !matches_lexical(k));
        self.reading_stats
            .document_seconds
            .retain(|k, _| !matches_lexical(k));
        self.opened_targets
            .retain(|t| !(t.kind == WorkspaceKind::SingleFile && matches(&t.path)));
        if self.last_active_file.as_deref().is_some_and(matches) {
            self.last_active_file = None;
        }
        if self
            .last_target
            .as_ref()
            .is_some_and(|t| t.kind == WorkspaceKind::SingleFile && matches(&t.path))
        {
            self.last_target = self.opened_targets.first().cloned();
        }
    }

    pub fn rename_file_history(
        &mut self,
        old_path: &str,
        new_path: &str,
        new_file_name: &str,
        new_title: Option<&str>,
    ) {
        let normalized_new = normalize_persisted_path(new_path);
        let new_canonical_key = persisted_path_compare_key(&normalized_new);
        let old_canonical_key = persisted_path_compare_key(old_path);
        let old_raw_key = path_compare_key(old_path);
        let matches_old = |candidate: &str| {
            let ck = persisted_path_compare_key(candidate);
            let rk = path_compare_key(candidate);
            ck == old_canonical_key
                || rk == old_raw_key
                || ck == old_raw_key
                || rk == old_canonical_key
        };
        let matches_old_lexical = |candidate: &str| {
            let rk = path_compare_key(candidate);
            rk == old_canonical_key || rk == old_raw_key
        };

        let mut updated_recent: Vec<RecentEntry> = Vec::with_capacity(self.recent_files.len());
        let mut seen_keys: HashMap<String, usize> = HashMap::new();
        let evict_dest_orphan =
            new_canonical_key != old_canonical_key && new_canonical_key != old_raw_key;
        for mut entry in self.recent_files.drain(..) {
            if matches_old(&entry.path) {
                entry.path = normalized_new.clone();
                entry.file_name = new_file_name.to_string();
                if let Some(title) = new_title {
                    entry.title = title.to_string();
                }
                if entry.workspace_kind == Some(WorkspaceKind::SingleFile) {
                    entry.workspace_root = Some(normalized_new.clone());
                }
            } else if evict_dest_orphan
                && persisted_path_compare_key(&entry.path) == new_canonical_key
            {
                // Evict stale orphaned recent entry already at the destination path.
                continue;
            }
            let key = persisted_path_compare_key(&entry.path);
            if let Some(&idx) = seen_keys.get(&key) {
                if entry.last_opened_at > updated_recent[idx].last_opened_at {
                    updated_recent[idx] = entry;
                }
            } else {
                seen_keys.insert(key, updated_recent.len());
                updated_recent.push(entry);
            }
        }
        updated_recent.sort_by_key(|a| std::cmp::Reverse(a.last_opened_at));
        updated_recent.truncate(MAX_RECENT_FILES);
        self.recent_files = updated_recent;

        let mut updated_favorites: Vec<FavoriteEntry> =
            Vec::with_capacity(self.favorite_files.len());
        let mut seen_fav_keys: HashMap<String, usize> = HashMap::new();
        for mut entry in self.favorite_files.drain(..) {
            if matches_old(&entry.path) {
                entry.path = normalized_new.clone();
                entry.file_name = new_file_name.to_string();
                if let Some(title) = new_title {
                    entry.title = title.to_string();
                }
                if entry.workspace_kind == Some(WorkspaceKind::SingleFile) {
                    entry.workspace_root = Some(normalized_new.clone());
                }
            } else if evict_dest_orphan
                && persisted_path_compare_key(&entry.path) == new_canonical_key
            {
                // Evict stale orphaned favorite already at the destination path.
                continue;
            }
            let key = persisted_path_compare_key(&entry.path);
            if let Some(&idx) = seen_fav_keys.get(&key) {
                if entry.pinned_at > updated_favorites[idx].pinned_at {
                    updated_favorites[idx] = entry;
                }
            } else {
                seen_fav_keys.insert(key, updated_favorites.len());
                updated_favorites.push(entry);
            }
        }
        updated_favorites.sort_by_key(|a| std::cmp::Reverse(a.pinned_at));
        updated_favorites.truncate(MAX_FAVORITE_FILES);
        self.favorite_files = updated_favorites;

        let matching_pos_keys: Vec<String> = self
            .positions
            .keys()
            .filter(|k| matches_old_lexical(k))
            .cloned()
            .collect();
        let mut best_pos: Option<ReadingPosition> = None;
        for key in matching_pos_keys {
            if let Some(pos) = self.positions.remove(&key) {
                match &best_pos {
                    Some(existing) if existing.updated_at >= pos.updated_at => {}
                    _ => best_pos = Some(pos),
                }
            }
        }
        // Always clear any orphaned position at the destination key before inserting `best_pos`.
        if new_canonical_key != old_canonical_key && new_canonical_key != old_raw_key {
            self.positions.remove(&new_canonical_key);
        }
        if let Some(pos) = best_pos {
            self.positions.insert(new_canonical_key.clone(), pos);
        }

        // Migrate bookmarks, evicting any stale orphan at destination.
        let matching_bm_keys: Vec<String> = self
            .bookmarks
            .keys()
            .filter(|k| matches_old_lexical(k))
            .cloned()
            .collect();
        let mut moved_bookmarks: Vec<BookmarkEntry> = Vec::new();
        for key in matching_bm_keys {
            if let Some(list) = self.bookmarks.remove(&key) {
                moved_bookmarks.extend(list);
            }
        }
        if new_canonical_key != old_canonical_key && new_canonical_key != old_raw_key {
            self.bookmarks.remove(&new_canonical_key);
        }
        if !moved_bookmarks.is_empty() {
            let deduped = dedup_and_bound_bookmarks(moved_bookmarks);
            if !deduped.is_empty() {
                self.bookmarks.insert(new_canonical_key.clone(), deduped);
            }
        }

        // Migrate book tags, evicting any stale orphan at destination.
        let matching_tag_keys: Vec<String> = self
            .book_tags
            .keys()
            .filter(|k| matches_old_lexical(k))
            .cloned()
            .collect();
        let mut moved_tags: Vec<String> = Vec::new();
        for key in matching_tag_keys {
            if let Some(tags) = self.book_tags.remove(&key) {
                moved_tags.extend(tags);
            }
        }
        if new_canonical_key != old_canonical_key && new_canonical_key != old_raw_key {
            self.book_tags.remove(&new_canonical_key);
        }
        let cleaned_tags = sanitize_book_tags(&moved_tags);
        if !cleaned_tags.is_empty() {
            self.book_tags
                .insert(new_canonical_key.clone(), cleaned_tags);
        }

        // Migrate custom book metadata, evicting any stale orphan at destination.
        let matching_meta_keys: Vec<String> = self
            .book_metadata
            .keys()
            .filter(|k| matches_old_lexical(k))
            .cloned()
            .collect();
        let mut moved_meta: Option<BookCustomMeta> = None;
        for key in matching_meta_keys {
            if let Some(meta) = self.book_metadata.remove(&key) {
                match moved_meta.as_mut() {
                    Some(existing) => merge_book_custom_meta(existing, meta),
                    None => moved_meta = Some(meta),
                }
            }
        }
        if new_canonical_key != old_canonical_key && new_canonical_key != old_raw_key {
            self.book_metadata.remove(&new_canonical_key);
        }
        if let Some(meta) = moved_meta {
            let cleaned_meta = sanitize_book_custom_meta(meta);
            if !cleaned_meta.is_empty() {
                self.book_metadata
                    .insert(new_canonical_key.clone(), cleaned_meta);
            }
        }

        // Migrate per-document reading time, evicting any stale orphan at destination.
        let matching_stat_keys: Vec<String> = self
            .reading_stats
            .document_seconds
            .keys()
            .filter(|k| matches_old_lexical(k))
            .cloned()
            .collect();
        let mut moved_seconds = 0u64;
        for key in matching_stat_keys {
            if let Some(secs) = self.reading_stats.document_seconds.remove(&key) {
                moved_seconds = moved_seconds.saturating_add(secs);
            }
        }
        if new_canonical_key != old_canonical_key && new_canonical_key != old_raw_key {
            self.reading_stats
                .document_seconds
                .remove(&new_canonical_key);
        }
        if moved_seconds > 0 {
            self.reading_stats
                .document_seconds
                .insert(new_canonical_key.clone(), moved_seconds);
        }

        if self.last_active_file.as_deref().is_some_and(matches_old) {
            self.last_active_file = Some(normalized_new.clone());
        }

        for target in &mut self.opened_targets {
            if target.kind == WorkspaceKind::SingleFile && matches_old(&target.path) {
                target.path = normalized_new.clone();
            }
        }
        let mut deduped: Vec<WorkspaceTarget> = Vec::with_capacity(self.opened_targets.len());
        for target in self.opened_targets.drain(..) {
            let key = path_compare_key(&target.path);
            if !deduped.iter().any(|existing| {
                existing.kind == target.kind && path_compare_key(&existing.path) == key
            }) {
                deduped.push(target);
            }
        }
        self.opened_targets = deduped;

        if let Some(last) = self.last_target.as_mut() {
            if last.kind == WorkspaceKind::SingleFile && matches_old(&last.path) {
                last.path = normalized_new;
            }
        }
    }

    pub fn record_open_file(
        &mut self,
        path: String,
        title: String,
        file_name: String,
        workspace_target: Option<&WorkspaceTarget>,
    ) {
        let now = unix_timestamp_secs();
        let normalized_path = normalize_persisted_path(&path);
        let target_key = path_compare_key(&normalized_path);
        let raw_key = path_compare_key(&path);
        let normalized_root = workspace_target.map(|t| normalize_persisted_path(&t.path));

        self.last_active_file = Some(normalized_path.clone());
        self.recent_files.retain(|entry| {
            let entry_key = path_compare_key(&entry.path);
            entry_key != target_key
                && entry_key != raw_key
                && persisted_path_compare_key(&entry.path) != target_key
        });

        self.recent_files.insert(
            0,
            RecentEntry {
                path: normalized_path.clone(),
                title: title.clone(),
                file_name,
                last_opened_at: now,
                workspace_kind: workspace_target.map(|t| t.kind),
                workspace_root: normalized_root.clone(),
            },
        );
        self.recent_files.truncate(MAX_RECENT_FILES);

        for fav in &mut self.favorite_files {
            let fav_key = path_compare_key(&fav.path);
            if fav_key == target_key
                || fav_key == raw_key
                || persisted_path_compare_key(&fav.path) == target_key
            {
                if !title.trim().is_empty() {
                    fav.title = title.clone();
                }
                if fav.workspace_kind.is_none() {
                    fav.workspace_kind = workspace_target.map(|t| t.kind);
                }
                if fav.workspace_root.is_none() {
                    fav.workspace_root = normalized_root.clone();
                }
            }
        }
    }

    pub fn is_favorite(&self, path: &str) -> bool {
        self.find_favorite(path).is_some()
    }

    pub fn find_favorite(&self, path: &str) -> Option<FavoriteEntry> {
        let canonical_key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        self.favorite_files
            .iter()
            .find(|entry| {
                let entry_key = path_compare_key(&entry.path);
                entry_key == canonical_key
                    || entry_key == raw_key
                    || persisted_path_compare_key(&entry.path) == canonical_key
            })
            .cloned()
    }

    pub fn remove_favorite(&mut self, path: &str) -> bool {
        let canonical_key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        let before = self.favorite_files.len();
        self.favorite_files.retain(|entry| {
            let ek = path_compare_key(&entry.path);
            let eck = persisted_path_compare_key(&entry.path);
            ek != canonical_key && ek != raw_key && eck != canonical_key && eck != raw_key
        });
        self.favorite_files.len() != before
    }

    pub fn toggle_favorite(
        &mut self,
        path: String,
        title: String,
        file_name: String,
        workspace_target: Option<&WorkspaceTarget>,
    ) -> bool {
        if self.remove_favorite(&path) {
            return false;
        }
        let now = unix_timestamp_secs();
        let normalized_path = normalize_persisted_path(&path);
        let normalized_root = workspace_target.map(|t| normalize_persisted_path(&t.path));
        self.favorite_files.insert(
            0,
            FavoriteEntry {
                path: normalized_path,
                title,
                file_name,
                pinned_at: now,
                workspace_kind: workspace_target.map(|t| t.kind),
                workspace_root: normalized_root,
            },
        );
        self.favorite_files.truncate(MAX_FAVORITE_FILES);
        true
    }

    pub fn find_recent(&self, path: &str) -> Option<RecentEntry> {
        let canonical_key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        self.recent_files
            .iter()
            .find(|entry| {
                let entry_key = path_compare_key(&entry.path);
                entry_key == canonical_key
                    || entry_key == raw_key
                    || persisted_path_compare_key(&entry.path) == canonical_key
            })
            .cloned()
    }

    pub fn save_position(&mut self, path: &str, position: ReadingPosition) {
        let mut position = sanitize_reading_position(position);
        if position.updated_at == 0 {
            position.updated_at = unix_timestamp_secs();
        }
        let key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        if raw_key != key {
            self.positions.remove(&raw_key);
        }
        self.positions.insert(key, position);
        self.prune_positions();
    }

    fn prune_positions(&mut self) {
        if self.positions.len() <= MAX_SAVED_POSITIONS {
            return;
        }
        let mut keys_by_age: Vec<(u64, String)> = self
            .positions
            .iter()
            .map(|(k, v)| (v.updated_at, k.clone()))
            .collect();
        keys_by_age.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let excess = self.positions.len() - MAX_SAVED_POSITIONS;
        for (_, key) in keys_by_age.into_iter().take(excess) {
            self.positions.remove(&key);
        }
    }

    pub fn get_position(&self, path: &str) -> Option<ReadingPosition> {
        let canonical_key = persisted_path_compare_key(path);
        self.positions
            .get(&canonical_key)
            .or_else(|| {
                let raw_key = path_compare_key(path);
                if raw_key != canonical_key {
                    self.positions.get(&raw_key)
                } else {
                    None
                }
            })
            .cloned()
    }

    pub fn get_bookmarks(&self, path: &str) -> Vec<BookmarkEntry> {
        let canonical_key = persisted_path_compare_key(path);
        if let Some(list) = self.bookmarks.get(&canonical_key) {
            return list.clone();
        }
        let raw_key = path_compare_key(path);
        if raw_key != canonical_key {
            if let Some(list) = self.bookmarks.get(&raw_key) {
                return list.clone();
            }
        }
        Vec::new()
    }

    pub fn add_bookmark(&mut self, path: &str, entry: BookmarkEntry) -> Vec<BookmarkEntry> {
        let key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        let mut list = self.bookmarks.remove(&key).unwrap_or_default();
        if raw_key != key {
            if let Some(legacy) = self.bookmarks.remove(&raw_key) {
                list.extend(legacy);
            }
        }
        let mut sanitized = sanitize_bookmark_entry(entry);
        if sanitized.created_at == 0 {
            sanitized.created_at = unix_timestamp_secs();
        }
        if sanitized.id.is_empty() {
            sanitized.id = format!("bm-{}-{}", sanitized.created_at, list.len() + 1);
        }
        list.retain(|existing| existing.id != sanitized.id);
        list.push(sanitized);
        let bounded = dedup_and_bound_bookmarks(list);
        self.bookmarks.insert(key, bounded.clone());
        bounded
    }

    pub fn delete_bookmark(&mut self, path: &str, id: &str) -> Vec<BookmarkEntry> {
        let key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        let mut list = self.bookmarks.remove(&key).unwrap_or_default();
        if raw_key != key {
            if let Some(legacy) = self.bookmarks.remove(&raw_key) {
                list.extend(legacy);
            }
        }
        list.retain(|entry| entry.id != id);
        let bounded = dedup_and_bound_bookmarks(list);
        if !bounded.is_empty() {
            self.bookmarks.insert(key, bounded.clone());
        }
        bounded
    }

    pub fn set_book_tags(&mut self, path: &str, tags: &[String]) -> Vec<String> {
        let key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        if raw_key != key {
            self.book_tags.remove(&raw_key);
        }
        let cleaned = sanitize_book_tags(tags);
        if cleaned.is_empty() {
            self.book_tags.remove(&key);
            return Vec::new();
        }
        self.book_tags.insert(key, cleaned.clone());
        cleaned
    }

    pub fn batch_update_book_tags(
        &mut self,
        paths: &[String],
        add_tags: &[String],
        remove_tags: &[String],
    ) -> usize {
        let cleaned_add = sanitize_book_tags(add_tags);
        let remove_keys: std::collections::HashSet<String> = remove_tags
            .iter()
            .flat_map(|raw| sanitize_book_tags(std::slice::from_ref(raw)))
            .map(|tag| tag.to_lowercase())
            .collect();

        let mut seen_paths: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut changed = 0usize;
        for path in paths {
            if path.trim().is_empty() {
                continue;
            }
            let key = persisted_path_compare_key(path);
            if !seen_paths.insert(key.clone()) {
                continue;
            }
            let raw_key = path_compare_key(path);
            let existing = match self.book_tags.get(&key) {
                Some(tags) => tags.clone(),
                None if raw_key != key => self.book_tags.get(&raw_key).cloned().unwrap_or_default(),
                None => Vec::new(),
            };
            let mut merged: Vec<String> = existing.clone();
            merged.extend(cleaned_add.iter().cloned());
            if !remove_keys.is_empty() {
                merged.retain(|tag| !remove_keys.contains(&tag.to_lowercase()));
            }
            let cleaned = sanitize_book_tags(&merged);
            if cleaned == existing {
                continue;
            }
            self.set_book_tags(path, &cleaned);
            changed += 1;
        }
        changed
    }

    pub fn set_book_metadata(
        &mut self,
        path: &str,
        meta: BookCustomMeta,
    ) -> Option<BookCustomMeta> {
        let key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        if raw_key != key {
            self.book_metadata.remove(&raw_key);
        }
        let cleaned = sanitize_book_custom_meta(meta);
        if cleaned.is_empty() {
            self.book_metadata.remove(&key);
            return None;
        }
        self.book_metadata.insert(key, cleaned.clone());
        Some(cleaned)
    }

    // Validate the final batch. Older states above a limit can still be edited or reduced.
    fn validate_library_growth(&self, previous: &Self) -> Result<(), CoreError> {
        for (label, used, before, limit) in [
            (
                "书签",
                self.bookmarks.len(),
                previous.bookmarks.len(),
                MAX_BOOKMARK_DOCS,
            ),
            (
                "标签",
                self.book_tags.len(),
                previous.book_tags.len(),
                MAX_TAGGED_BOOKS,
            ),
            (
                "自定义书目信息",
                self.book_metadata.len(),
                previous.book_metadata.len(),
                MAX_CUSTOM_META_BOOKS,
            ),
        ] {
            if used > limit && used > before {
                return Err(CoreError::Render(format!(
                    "{label}最多可保存 {limit} 本书。本次更改未保存，请先清理不需要的记录。"
                )));
            }
        }
        Ok(())
    }

    pub fn record_reading_time(&mut self, path: &str, date_key: &str, delta_seconds: u64) {
        if delta_seconds == 0 {
            return;
        }
        let clamped = delta_seconds.min(MAX_READING_DELTA_SECONDS);
        self.reading_stats.total_seconds = self.reading_stats.total_seconds.saturating_add(clamped);
        if is_valid_date_key(date_key) {
            let entry = self
                .reading_stats
                .daily_seconds
                .entry(date_key.to_string())
                .or_insert(0);
            *entry = entry.saturating_add(clamped);
        }
        let key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        if raw_key != key {
            if let Some(legacy) = self.reading_stats.document_seconds.remove(&raw_key) {
                let target = self
                    .reading_stats
                    .document_seconds
                    .entry(key.clone())
                    .or_insert(0);
                *target = target.saturating_add(legacy);
            }
        }
        let doc_entry = self.reading_stats.document_seconds.entry(key).or_insert(0);
        *doc_entry = doc_entry.saturating_add(clamped);
        self.prune_reading_stats();
    }

    fn prune_reading_stats(&mut self) {
        while self.reading_stats.daily_seconds.len() > MAX_READING_STATS_DAYS {
            let oldest_key = self.reading_stats.daily_seconds.keys().next().cloned();
            if let Some(key) = oldest_key {
                self.reading_stats.daily_seconds.remove(&key);
            } else {
                break;
            }
        }
        if self.reading_stats.document_seconds.len() > MAX_READING_STATS_DOCS {
            let mut by_secs: Vec<(u64, String)> = self
                .reading_stats
                .document_seconds
                .iter()
                .map(|(k, &v)| (v, k.clone()))
                .collect();
            by_secs.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            let excess = self.reading_stats.document_seconds.len() - MAX_READING_STATS_DOCS;
            for (_, key) in by_secs.into_iter().take(excess) {
                self.reading_stats.document_seconds.remove(&key);
            }
        }
    }

    pub fn migrate_and_deduplicate(&mut self) {
        self.preferences = std::mem::take(&mut self.preferences).sanitized();
        self.dictionary_path = sanitize_dictionary_path(self.dictionary_path.take());

        if let Some(target) = self.last_target.as_mut() {
            target.path = normalize_display_path(Path::new(&target.path));
        }
        if let Some(active) = self.last_active_file.as_mut() {
            *active = normalize_persisted_path(active);
        }

        for target in &mut self.opened_targets {
            // Keep the authorized name. Re-resolving a changed parent here could
            // silently point a previously offline entry at a different root.
            target.path = normalize_display_path(Path::new(&target.path));
        }
        if self.opened_targets.is_empty() {
            if let Some(last) = self.last_target.clone() {
                self.opened_targets.push(last);
            }
        }
        let mut deduped_targets: Vec<WorkspaceTarget> =
            Vec::with_capacity(self.opened_targets.len());
        let mut seen_targets = HashSet::new();
        for target in self.opened_targets.drain(..) {
            if seen_targets.insert((
                target.kind == WorkspaceKind::Folder,
                path_compare_key(&target.path),
            )) {
                deduped_targets.push(target);
            }
        }
        // Old catalogs may contain both a folder and an explicit child.
        // Scan each overlapping root at most once, retaining unseen children.
        let mut visible = HashSet::new();
        for folder in deduped_targets
            .iter()
            .filter(|t| t.kind == WorkspaceKind::Folder)
        {
            let root = Path::new(&folder.path);
            if deduped_targets.iter().any(|t| {
                t.kind == WorkspaceKind::SingleFile && path_is_within(Path::new(&t.path), root)
            }) {
                if let Some(snapshot) = scanned_folder(root) {
                    visible.extend(snapshot.visible_file_keys());
                }
            }
        }
        deduped_targets.retain(|t| {
            t.kind != WorkspaceKind::SingleFile || !visible.contains(&path_compare_key(&t.path))
        });
        self.opened_targets = deduped_targets;

        let mut merged_recent: Vec<RecentEntry> = Vec::with_capacity(self.recent_files.len());
        let mut recent_index: HashMap<String, usize> = HashMap::new();

        for mut entry in self.recent_files.drain(..) {
            entry.path = normalize_persisted_path(&entry.path);
            entry.workspace_root = entry
                .workspace_root
                .take()
                .map(|root| normalize_persisted_path(&root));

            let key = path_compare_key(&entry.path);
            if let Some(&idx) = recent_index.get(&key) {
                let existing = &mut merged_recent[idx];
                if entry.last_opened_at > existing.last_opened_at {
                    if entry.workspace_kind.is_none() {
                        entry.workspace_kind = existing.workspace_kind;
                    }
                    if entry.workspace_root.is_none() {
                        entry.workspace_root = existing.workspace_root.clone();
                    }
                    *existing = entry;
                } else {
                    if existing.workspace_kind.is_none() {
                        existing.workspace_kind = entry.workspace_kind;
                    }
                    if existing.workspace_root.is_none() {
                        existing.workspace_root = entry.workspace_root;
                    }
                }
            } else {
                recent_index.insert(key, merged_recent.len());
                merged_recent.push(entry);
            }
        }

        merged_recent.sort_by_key(|a| std::cmp::Reverse(a.last_opened_at));
        merged_recent.truncate(MAX_RECENT_FILES);
        self.recent_files = merged_recent;

        let mut merged_favorites: Vec<FavoriteEntry> =
            Vec::with_capacity(self.favorite_files.len());
        let mut fav_index: HashMap<String, usize> = HashMap::new();
        for mut entry in self.favorite_files.drain(..) {
            entry.path = normalize_persisted_path(&entry.path);
            entry.workspace_root = entry
                .workspace_root
                .take()
                .map(|root| normalize_persisted_path(&root));

            let key = path_compare_key(&entry.path);
            if let Some(&idx) = fav_index.get(&key) {
                let existing = &mut merged_favorites[idx];
                if entry.pinned_at > existing.pinned_at {
                    if entry.workspace_kind.is_none() {
                        entry.workspace_kind = existing.workspace_kind;
                    }
                    if entry.workspace_root.is_none() {
                        entry.workspace_root = existing.workspace_root.clone();
                    }
                    *existing = entry;
                } else {
                    if existing.workspace_kind.is_none() {
                        existing.workspace_kind = entry.workspace_kind;
                    }
                    if existing.workspace_root.is_none() {
                        existing.workspace_root = entry.workspace_root;
                    }
                }
            } else {
                fav_index.insert(key, merged_favorites.len());
                merged_favorites.push(entry);
            }
        }
        merged_favorites.sort_by_key(|a| std::cmp::Reverse(a.pinned_at));
        merged_favorites.truncate(MAX_FAVORITE_FILES);
        self.favorite_files = merged_favorites;

        let mut merged_positions: HashMap<String, ReadingPosition> =
            HashMap::with_capacity(self.positions.len());
        for (raw_key, raw_pos) in self.positions.drain() {
            let pos = sanitize_reading_position(raw_pos);
            let normalized_key = persisted_path_compare_key(&raw_key);
            match merged_positions.get_mut(&normalized_key) {
                Some(existing) if pos.updated_at > existing.updated_at => {
                    *existing = pos;
                }
                Some(_) => {}
                None => {
                    merged_positions.insert(normalized_key, pos);
                }
            }
        }
        self.window_preferences = self.window_preferences.clone().sanitized();
        self.saved_window_bounds = self
            .saved_window_bounds
            .clone()
            .map(SavedWindowBounds::sanitized);
        self.positions = merged_positions;
        self.prune_positions();

        let mut merged_bookmarks: HashMap<String, Vec<BookmarkEntry>> =
            HashMap::with_capacity(self.bookmarks.len());
        for (raw_key, entries) in self.bookmarks.drain() {
            let normalized_key = persisted_path_compare_key(&raw_key);
            let slot = merged_bookmarks.entry(normalized_key).or_default();
            slot.extend(entries);
        }
        self.bookmarks = merged_bookmarks
            .into_iter()
            .filter_map(|(k, entries)| {
                let cleaned = dedup_and_bound_bookmarks(entries);
                (!cleaned.is_empty()).then_some((k, cleaned))
            })
            .collect();

        let mut merged_tags: HashMap<String, Vec<String>> =
            HashMap::with_capacity(self.book_tags.len());
        for (raw_key, tags) in self.book_tags.drain() {
            let normalized_key = persisted_path_compare_key(&raw_key);
            let slot = merged_tags.entry(normalized_key).or_default();
            slot.extend(tags);
        }
        self.book_tags = merged_tags
            .into_iter()
            .filter_map(|(k, tags)| {
                let cleaned = sanitize_book_tags(&tags);
                (!cleaned.is_empty()).then_some((k, cleaned))
            })
            .collect();

        let mut merged_meta: HashMap<String, BookCustomMeta> =
            HashMap::with_capacity(self.book_metadata.len());
        for (raw_key, meta) in self.book_metadata.drain() {
            let normalized_key = persisted_path_compare_key(&raw_key);
            let cleaned = sanitize_book_custom_meta(meta);
            if cleaned.is_empty() {
                continue;
            }
            match merged_meta.get_mut(&normalized_key) {
                Some(existing) => merge_book_custom_meta(existing, cleaned),
                None => {
                    merged_meta.insert(normalized_key, cleaned);
                }
            }
        }
        self.book_metadata = merged_meta;

        let mut merged_daily: BTreeMap<String, u64> = BTreeMap::new();
        for (day, secs) in std::mem::take(&mut self.reading_stats.daily_seconds) {
            if is_valid_date_key(&day) && secs > 0 {
                let entry = merged_daily.entry(day).or_insert(0);
                *entry = entry.saturating_add(secs);
            }
        }
        let mut merged_doc_secs: HashMap<String, u64> = HashMap::new();
        for (raw_key, secs) in std::mem::take(&mut self.reading_stats.document_seconds) {
            if secs > 0 {
                let normalized_key = persisted_path_compare_key(&raw_key);
                let entry = merged_doc_secs.entry(normalized_key).or_insert(0);
                *entry = entry.saturating_add(secs);
            }
        }
        self.reading_stats.daily_seconds = merged_daily;
        self.reading_stats.document_seconds = merged_doc_secs;
        self.prune_reading_stats();
    }
}

fn sanitize_bookmark_entry(mut entry: BookmarkEntry) -> BookmarkEntry {
    entry.id = entry
        .id
        .chars()
        .filter(|ch| !ch.is_control() && !ch.is_whitespace())
        .take(64)
        .collect();
    let cleaned_label: String = entry.label.chars().filter(|ch| !ch.is_control()).collect();
    let trimmed_label = cleaned_label.trim();
    entry.label = if trimmed_label.is_empty() {
        "书签".to_string()
    } else {
        trimmed_label
            .chars()
            .take(MAX_BOOKMARK_LABEL_CHARS)
            .collect()
    };
    entry.scroll_top = if entry.scroll_top.is_finite() {
        entry.scroll_top.max(0.0)
    } else {
        0.0
    };
    entry.scroll_ratio = if entry.scroll_ratio.is_finite() {
        entry.scroll_ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    entry.page_number = entry.page_number.map(|p| p.max(1));
    entry.page_offset_ratio = entry
        .page_offset_ratio
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, 1.0));
    entry.heading_id = entry.heading_id.and_then(|raw| {
        let cleaned: String = raw.chars().filter(|ch| !ch.is_control()).collect();
        let trimmed = cleaned.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.chars().take(256).collect())
        }
    });
    entry
}

fn dedup_and_bound_bookmarks(entries: Vec<BookmarkEntry>) -> Vec<BookmarkEntry> {
    let mut by_id: HashMap<String, BookmarkEntry> = HashMap::new();
    for raw in entries {
        let mut bm = sanitize_bookmark_entry(raw);
        if bm.id.is_empty() {
            bm.id = format!("bm-{}-{}", bm.created_at, by_id.len() + 1);
        }
        match by_id.get(&bm.id) {
            Some(existing) if existing.created_at >= bm.created_at => {}
            _ => {
                by_id.insert(bm.id.clone(), bm);
            }
        }
    }
    let mut list: Vec<BookmarkEntry> = by_id.into_values().collect();
    list.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    list.truncate(MAX_BOOKMARKS_PER_DOC);
    list
}

fn sanitize_meta_field(raw: Option<String>, max_chars: usize) -> Option<String> {
    let raw = raw?;
    let cleaned: String = raw.chars().filter(|ch| !ch.is_control()).collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }
    let truncated: String = trimmed.chars().take(max_chars).collect();
    let truncated = truncated.trim();
    if truncated.is_empty() {
        None
    } else {
        Some(truncated.to_string())
    }
}

fn sanitize_book_custom_meta(meta: BookCustomMeta) -> BookCustomMeta {
    BookCustomMeta {
        title: sanitize_meta_field(meta.title, MAX_CUSTOM_META_TITLE_CHARS),
        author: sanitize_meta_field(meta.author, MAX_CUSTOM_META_AUTHOR_CHARS),
        description: sanitize_meta_field(meta.description, MAX_CUSTOM_META_DESC_CHARS),
    }
}

fn merge_book_custom_meta(dst: &mut BookCustomMeta, incoming: BookCustomMeta) {
    if dst.title.is_none() {
        dst.title = incoming.title;
    }
    if dst.author.is_none() {
        dst.author = incoming.author;
    }
    if dst.description.is_none() {
        dst.description = incoming.description;
    }
}

fn sanitize_book_tags(tags: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for raw in tags {
        let mut collapsed = String::new();
        let mut prev_ws = false;
        let mut count = 0usize;
        for ch in raw.chars() {
            if ch.is_whitespace() {
                if !collapsed.is_empty() && !prev_ws {
                    prev_ws = true;
                }
                continue;
            }
            if ch.is_control() {
                continue;
            }
            if prev_ws {
                if count + 1 > MAX_TAG_CHARS {
                    break;
                }
                collapsed.push(' ');
                count += 1;
                prev_ws = false;
            }
            if count >= MAX_TAG_CHARS {
                break;
            }
            collapsed.push(ch);
            count += 1;
        }
        let trimmed = collapsed.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = trimmed.to_lowercase();
        if seen.insert(key) {
            out.push(trimmed.to_string());
            if out.len() >= MAX_TAGS_PER_BOOK {
                break;
            }
        }
    }
    out
}

fn is_valid_date_key(date_key: &str) -> bool {
    let bytes = date_key.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let Ok(year) = date_key[0..4].parse::<u32>() else {
        return false;
    };
    let Ok(month) = date_key[5..7].parse::<u32>() else {
        return false;
    };
    let Ok(day) = date_key[8..10].parse::<u32>() else {
        return false;
    };
    (2000..=2100).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day)
}

fn sanitize_reading_position(mut position: ReadingPosition) -> ReadingPosition {
    position.scroll_top = if position.scroll_top.is_finite() {
        position.scroll_top.max(0.0)
    } else {
        0.0
    };
    position.scroll_ratio = if position.scroll_ratio.is_finite() {
        position.scroll_ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    position.section_total = position
        .section_total
        .filter(|&total| total > 1 && position.section_index.is_some_and(|idx| idx < total));
    position.page_offset_ratio = position
        .page_offset_ratio
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, 1.0));
    position.active_heading_id = position.active_heading_id.and_then(|raw| {
        let cleaned: String = raw.chars().filter(|ch| !ch.is_control()).collect();
        let trimmed = cleaned.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.chars().take(256).collect())
        }
    });
    position
}

// An unavailable or redirected parent cannot prove that a child is on the shelf.
fn scanned_folder(root: &Path) -> Option<crate::WorkspaceSnapshot> {
    if !root.is_absolute()
        || is_unc_path(root)
        || root
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return None;
    }
    for ancestor in root.ancestors() {
        if crate::workspace::is_reparse_or_symlink(&fs::symlink_metadata(ancestor).ok()?) {
            return None;
        }
    }
    crate::open_target(root)
        .ok()
        .filter(|ws| ws.kind == WorkspaceKind::Folder)
}

fn normalize_persisted_path(raw: &str) -> String {
    let stripped = normalize_display_path(Path::new(raw));
    let candidate = Path::new(&stripped);
    if is_unc_path(candidate) {
        return stripped;
    }
    if candidate.exists() {
        return normalize_display_path(&canonical_display_path(candidate));
    }
    // File may have been deleted or renamed: canonicalize the nearest existing ancestor
    // and re-append the non-existent tail so symlinks/junctions/8.3 paths still match.
    let mut missing_tail: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = candidate;
    loop {
        if cur.exists() {
            let mut resolved = canonical_display_path(cur);
            for part in missing_tail.into_iter().rev() {
                resolved.push(part);
            }
            return normalize_display_path(&resolved);
        }
        let Some(name) = cur.file_name() else {
            return stripped;
        };
        missing_tail.push(name.to_os_string());
        match cur.parent() {
            Some(parent) if !parent.as_os_str().is_empty() && parent != cur => cur = parent,
            _ => return stripped,
        }
    }
}

fn persisted_path_compare_key(path: &str) -> String {
    path_compare_key(&normalize_persisted_path(path))
}

/// Normalize a persisted dictionary path and drop empty/whitespace-only or UNC/device values,
/// matching the invariants enforced by `set_dictionary_path`.
fn sanitize_dictionary_path(path: Option<String>) -> Option<String> {
    let raw = path?;
    let trimmed = raw.trim();
    let raw_path = Path::new(trimmed);
    if trimmed.is_empty() || !raw_path.is_absolute() || is_unc_path(raw_path) {
        return None;
    }
    let normalized = normalize_persisted_path(trimmed);
    let norm_path = Path::new(&normalized);
    if normalized.trim().is_empty() || !norm_path.is_absolute() || is_unc_path(norm_path) {
        return None;
    }
    Some(normalized)
}

/// File-backed store managing theme, preferences, recent files, and per-file reading positions.
#[derive(Debug)]
pub struct StateStore {
    state_file: PathBuf,
    state: PersistedState,
    read_only_reason: Option<String>,
}

const MAX_STATE_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_LEGACY_STATE_BYTES: u64 = 2 * MAX_STATE_FILE_BYTES;

impl StateStore {
    /// Load persisted state from `state_file`, falling back to defaults if missing or invalid.
    pub fn load(state_file: PathBuf) -> Self {
        Self::load_with_backup(state_file, backup_corrupt_state_file)
    }

    fn load_with_backup<F>(state_file: PathBuf, backup_fn: F) -> Self
    where
        F: FnOnce(&Path, &[u8]) -> Result<PathBuf, std::io::Error>,
    {
        let mut read_only_reason = None;
        let oversize_err = match fs::metadata(&state_file) {
            Ok(meta) if meta.len() > MAX_STATE_FILE_BYTES => Some(meta.len()),
            _ => None,
        };
        let mut state = if let Some(size_bytes) = oversize_err {
            // Some older versions wrote pretty-printed files above the normal
            // cap. Recover a bounded, read-only snapshot without rewriting them.
            let recovered = if size_bytes <= MAX_LEGACY_STATE_BYTES {
                fs::symlink_metadata(&state_file)
                    .ok()
                    .filter(|meta| !crate::workspace::is_reparse_or_symlink(meta) && meta.is_file())
                    .and_then(|_| fs::File::open(&state_file).ok())
                    .and_then(|file| {
                        crate::workspace::read_file_bounded_from_file(
                            file,
                            &state_file,
                            MAX_LEGACY_STATE_BYTES,
                        )
                        .ok()
                    })
                    .and_then(|raw| serde_json::from_slice::<PersistedState>(&raw).ok())
            } else {
                None
            };
            let status = if recovered.is_some() {
                "已按只读方式载入，无法保存更改"
            } else {
                "无法载入，已保留原件并禁用写入"
            };
            read_only_reason = Some(format!(
                "状态文件超过 16 MiB，{status}。请先备份原文件：{}",
                state_file.display()
            ));
            recovered.unwrap_or_default()
        } else {
            match fs::read_to_string(&state_file) {
                Ok(raw) => match serde_json::from_str::<PersistedState>(&raw) {
                    Ok(parsed) => parsed,
                    Err(err) => {
                        eprintln!(
                            "Failed to parse state file {}: {err}; backing up corrupt copy.",
                            state_file.display()
                        );
                        match backup_fn(&state_file, raw.as_bytes()) {
                            Ok(backup_path) => {
                                eprintln!(
                                    "Backed up corrupt state file {} to {}.",
                                    state_file.display(),
                                    backup_path.display()
                                );
                            }
                            Err(backup_err) => {
                                eprintln!(
                                    "Failed to back up corrupt state file {}: {backup_err}",
                                    state_file.display()
                                );
                                read_only_reason = Some(format!(
                                    "Failed to back up corrupt state file {} ({backup_err}); refusing to overwrite.",
                                    state_file.display()
                                ));
                            }
                        }
                        PersistedState::default()
                    }
                },
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => PersistedState::default(),
                Err(err) => {
                    eprintln!(
                        "Failed to read state file {}: {err}; refusing to overwrite existing state.",
                        state_file.display()
                    );
                    read_only_reason = Some(format!(
                        "Failed to read state file {} ({err}); refusing to overwrite existing state.",
                        state_file.display()
                    ));
                    PersistedState::default()
                }
            }
        };
        // Refuse to silently rewrite an oversized catalog. Bound work before
        // migration so an invalid file cannot trigger unbounded folder scans.
        if let Err(reason) = state.shelf_usage().validate() {
            read_only_reason.get_or_insert_with(|| {
                format!("书架超出当前版本的容量，已保留原状态文件并以只读方式载入。{reason}")
            });
            let mut usage = ShelfUsage::default();
            state.opened_targets.retain(|t| match t.kind {
                WorkspaceKind::Folder => {
                    usage.folders += 1;
                    usage.folders <= MAX_OPENED_WORKSPACES
                }
                WorkspaceKind::SingleFile => {
                    usage.files += 1;
                    usage.files <= MAX_SHELF_FILES
                }
            });
        }
        state.migrate_and_deduplicate();

        Self {
            state_file,
            state,
            read_only_reason,
        }
    }

    pub fn read_only_reason(&self) -> Option<&str> {
        self.read_only_reason.as_deref()
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only_reason.is_some()
    }

    fn ensure_writable(&self) -> Result<(), CoreError> {
        if let Some(reason) = &self.read_only_reason {
            return Err(CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                reason.clone(),
            )));
        }
        Ok(())
    }

    pub fn state(&self) -> &PersistedState {
        &self.state
    }

    pub fn set_theme(&mut self, theme: ThemeMode) {
        self.state.set_theme(theme);
    }

    pub fn set_preferences(&mut self, preferences: ReaderPreferences) {
        self.state.set_preferences(preferences);
    }

    pub fn set_close_behavior(&mut self, behavior: CloseBehavior) {
        self.state.set_close_behavior(behavior);
    }

    pub fn set_raw_html_policy(&mut self, policy: RawHtmlPolicy) {
        self.state.set_raw_html_policy(policy);
    }

    pub fn set_annotation_storage(&mut self, mode: AnnotationStorageMode) {
        self.state.set_annotation_storage(mode);
    }

    pub fn set_dictionary_path(&mut self, path: Option<String>) -> Option<String> {
        self.state.set_dictionary_path(path);
        self.state.dictionary_path.clone()
    }

    pub fn record_open_target(&mut self, target: WorkspaceTarget) {
        self.state.record_open_target(target);
    }

    pub fn remove_opened_target(&mut self, root_path: &str) -> bool {
        self.state.remove_opened_target(root_path)
    }

    pub fn remove_recent_file(&mut self, path: &str) -> bool {
        self.state.remove_recent_file(path)
    }

    pub fn clear_recent_files(&mut self) -> usize {
        self.state.clear_recent_files()
    }

    pub fn clear_position(&mut self, path: &str) -> bool {
        self.state.clear_position(path)
    }

    pub fn remove_single_file_library_item(&mut self, path: &str) {
        self.state.remove_single_file_library_item(path);
    }

    pub fn clear_library_records(&mut self) {
        self.state.clear_library_records();
    }

    pub fn record_open_file(
        &mut self,
        path: String,
        title: String,
        file_name: String,
        workspace_target: Option<&WorkspaceTarget>,
    ) {
        self.state
            .record_open_file(path, title, file_name, workspace_target);
    }

    pub fn find_recent(&self, path: &str) -> Option<RecentEntry> {
        self.state.find_recent(path)
    }

    pub fn find_favorite(&self, path: &str) -> Option<FavoriteEntry> {
        self.state.find_favorite(path)
    }

    pub fn is_favorite(&self, path: &str) -> bool {
        self.state.is_favorite(path)
    }

    pub fn toggle_favorite(
        &mut self,
        path: String,
        title: String,
        file_name: String,
        workspace_target: Option<&WorkspaceTarget>,
    ) -> bool {
        self.state
            .toggle_favorite(path, title, file_name, workspace_target)
    }

    pub fn remove_favorite(&mut self, path: &str) -> bool {
        self.state.remove_favorite(path)
    }

    pub fn save_position(&mut self, path: &str, position: ReadingPosition) {
        self.state.save_position(path, position);
    }

    pub fn get_position(&self, path: &str) -> Option<ReadingPosition> {
        self.state.get_position(path)
    }

    pub fn get_bookmarks(&self, path: &str) -> Vec<BookmarkEntry> {
        self.state.get_bookmarks(path)
    }

    /// Transactionally mutate a cloned state snapshot, persist to disk atomically, and commit in-memory only on success.
    pub fn update_and_save<F>(&mut self, mutate: F) -> Result<(), CoreError>
    where
        F: FnOnce(&mut PersistedState),
    {
        self.commit_update(mutate, true)
    }

    /// Transactionally mutate a cloned state snapshot and replace the state file atomically without forcing `sync_all`.
    pub fn update_and_save_relaxed<F>(&mut self, mutate: F) -> Result<(), CoreError>
    where
        F: FnOnce(&mut PersistedState),
    {
        self.commit_update(mutate, false)
    }

    fn commit_update(
        &mut self,
        mutate: impl FnOnce(&mut PersistedState),
        sync_disk: bool,
    ) -> Result<(), CoreError> {
        self.ensure_writable()?;
        let mut candidate = self.state.clone();
        mutate(&mut candidate);
        candidate.validate_library_growth(&self.state)?;
        Self::write_state_file(&self.state_file, &candidate, sync_disk)?;
        self.state = candidate;
        Ok(())
    }

    /// Persist current in-memory state to disk using `NamedTempFile::persist`.
    pub fn save(&self) -> Result<(), CoreError> {
        self.ensure_writable()?;
        Self::write_state_file(&self.state_file, &self.state, true)
    }

    fn write_state_file(
        state_file: &Path,
        state: &PersistedState,
        sync_disk: bool,
    ) -> Result<(), CoreError> {
        state.shelf_usage().validate().map_err(CoreError::Render)?;
        let parent = state_file
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        fs::create_dir_all(&parent)?;

        let mut payload = serde_json::to_string_pretty(state)?;
        if payload.len() as u64 > MAX_STATE_FILE_BYTES {
            payload = serde_json::to_string(state)?;
            if payload.len() as u64 > MAX_STATE_FILE_BYTES {
                return Err(CoreError::FileTooLarge {
                    path: normalize_display_path(state_file),
                    size_bytes: payload.len() as u64,
                    limit_bytes: MAX_STATE_FILE_BYTES,
                });
            }
        }
        let mut tmp = NamedTempFile::new_in(&parent)?;
        tmp.write_all(payload.as_bytes())?;
        if sync_disk {
            tmp.as_file().sync_all()?;
        }
        tmp.persist(state_file)
            .map_err(|err| CoreError::Io(err.error))?;
        #[cfg(unix)]
        if sync_disk {
            if let Ok(dir) = fs::File::open(&parent) {
                let _ = dir.sync_all();
            }
        }
        Ok(())
    }
}

fn backup_corrupt_state_file(state_file: &Path, raw: &[u8]) -> Result<PathBuf, std::io::Error> {
    let mut base = state_file.as_os_str().to_os_string();
    base.push(".corrupt");
    let base = PathBuf::from(base);
    let base_display = base.display().to_string();

    let mut candidates = vec![base];
    let timestamp = unix_timestamp_secs();
    candidates.push(PathBuf::from(format!("{base_display}.{timestamp}")));
    for n in 1..=100 {
        candidates.push(PathBuf::from(format!("{base_display}.{timestamp}.{n}")));
    }

    for candidate in candidates {
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(mut file) => {
                if let Err(err) = file.write_all(raw).and_then(|()| file.sync_all()) {
                    let _ = fs::remove_file(&candidate);
                    return Err(err);
                }
                return Ok(candidate);
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }

    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "Unable to allocate unique corrupt state backup path",
    ))
}

fn unix_timestamp_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn persists_theme_preferences_recent_files_and_reading_positions() {
        let temp = TempDir::new().expect("tempdir");
        let state_path = temp.path().join("reader-state.json");

        let target = WorkspaceTarget {
            kind: WorkspaceKind::Folder,
            path: r"C:\Docs".to_string(),
        };

        let mut store = StateStore::load(state_path.clone());
        store
            .update_and_save(|s| {
                s.set_theme(ThemeMode::Sepia);
                s.set_preferences(ReaderPreferences {
                    font_size: 40,
                    line_height: 3.0,
                    content_width: 300,
                    ..ReaderPreferences::default()
                });
                s.record_open_target(target.clone());
                s.record_open_file(
                    r"C:\Docs\Intro.md".to_string(),
                    "Intro".to_string(),
                    "Intro.md".to_string(),
                    Some(&target),
                );
                s.save_position(
                    r"C:\Docs\Intro.md",
                    ReadingPosition {
                        section_total: None,
                        scroll_top: 420.5,
                        scroll_ratio: 1.4,
                        active_heading_id: Some("intro".to_string()),
                        section_index: Some(2),
                        page_offset_ratio: None,
                        updated_at: 100,
                    },
                );
            })
            .expect("save succeeds");

        let reloaded = StateStore::load(state_path);
        assert_eq!(reloaded.state().theme, ThemeMode::Sepia);
        assert_eq!(reloaded.state().preferences.font_size, 24);
        assert!((reloaded.state().preferences.line_height - 2.2).abs() < f64::EPSILON);
        assert_eq!(reloaded.state().preferences.content_width, 640);
        assert_eq!(reloaded.state().recent_files.len(), 1);
        assert_eq!(
            reloaded.state().recent_files[0].workspace_kind,
            Some(WorkspaceKind::Folder)
        );
        assert_eq!(
            reloaded.state().recent_files[0].workspace_root.as_deref(),
            Some(r"C:\Docs")
        );

        #[cfg(windows)]
        let lookup_key = "c:/docs/intro.md";
        #[cfg(not(windows))]
        let lookup_key = r"C:\Docs\Intro.md";
        let pos = reloaded.get_position(lookup_key).expect("position exists");
        assert!((pos.scroll_top - 420.5).abs() < f64::EPSILON);
        assert!((pos.scroll_ratio - 1.0).abs() < f64::EPSILON);
        assert_eq!(pos.active_heading_id.as_deref(), Some("intro"));
        assert_eq!(pos.section_index, Some(2));
    }

    #[test]
    fn loads_legacy_state_without_preferences_field() {
        let temp = TempDir::new().expect("tempdir");
        let state_path = temp.path().join("legacy.json");
        fs::write(
            &state_path,
            r#"{"version":1,"theme":"dark","lastTarget":null,"lastActiveFile":null,"recentFiles":[],"positions":{}}"#,
        )
        .unwrap();

        let store = StateStore::load(state_path);
        assert_eq!(store.state().theme, ThemeMode::Dark);
        assert_eq!(store.state().preferences, ReaderPreferences::default());
        assert_eq!(store.state().close_behavior, CloseBehavior::Ask);
        assert_eq!(store.state().raw_html_policy, RawHtmlPolicy::Omit);
    }

    #[test]
    #[allow(clippy::permissions_set_readonly_false)]
    fn rolls_back_in_memory_and_preserves_disk_when_atomic_replace_fails() {
        let temp = TempDir::new().expect("tempdir");
        let state_path = temp.path().join("reader-state.json");

        let mut store = StateStore::load(state_path.clone());
        store
            .update_and_save(|s| {
                s.set_theme(ThemeMode::Dark);
            })
            .expect("initial save succeeds");

        let original_bytes = fs::read_to_string(&state_path).unwrap();

        // Make target read-only so `persist` fails without deleting the original file first.
        let mut perms = fs::metadata(&state_path).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&state_path, perms).unwrap();

        let err = store
            .update_and_save(|s| {
                s.set_theme(ThemeMode::Light);
                s.set_preferences(ReaderPreferences {
                    font_size: 20,
                    line_height: 2.0,
                    content_width: 960,
                    ..ReaderPreferences::default()
                });
            })
            .expect_err("persist to read-only target must fail");
        assert!(matches!(err, CoreError::Io(_)));
        assert_eq!(store.state().theme, ThemeMode::Dark);
        assert_eq!(store.state().preferences, ReaderPreferences::default());

        // Restore writable permission so TempDir cleans up cleanly.
        let mut restore_perms = fs::metadata(&state_path).unwrap().permissions();
        restore_perms.set_readonly(false);
        fs::set_permissions(&state_path, restore_perms).unwrap();

        let after_bytes = fs::read_to_string(&state_path).unwrap();
        assert_eq!(after_bytes, original_bytes);
    }

    #[test]
    fn falls_back_cleanly_when_state_file_is_corrupted() {
        let temp = TempDir::new().expect("tempdir");
        let state_path = temp.path().join("broken.json");
        fs::write(&state_path, "{ not valid json").unwrap();

        let store = StateStore::load(state_path);
        assert_eq!(store.state().theme, ThemeMode::System);
        assert!(store.state().recent_files.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn deduplicates_legacy_recent_files_and_positions_with_verbatim_and_mixed_slashes() {
        let temp = TempDir::new().expect("tempdir");
        let state_path = temp.path().join("legacy-duplicates.json");

        let legacy = PersistedState {
            version: 1,
            theme: ThemeMode::Sepia,
            preferences: ReaderPreferences::default(),
            window_preferences: WindowPreferences::default(),
            close_behavior: CloseBehavior::Ask,
            raw_html_policy: RawHtmlPolicy::Omit,
            annotation_storage: AnnotationStorageMode::AppData,
            auto_check_updates: true,
            remember_window_bounds: true,
            saved_window_bounds: None,
            opened_targets: Vec::new(),
            last_target: Some(WorkspaceTarget {
                kind: WorkspaceKind::Folder,
                path: r"\\?\C:\Docs\".to_string(),
            }),
            last_active_file: Some(r"\\?\C:\Docs\Guide.md".to_string()),
            favorite_files: Vec::new(),
            recent_files: vec![
                RecentEntry {
                    path: r"\\?\C:\Docs\Guide.md".to_string(),
                    title: "Old Guide".to_string(),
                    file_name: "Guide.md".to_string(),
                    last_opened_at: 100,
                    workspace_kind: Some(WorkspaceKind::Folder),
                    workspace_root: Some(r"\\?\C:\Docs".to_string()),
                },
                RecentEntry {
                    path: "c:/docs/guide.md".to_string(),
                    title: "Latest Guide".to_string(),
                    file_name: "Guide.md".to_string(),
                    last_opened_at: 250,
                    workspace_kind: None,
                    workspace_root: None,
                },
            ],
            positions: HashMap::from([
                (
                    r"\\?\c:\docs\guide.md".to_string(),
                    ReadingPosition {
                        section_total: None,
                        scroll_top: 120.0,
                        scroll_ratio: 0.25,
                        active_heading_id: Some("old".to_string()),
                        section_index: None,
                        page_offset_ratio: None,
                        updated_at: 100,
                    },
                ),
                (
                    "c:/docs/guide.md".to_string(),
                    ReadingPosition {
                        section_total: None,
                        scroll_top: 640.0,
                        scroll_ratio: 0.8,
                        active_heading_id: Some("latest".to_string()),
                        section_index: None,
                        page_offset_ratio: None,
                        updated_at: 300,
                    },
                ),
            ]),
            ..PersistedState::default()
        };

        fs::write(&state_path, serde_json::to_string(&legacy).unwrap()).unwrap();

        let store = StateStore::load(state_path);
        assert_eq!(store.state().recent_files.len(), 1);
        let entry = &store.state().recent_files[0];
        assert_eq!(entry.title, "Latest Guide");
        assert_eq!(entry.last_opened_at, 250);
        assert_eq!(entry.workspace_kind, Some(WorkspaceKind::Folder));
        assert_eq!(entry.workspace_root.as_deref(), Some(r"C:\Docs"));
        assert_eq!(
            store.state().last_active_file.as_deref(),
            Some(r"C:\Docs\Guide.md")
        );

        let pos = store
            .get_position(r"C:\Docs\Guide.md")
            .expect("merged position");
        assert_eq!(pos.active_heading_id.as_deref(), Some("latest"));
        assert!((pos.scroll_top - 640.0).abs() < f64::EPSILON);
    }

    #[test]
    fn canonicalizes_and_merges_existing_alias_recent_paths_on_load() {
        let temp = TempDir::new().expect("tempdir");
        let docs_dir = temp.path().join("docs");
        let sub_dir = docs_dir.join("sub");
        fs::create_dir_all(&sub_dir).unwrap();
        let note = docs_dir.join("note.md");
        fs::write(&note, "# Note\n").unwrap();

        let canonical_note = normalize_display_path(&canonical_display_path(&note));
        let alias_note = sub_dir
            .join("..")
            .join("note.md")
            .to_string_lossy()
            .into_owned();

        let state_path = temp.path().join("alias-state.json");
        let legacy = PersistedState {
            version: 1,
            theme: ThemeMode::System,
            preferences: ReaderPreferences::default(),
            window_preferences: WindowPreferences::default(),
            close_behavior: CloseBehavior::Ask,
            raw_html_policy: RawHtmlPolicy::Omit,
            annotation_storage: AnnotationStorageMode::AppData,
            auto_check_updates: true,
            remember_window_bounds: true,
            saved_window_bounds: None,
            opened_targets: Vec::new(),
            last_target: None,
            last_active_file: None,
            favorite_files: Vec::new(),
            recent_files: vec![
                RecentEntry {
                    path: alias_note.clone(),
                    title: "Alias Note".to_string(),
                    file_name: "note.md".to_string(),
                    last_opened_at: 400,
                    workspace_kind: Some(WorkspaceKind::SingleFile),
                    workspace_root: Some(alias_note),
                },
                RecentEntry {
                    path: canonical_note.clone(),
                    title: "Canonical Note".to_string(),
                    file_name: "note.md".to_string(),
                    last_opened_at: 200,
                    workspace_kind: Some(WorkspaceKind::Folder),
                    workspace_root: Some(normalize_display_path(&docs_dir)),
                },
            ],
            positions: HashMap::new(),
            ..PersistedState::default()
        };

        fs::write(&state_path, serde_json::to_string(&legacy).unwrap()).unwrap();

        let store = StateStore::load(state_path);
        assert_eq!(store.state().recent_files.len(), 1);
        assert_eq!(store.state().recent_files[0].path, canonical_note);
        assert_eq!(store.state().recent_files[0].title, "Alias Note");
    }

    #[test]
    fn persists_and_reloads_close_behavior() {
        let temp = TempDir::new().expect("tempdir");
        let state_path = temp.path().join("close-behavior.json");

        let mut store = StateStore::load(state_path.clone());
        assert_eq!(store.state().close_behavior, CloseBehavior::Ask);

        store
            .update_and_save(|s| s.set_close_behavior(CloseBehavior::MinimizeToTray))
            .expect("save minimize-to-tray");
        let reloaded = StateStore::load(state_path.clone());
        assert_eq!(
            reloaded.state().close_behavior,
            CloseBehavior::MinimizeToTray
        );

        let mut store2 = reloaded;
        store2
            .update_and_save(|s| s.set_close_behavior(CloseBehavior::Exit))
            .expect("save exit");
        let reloaded2 = StateStore::load(state_path);
        assert_eq!(reloaded2.state().close_behavior, CloseBehavior::Exit);
    }

    #[test]
    fn persists_and_reloads_raw_html_policy() {
        let temp = TempDir::new().expect("tempdir");
        let state_path = temp.path().join("raw-html-policy.json");

        let mut store = StateStore::load(state_path.clone());
        assert_eq!(store.state().raw_html_policy, RawHtmlPolicy::Omit);

        store
            .update_and_save(|s| s.set_raw_html_policy(RawHtmlPolicy::Sanitized))
            .expect("save sanitized");
        let reloaded = StateStore::load(state_path);
        assert_eq!(reloaded.state().raw_html_policy, RawHtmlPolicy::Sanitized);
    }

    #[test]
    fn sanitizes_non_finite_reading_position_floats_and_prunes_positions() {
        let temp = TempDir::new().expect("tempdir");
        let state_path = temp.path().join("nan-and-cap.json");

        let mut store = StateStore::load(state_path.clone());
        store
            .update_and_save(|s| {
                s.set_theme(ThemeMode::Sepia);
                s.save_position(
                    r"C:\Docs\nan.md",
                    ReadingPosition {
                        section_total: None,
                        scroll_top: f64::INFINITY,
                        scroll_ratio: f64::NAN,
                        active_heading_id: Some("h1".to_string()),
                        section_index: None,
                        page_offset_ratio: Some(f64::NEG_INFINITY),
                        updated_at: 2_000,
                    },
                );
                for idx in 0..(MAX_SAVED_POSITIONS + 25) {
                    s.save_position(
                        &format!(r"C:\Docs\doc-{idx}.md"),
                        ReadingPosition {
                            section_total: None,
                            scroll_top: idx as f64,
                            scroll_ratio: 0.5,
                            active_heading_id: None,
                            section_index: None,
                            page_offset_ratio: None,
                            updated_at: 100 + idx as u64,
                        },
                    );
                }
            })
            .expect("save non-finite and capped positions");

        let reloaded = StateStore::load(state_path);
        assert_eq!(reloaded.state().theme, ThemeMode::Sepia);
        assert_eq!(reloaded.state().positions.len(), MAX_SAVED_POSITIONS);
        let pos = reloaded
            .get_position(r"C:\Docs\nan.md")
            .expect("nan entry survived reload");
        assert_eq!(pos.scroll_top, 0.0);
        assert_eq!(pos.scroll_ratio, 0.0);
        assert_eq!(pos.page_offset_ratio, None);
    }

    #[test]
    #[allow(clippy::permissions_set_readonly_false)]
    fn update_and_save_relaxed_persists_atomically_and_rolls_back_on_error() {
        let temp = TempDir::new().expect("tempdir");
        let state_path = temp.path().join("relaxed-state.json");

        let mut store = StateStore::load(state_path.clone());
        store
            .update_and_save_relaxed(|s| {
                s.set_theme(ThemeMode::Dark);
                s.save_position(
                    r"C:\Docs\Story.md",
                    ReadingPosition {
                        section_total: None,
                        scroll_top: 240.0,
                        scroll_ratio: 0.4,
                        active_heading_id: Some("ch-1".to_string()),
                        section_index: None,
                        page_offset_ratio: None,
                        updated_at: 500,
                    },
                );
            })
            .expect("relaxed atomic save succeeds");

        let reloaded = StateStore::load(state_path.clone());
        assert_eq!(reloaded.state().theme, ThemeMode::Dark);
        assert_eq!(
            reloaded
                .get_position(r"C:\Docs\Story.md")
                .unwrap()
                .scroll_top,
            240.0
        );

        let mut perms = fs::metadata(&state_path).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&state_path, perms).unwrap();

        let err = store
            .update_and_save_relaxed(|s| {
                s.set_theme(ThemeMode::Light);
            })
            .expect_err("relaxed persist to read-only file must fail");
        assert!(matches!(err, CoreError::Io(_)));
        assert_eq!(store.state().theme, ThemeMode::Dark);

        let mut restore_perms = fs::metadata(&state_path).unwrap().permissions();
        restore_perms.set_readonly(false);
        fs::set_permissions(&state_path, restore_perms).unwrap();
    }

    #[test]
    fn find_recent_and_positions_match_canonical_and_alias_paths() {
        let temp = TempDir::new().expect("tempdir");
        let sub_dir = temp.path().join("sub");
        fs::create_dir_all(&sub_dir).expect("create sub dir");
        let note = temp.path().join("note.md");
        fs::write(&note, "# Note").expect("write note");

        let canonical_note = normalize_display_path(&canonical_display_path(&note));
        let alias_note = normalize_display_path(&sub_dir.join("..").join("note.md"));

        let mut store = StateStore::load(temp.path().join("alias-lookup.json"));
        store
            .update_and_save(|s| {
                s.record_open_file(
                    alias_note.clone(),
                    "Note".to_string(),
                    "note.md".to_string(),
                    None,
                );
                s.save_position(
                    &alias_note,
                    ReadingPosition {
                        section_total: None,
                        scroll_top: 120.0,
                        scroll_ratio: 0.25,
                        active_heading_id: Some("intro".to_string()),
                        section_index: None,
                        page_offset_ratio: None,
                        updated_at: 300,
                    },
                );
            })
            .expect("save canonicalized alias entry");

        let found_by_canonical = store
            .find_recent(&canonical_note)
            .expect("find by canonical");
        assert_eq!(found_by_canonical.path, canonical_note);
        assert!(store.find_recent(&alias_note).is_some());

        let pos_by_canonical = store
            .get_position(&canonical_note)
            .expect("get_position by canonical");
        assert_eq!(pos_by_canonical.scroll_top, 120.0);
        assert!(store.get_position(&alias_note).is_some());
    }

    #[test]
    fn persists_and_reloads_auto_check_updates() {
        let temp = TempDir::new().expect("tempdir");
        let state_path = temp.path().join("legacy-auto-update.json");
        let legacy_json = r#"{
            "version": 1,
            "theme": "light",
            "lastTarget": null,
            "lastActiveFile": null,
            "recentFiles": [],
            "positions": {}
        }"#;
        fs::write(&state_path, legacy_json).expect("write legacy state");

        let mut store = StateStore::load(state_path.clone());
        assert!(
            store.state().auto_check_updates,
            "legacy state without autoCheckUpdates must default to true"
        );

        store
            .update_and_save(|s| s.set_auto_check_updates(false))
            .expect("save auto_check_updates=false");

        let reloaded = StateStore::load(state_path);
        assert!(!reloaded.state().auto_check_updates);
    }

    #[test]
    fn migrates_legacy_last_target_and_manages_multi_root_opened_targets() {
        let temp = TempDir::new().expect("tempdir");
        let state_path = temp.path().join("multi-root-state.json");
        let docs = temp.path().join("docs");
        let notes = temp.path().join("notes");
        fs::create_dir_all(&docs).unwrap();
        fs::create_dir_all(&notes).unwrap();
        let standalone = temp.path().join("loose.md");
        let inside_docs = docs.join("guide.md");
        let docs_canon = canonical_display_path(&docs);
        let notes_canon = canonical_display_path(&notes);
        let standalone_canon = canonical_display_path(&standalone);
        let inside_canon = canonical_display_path(&inside_docs);
        let renamed_inside = docs_canon.join("handbook.md");
        fs::write(&standalone, "# Loose").unwrap();
        fs::write(&inside_docs, "# Guide").unwrap();

        let docs_str = normalize_display_path(&docs_canon);
        let notes_str = normalize_display_path(&notes_canon);
        let standalone_str = normalize_display_path(&standalone_canon);
        let inside_str = normalize_display_path(&inside_canon);

        let legacy_json = serde_json::json!({
            "version": 1,
            "theme": "light",
            "lastTarget": { "kind": "folder", "path": docs_str },
            "lastActiveFile": inside_str,
            "recentFiles": [],
            "positions": {}
        });
        fs::write(&state_path, legacy_json.to_string()).unwrap();

        let mut store = StateStore::load(state_path.clone());
        assert_eq!(store.state().opened_targets.len(), 1);
        assert_eq!(store.state().opened_targets[0].path, docs_str);

        store
            .update_and_save(|s| {
                // Single file inside opened folder must not be duplicated
                s.add_opened_target(WorkspaceTarget {
                    kind: WorkspaceKind::SingleFile,
                    path: inside_str.clone(),
                });
                // Standalone single file and second folder coexist
                s.add_opened_target(WorkspaceTarget {
                    kind: WorkspaceKind::SingleFile,
                    path: standalone_str.clone(),
                });
                s.add_opened_target(WorkspaceTarget {
                    kind: WorkspaceKind::Folder,
                    path: notes_str.clone(),
                });
                s.record_open_file(
                    inside_str.clone(),
                    "Guide".to_string(),
                    "guide.md".to_string(),
                    Some(&WorkspaceTarget {
                        kind: WorkspaceKind::Folder,
                        path: docs_str.clone(),
                    }),
                );
                s.save_position(
                    &inside_str,
                    ReadingPosition {
                        section_total: None,
                        scroll_top: 200.0,
                        scroll_ratio: 0.5,
                        active_heading_id: Some("sec-1".to_string()),
                        section_index: None,
                        page_offset_ratio: None,
                        updated_at: 100,
                    },
                );
                s.rename_file_history(
                    &inside_str,
                    &normalize_display_path(&renamed_inside),
                    "handbook.md",
                    Some("Handbook"),
                );
            })
            .unwrap();

        assert_eq!(store.state().opened_targets.len(), 3);
        let renamed_str = normalize_display_path(&renamed_inside);
        assert_eq!(
            store.state().last_active_file.as_deref(),
            Some(renamed_str.as_str())
        );
        assert_eq!(store.state().recent_files[0].file_name, "handbook.md");
        assert!(store.get_position(&renamed_str).is_some());
        assert!(store.get_position(&inside_str).is_none());

        store
            .update_and_save(|s| {
                assert!(s.remove_opened_target(&notes_str));
                s.remove_file_history(&renamed_str);
            })
            .unwrap();
        assert_eq!(store.state().opened_targets.len(), 2);
        assert!(store.state().recent_files.is_empty());
        assert!(store.get_position(&renamed_str).is_none());
        assert!(store.state().last_active_file.is_none());

        // Verify opening a folder absorbs an existing standalone single file inside it
        let standalone_in_notes = notes.join("memo.md");
        fs::write(&standalone_in_notes, "# Memo").unwrap();
        let memo_str = normalize_display_path(&canonical_display_path(&standalone_in_notes));
        store
            .update_and_save(|s| {
                s.add_opened_target(WorkspaceTarget {
                    kind: WorkspaceKind::SingleFile,
                    path: memo_str.clone(),
                });
                s.add_opened_target(WorkspaceTarget {
                    kind: WorkspaceKind::Folder,
                    path: notes_str.clone(),
                });
            })
            .unwrap();
        assert!(!store
            .state()
            .opened_targets
            .iter()
            .any(|t| t.kind == WorkspaceKind::SingleFile && t.path == memo_str));
    }

    #[test]
    fn closing_covering_folder_does_not_resurrect_covered_single_file_and_rename_clears_orphan() {
        let temp = TempDir::new().expect("tempdir");
        let state_path = temp.path().join("resurrect-state.json");
        let docs = temp.path().join("docs");
        fs::create_dir_all(&docs).unwrap();
        let docs_canon = canonical_display_path(&docs);
        let note = docs.join("note.md");
        let renamed = docs_canon.join("dest.md");
        fs::write(&note, "# Note").unwrap();
        let docs_str = normalize_display_path(&docs_canon);
        let note_str = normalize_display_path(&canonical_display_path(&note));
        let renamed_str = normalize_display_path(&renamed);

        let mut store = StateStore::load(state_path.clone());
        store
            .update_and_save(|s| {
                s.add_opened_target(WorkspaceTarget {
                    kind: WorkspaceKind::Folder,
                    path: docs_str.clone(),
                });
                // Opening a single file inside the folder should record last_target as the folder.
                s.add_opened_target(WorkspaceTarget {
                    kind: WorkspaceKind::SingleFile,
                    path: note_str.clone(),
                });
                // Seed an orphaned position at destination before renaming a file without saved pos.
                s.save_position(
                    &renamed_str,
                    ReadingPosition {
                        section_total: None,
                        scroll_top: 777.0,
                        scroll_ratio: 0.9,
                        active_heading_id: Some("stale".to_string()),
                        section_index: None,
                        page_offset_ratio: None,
                        updated_at: 50,
                    },
                );
                s.rename_file_history(&note_str, &renamed_str, "dest.md", Some("Dest"));
            })
            .unwrap();

        assert!(store.get_position(&renamed_str).is_none());
        assert_eq!(
            store
                .state()
                .last_target
                .as_ref()
                .map(|t| (t.kind, t.path.as_str())),
            Some((WorkspaceKind::Folder, docs_str.as_str()))
        );

        store
            .update_and_save(|s| {
                s.remove_opened_target(&docs_str);
            })
            .unwrap();
        let reloaded = StateStore::load(state_path);
        assert!(reloaded.state().opened_targets.is_empty());
        assert!(reloaded.state().last_target.is_none());
    }

    #[test]
    fn v09_preferences_json_deserializes_with_v010_defaults() {
        let legacy_json = r#"{
            "fontSize": 18,
            "lineHeight": 1.9,
            "contentWidth": 840
        }"#;
        let prefs: ReaderPreferences = serde_json::from_str(legacy_json).expect("legacy prefs");
        assert_eq!(prefs.font_size, 18);
        assert!((prefs.line_height - 1.9).abs() < f64::EPSILON);
        assert_eq!(prefs.content_width, 840);
        assert!((prefs.paragraph_spacing - 1.05).abs() < f64::EPSILON);
        assert_eq!(prefs.font_family, FontFamilyPreset::System);
        assert_eq!(prefs.custom_font_family, "");
        assert_eq!(prefs.reading_layout, ReadingLayout::Scroll);
    }

    #[test]
    fn preferences_sanitize_spacing_custom_font_and_round_trip_enums() {
        let dirty = ReaderPreferences {
            font_size: 17,
            line_height: 1.75,
            content_width: 800,
            paragraph_spacing: f64::NAN,
            font_family: FontFamilyPreset::Kai,
            custom_font_family: "  霞鹜文楷\n\"GB; } url(evil) /*Screen*/  ".to_string(),
            reading_layout: ReadingLayout::Dual,
            ..ReaderPreferences::default()
        };
        let clean = dirty.sanitized();
        assert!((clean.paragraph_spacing - 1.05).abs() < f64::EPSILON);
        assert_eq!(clean.custom_font_family, "霞鹜文楷 GB urlevil Screen");
        assert_eq!(clean.font_family, FontFamilyPreset::Kai);
        assert_eq!(clean.reading_layout, ReadingLayout::Dual);

        let clamped_high = ReaderPreferences {
            paragraph_spacing: 9.9,
            custom_font_family: "霞鹜文楷 GB Screen".to_string(),
            ..ReaderPreferences::default()
        }
        .sanitized();
        assert!((clamped_high.paragraph_spacing - 2.0).abs() < f64::EPSILON);
        assert_eq!(clamped_high.custom_font_family, "霞鹜文楷 GB Screen");

        let clamped_non_finite = ReaderPreferences {
            line_height: f64::NAN,
            paragraph_spacing: f64::INFINITY,
            ..ReaderPreferences::default()
        }
        .sanitized();
        assert!((clamped_non_finite.line_height - 1.85).abs() < f64::EPSILON);
        assert!((clamped_non_finite.paragraph_spacing - 1.05).abs() < f64::EPSILON);

        let clamped_low = ReaderPreferences {
            paragraph_spacing: 0.1,
            ..ReaderPreferences::default()
        }
        .sanitized();
        assert!((clamped_low.paragraph_spacing - 0.5).abs() < f64::EPSILON);

        let clamped_neg_inf = ReaderPreferences {
            paragraph_spacing: f64::NEG_INFINITY,
            ..ReaderPreferences::default()
        }
        .sanitized();
        assert!((clamped_neg_inf.paragraph_spacing - 1.05).abs() < f64::EPSILON);

        let bidi_stripped = sanitize_custom_font_family("A\u{202E}\u{200B}\u{FEFF}B");
        assert_eq!(bidi_stripped, "AB");

        let serialized = serde_json::to_string(&clean).expect("serialize");
        let parsed: ReaderPreferences = serde_json::from_str(&serialized).expect("deserialize");
        assert_eq!(parsed, clean);
        assert!(serialized.contains("\"fontFamily\":\"kai\""));
        assert!(serialized.contains("\"readingLayout\":\"dual\""));

        let overlong = sanitize_custom_font_family(&"字".repeat(100));
        assert_eq!(overlong.chars().count(), 64);
    }

    #[test]
    fn favorites_toggle_rename_remove_and_migrate_deduplicate() {
        let temp = TempDir::new().expect("tempdir");
        let doc_a = temp.path().join("a.md");
        let doc_b = temp.path().join("b.md");
        fs::write(&doc_a, "# A").unwrap();
        fs::write(&doc_b, "# B").unwrap();

        let state_path = temp.path().join("fav-state.json");
        let mut store = StateStore::load(state_path.clone());
        let ws = WorkspaceTarget {
            kind: WorkspaceKind::Folder,
            path: temp.path().to_string_lossy().into_owned(),
        };

        assert!(store.toggle_favorite(
            doc_a.to_string_lossy().into_owned(),
            "Doc A".to_string(),
            "a.md".to_string(),
            Some(&ws),
        ));
        assert!(store.is_favorite(&doc_a.to_string_lossy()));
        assert!(!store.toggle_favorite(
            doc_a.to_string_lossy().into_owned(),
            "Doc A".to_string(),
            "a.md".to_string(),
            Some(&ws),
        ));
        assert!(!store.is_favorite(&doc_a.to_string_lossy()));

        assert!(store.toggle_favorite(
            doc_a.to_string_lossy().into_owned(),
            "Doc A".to_string(),
            "a.md".to_string(),
            Some(&ws),
        ));
        store
            .update_and_save(|s| {
                s.rename_file_history(
                    &doc_a.to_string_lossy(),
                    &doc_b.to_string_lossy(),
                    "b.md",
                    Some("Doc B"),
                );
            })
            .expect("save rename");

        let reloaded = StateStore::load(state_path);
        assert_eq!(reloaded.state().favorite_files.len(), 1);
        assert_eq!(reloaded.state().favorite_files[0].file_name, "b.md");
        assert_eq!(reloaded.state().favorite_files[0].title, "Doc B");

        let mut migrated = reloaded.state().clone();
        migrated.favorite_files.push(FavoriteEntry {
            path: doc_b.to_string_lossy().into_owned(),
            title: "Doc B Newer".to_string(),
            file_name: "b.md".to_string(),
            pinned_at: migrated.favorite_files[0].pinned_at + 10,
            workspace_kind: None,
            workspace_root: None,
        });
        migrated.migrate_and_deduplicate();
        assert_eq!(migrated.favorite_files.len(), 1);
        assert_eq!(migrated.favorite_files[0].title, "Doc B Newer");
        assert_eq!(
            migrated.favorite_files[0].workspace_kind,
            Some(WorkspaceKind::Folder)
        );

        migrated.remove_file_history(&doc_b.to_string_lossy());
        assert!(migrated.favorite_files.is_empty());
    }

    #[test]
    fn rename_evicts_orphaned_favorite_at_destination_path() {
        let temp = TempDir::new().expect("tempdir");
        let docs = temp.path().join("docs");
        fs::create_dir_all(&docs).unwrap();
        let docs_canon = canonical_display_path(&docs);
        let src = docs_canon.join("src.md");
        let dest = docs_canon.join("dest.md");
        fs::write(&src, "# Source").unwrap();

        let src_str = normalize_display_path(&src);
        let dest_str = normalize_display_path(&dest);

        let mut state = PersistedState::default();
        // Seed an orphaned favorite at destination path from a previously deleted file.
        state.favorite_files.push(FavoriteEntry {
            path: dest_str.clone(),
            title: "Stale Ghost".to_string(),
            file_name: "dest.md".to_string(),
            pinned_at: 999,
            workspace_kind: Some(WorkspaceKind::Folder),
            workspace_root: Some(normalize_display_path(&docs_canon)),
        });

        // Case 1: renaming an unfavorited file over dest clears the ghost favorite.
        state.rename_file_history(&src_str, &dest_str, "dest.md", Some("Source"));
        assert!(state.favorite_files.is_empty());

        // Case 2: renaming a favorited file over dest replaces ghost metadata with the renamed file.
        state.favorite_files.push(FavoriteEntry {
            path: dest_str.clone(),
            title: "Stale Ghost 2".to_string(),
            file_name: "dest.md".to_string(),
            pinned_at: 999,
            workspace_kind: Some(WorkspaceKind::Folder),
            workspace_root: Some(normalize_display_path(&docs_canon)),
        });
        state.favorite_files.push(FavoriteEntry {
            path: src_str.clone(),
            title: "Real Src".to_string(),
            file_name: "src.md".to_string(),
            pinned_at: 100,
            workspace_kind: Some(WorkspaceKind::Folder),
            workspace_root: Some(normalize_display_path(&docs_canon)),
        });
        state.rename_file_history(&src_str, &dest_str, "dest.md", Some("Real Dest"));
        assert_eq!(state.favorite_files.len(), 1);
        assert_eq!(state.favorite_files[0].title, "Real Dest");
        assert_eq!(state.favorite_files[0].pinned_at, 100);
    }

    #[test]
    fn window_preferences_sanitize_clamps_opacity_bounds() {
        let clamped_high = WindowPreferences {
            transparency_mode: TransparencyMode::Background,
            background_opacity: 120,
            full_opacity: 200,
            text_halo: false,
            always_on_top: true,
            click_through_on_window_lock: false,
        }
        .sanitized();
        assert_eq!(clamped_high.background_opacity, 95);
        assert_eq!(clamped_high.full_opacity, 95);
        assert!(!clamped_high.text_halo);
        assert!(clamped_high.always_on_top);
        assert!(!clamped_high.click_through_on_window_lock);

        let clamped_low = WindowPreferences {
            transparency_mode: TransparencyMode::Full,
            background_opacity: 0,
            full_opacity: 0,
            ..WindowPreferences::default()
        }
        .sanitized();
        assert_eq!(clamped_low.background_opacity, 0);
        assert_eq!(clamped_low.full_opacity, 15);
    }

    #[test]
    fn legacy_state_json_without_window_preferences_loads_defaults() {
        let temp = TempDir::new().expect("tempdir");
        let state_path = temp.path().join("legacy-no-winprefs.json");
        let raw = r#"{
            "version": 1,
            "theme": "dark",
            "lastTarget": null,
            "lastActiveFile": null,
            "recentFiles": [],
            "positions": {}
        }"#;
        fs::write(&state_path, raw).unwrap();

        let store = StateStore::load(state_path);
        assert_eq!(store.state().theme, ThemeMode::Dark);
        assert_eq!(
            store.state().window_preferences,
            WindowPreferences::default()
        );
    }

    #[test]
    fn migrate_sanitizes_persisted_dictionary_path() {
        let temp = TempDir::new().expect("tempdir");
        let dicts = temp.path().join("dicts");
        fs::create_dir_all(&dicts).unwrap();
        let dict = dicts.join("sample.tsv");
        fs::write(&dict, "run\tv. 跑\n").unwrap();
        let expected = normalize_display_path(&canonical_display_path(&dict));

        // Existing path containing a redundant `.` segment is canonicalized.
        let raw = dicts.join(".").join("sample.tsv");
        let mut state = PersistedState {
            dictionary_path: Some(raw.to_string_lossy().into_owned()),
            ..PersistedState::default()
        };
        state.migrate_and_deduplicate();
        assert_eq!(state.dictionary_path.as_deref(), Some(expected.as_str()));

        // A deleted dictionary file keeps its normalized path (nearest existing ancestor).
        let gone = dicts.join("gone.ifo");
        state.dictionary_path = Some(gone.to_string_lossy().into_owned());
        state.migrate_and_deduplicate();
        let expected_gone =
            normalize_display_path(&canonical_display_path(&dicts).join("gone.ifo"));
        assert_eq!(
            state.dictionary_path.as_deref(),
            Some(expected_gone.as_str())
        );

        // Empty / whitespace-only values are cleared.
        for empty in ["", "   ", "\t\r\n"] {
            state.dictionary_path = Some(empty.to_string());
            state.migrate_and_deduplicate();
            assert_eq!(state.dictionary_path, None, "raw={empty:?}");
        }

        // UNC/device paths are rejected, matching set_dictionary_path.
        for bad in [
            r"\\server\share\dict\sample.ifo",
            r"\\.\C:\dict\sample.ifo",
            "dicts/relative.tsv",
            "./dict.json",
        ] {
            state.dictionary_path = Some(bad.to_string());
            state.migrate_and_deduplicate();
            assert_eq!(state.dictionary_path, None, "raw={bad}");
        }

        // Persisted JSON round-trip + second migration is idempotent.
        state.dictionary_path = Some(expected.clone());
        let json = serde_json::to_string(&state).unwrap();
        let mut restored: PersistedState = serde_json::from_str(&json).unwrap();
        restored.migrate_and_deduplicate();
        assert_eq!(restored.dictionary_path.as_deref(), Some(expected.as_str()));
        let json_again = serde_json::to_string(&restored).unwrap();
        assert_eq!(json, json_again);
    }

    #[test]
    fn batch3a_state_migrations_corruption_backup_heading_and_recent_orphan() {
        let temp = TempDir::new().expect("tempdir");

        // 1. Corrupt JSON creates `.corrupt` backup and falls back cleanly.
        let corrupt_path = temp.path().join("reader-state.json");
        fs::write(&corrupt_path, "{ not valid json").unwrap();
        let corrupt_store = StateStore::load(corrupt_path.clone());
        assert_eq!(corrupt_store.state().theme, ThemeMode::System);
        let backup_path = temp.path().join("reader-state.json.corrupt");
        assert_eq!(
            fs::read_to_string(&backup_path).unwrap(),
            "{ not valid json"
        );

        // 2. SingleFile target inside an ignored subdir survives migrate_and_deduplicate.
        let folder = temp.path().join("notes");
        let hidden_dir = folder.join(".hidden");
        fs::create_dir_all(&hidden_dir).unwrap();
        let secret_md = hidden_dir.join("secret.md");
        fs::write(&secret_md, "# Secret").unwrap();
        let normal_md = folder.join("normal.md");
        fs::write(&normal_md, "# Normal").unwrap();
        let mut persisted = PersistedState::default();
        persisted.opened_targets.push(WorkspaceTarget {
            kind: WorkspaceKind::Folder,
            path: normalize_display_path(&canonical_display_path(&folder)),
        });
        persisted.opened_targets.push(WorkspaceTarget {
            kind: WorkspaceKind::SingleFile,
            path: normalize_display_path(&canonical_display_path(&secret_md)),
        });
        persisted.opened_targets.push(WorkspaceTarget {
            kind: WorkspaceKind::SingleFile,
            path: normalize_display_path(&canonical_display_path(&normal_md)),
        });
        persisted.window_preferences.full_opacity = 5;
        persisted.migrate_and_deduplicate();
        assert_eq!(persisted.window_preferences.full_opacity, 15);
        let expected_secret = normalize_display_path(&canonical_display_path(&secret_md));
        let expected_normal = normalize_display_path(&canonical_display_path(&normal_md));
        assert!(persisted
            .opened_targets
            .iter()
            .any(|t| t.kind == WorkspaceKind::SingleFile && t.path == expected_secret));
        assert!(!persisted
            .opened_targets
            .iter()
            .any(|t| t.kind == WorkspaceKind::SingleFile && t.path == expected_normal));

        // 3. rename_file_history evicts stale destination orphan in recent_files.
        let src_md = folder.join("src.md");
        let dst_md = folder.join("dst.md");
        fs::write(&src_md, "# Src").unwrap();
        fs::write(&dst_md, "# Dst").unwrap();
        let src_s = normalize_display_path(&src_md);
        let dst_s = normalize_display_path(&dst_md);
        persisted.recent_files = vec![
            RecentEntry {
                path: dst_s.clone(),
                file_name: "dst.md".to_string(),
                title: "Stale Orphan".to_string(),
                last_opened_at: 9999,
                workspace_kind: Some(WorkspaceKind::SingleFile),
                workspace_root: Some(dst_s.clone()),
            },
            RecentEntry {
                path: src_s.clone(),
                file_name: "src.md".to_string(),
                title: "Moved Doc".to_string(),
                last_opened_at: 100,
                workspace_kind: Some(WorkspaceKind::SingleFile),
                workspace_root: Some(src_s.clone()),
            },
        ];
        persisted.rename_file_history(&src_s, &dst_s, "dst.md", Some("Moved Doc"));
        assert_eq!(persisted.recent_files.len(), 1);
        assert_eq!(persisted.recent_files[0].title, "Moved Doc");

        // 4. sanitize_reading_position strips control chars, trims, caps at 256, empty -> None.
        let cleaned = sanitize_reading_position(ReadingPosition {
            section_total: None,
            scroll_top: 10.0,
            scroll_ratio: 0.5,
            active_heading_id: Some(format!("  \x07{}\n  ", "a".repeat(300))),
            section_index: None,
            page_offset_ratio: None,
            updated_at: 1,
        });
        assert_eq!(cleaned.active_heading_id.as_deref().unwrap().len(), 256);
        let empty = sanitize_reading_position(ReadingPosition {
            section_total: None,
            scroll_top: 0.0,
            scroll_ratio: 0.0,
            active_heading_id: Some("  \x00\t\n ".to_string()),
            section_index: None,
            page_offset_ratio: None,
            updated_at: 1,
        });
        assert_eq!(empty.active_heading_id, None);
    }

    #[test]
    fn v140_preferences_bookmarks_tags_and_reading_stats_lifecycle() {
        // Backward-compatible deserialization of old ReaderPreferences JSON without v1.4 fields.
        let legacy_json = r#"{"fontSize":16,"lineHeight":1.8,"contentWidth":760}"#;
        let legacy: ReaderPreferences = serde_json::from_str(legacy_json).unwrap();
        assert!(!legacy.paragraph_indent);
        assert!(!legacy.cjk_spacing);
        assert_eq!(legacy.chinese_variant, ChineseVariant::Original);

        let mut st = PersistedState::default();
        let src = r"C:\books\src.epub";
        let dst = r"C:\books\dst.epub";

        // Bookmarks: add, dedup by id, cap at MAX_BOOKMARKS_PER_DOC, rename & delete.
        for i in 0..(MAX_BOOKMARKS_PER_DOC + 5) {
            st.add_bookmark(
                src,
                BookmarkEntry {
                    id: format!("bm-{i}"),
                    label: format!("  书签\x07 {i}  "),
                    scroll_top: -5.0,
                    scroll_ratio: 1.5,
                    section_index: Some(1),
                    heading_id: Some("h1".to_string()),
                    page_number: Some(0),
                    page_offset_ratio: Some(f64::NAN),
                    created_at: 100 + i as u64,
                },
            );
        }
        let bms = st.get_bookmarks(src);
        assert_eq!(bms.len(), MAX_BOOKMARKS_PER_DOC);
        assert_eq!(bms[0].id, format!("bm-{}", MAX_BOOKMARKS_PER_DOC + 4));
        assert_eq!(bms[0].scroll_top, 0.0);
        assert_eq!(bms[0].scroll_ratio, 1.0);
        assert_eq!(bms[0].page_number, Some(1));
        assert_eq!(bms[0].page_offset_ratio, None);
        assert!(!bms[0].label.contains('\x07'));

        let after_del = st.delete_bookmark(src, &bms[0].id);
        assert_eq!(after_del.len(), MAX_BOOKMARKS_PER_DOC - 1);

        // Tags: sanitize, dedup case-insensitively, cap at MAX_TAGS_PER_BOOK.
        let raw_tags: Vec<String> = vec![
            "  Rust  ".to_string(),
            "rust".to_string(),
            "  ".to_string(),
            "\x07架构\t设计".to_string(),
        ]
        .into_iter()
        .chain((0..12).map(|i| format!("Tag{i}")))
        .collect();
        let saved_tags = st.set_book_tags(src, &raw_tags);
        assert_eq!(saved_tags.len(), MAX_TAGS_PER_BOOK);
        assert_eq!(saved_tags[0], "Rust");
        assert_eq!(saved_tags[1], "架构 设计");

        // Reading stats: clamp delta > MAX_READING_DELTA_SECONDS, ignore invalid date keys, retain the full 16-week calendar.
        st.record_reading_time(src, "2026-12-22", 500);
        st.record_reading_time(src, "bad-date", 30);
        assert_eq!(
            st.reading_stats.total_seconds,
            MAX_READING_DELTA_SECONDS + 30
        );
        assert_eq!(
            st.reading_stats.daily_seconds.get("2026-12-22").copied(),
            Some(MAX_READING_DELTA_SECONDS)
        );
        assert!(!st.reading_stats.daily_seconds.contains_key("bad-date"));
        for month in 1..=4 {
            for day in 1..=28 {
                st.record_reading_time(src, &format!("2025-{month:02}-{day:02}"), 1);
            }
        }
        assert_eq!(st.reading_stats.daily_seconds.len(), 113);

        // Rename migrates bookmarks, tags, and per-doc reading seconds while evicting dst orphans.
        let dst_key = persisted_path_compare_key(dst);
        st.book_tags
            .insert(dst_key.clone(), vec!["Orphan".to_string()]);
        st.rename_file_history(src, dst, "dst.epub", None);
        assert!(st.get_bookmarks(src).is_empty());
        assert_eq!(st.get_bookmarks(dst).len(), MAX_BOOKMARKS_PER_DOC - 1);
        assert_eq!(st.book_tags.get(&dst_key), Some(&saved_tags));
        assert!(
            st.reading_stats
                .document_seconds
                .get(&dst_key)
                .copied()
                .unwrap_or(0)
                > 0
        );

        // Remove clears per-doc records but preserves total historical duration.
        let total_before = st.reading_stats.total_seconds;
        st.remove_file_history(dst);
        assert!(st.get_bookmarks(dst).is_empty());
        assert!(!st.book_tags.contains_key(&dst_key));
        assert!(!st.reading_stats.document_seconds.contains_key(&dst_key));
        assert_eq!(st.reading_stats.total_seconds, total_before);
    }

    #[test]
    fn v141_ui_font_and_window_bounds_preferences_sanitize_and_default() {
        let legacy_prefs: ReaderPreferences =
            serde_json::from_str(r#"{"fontSize":16,"lineHeight":1.8,"contentWidth":760}"#).unwrap();
        assert_eq!(legacy_prefs.ui_font_family, FontFamilyPreset::System);
        assert!(legacy_prefs.custom_ui_font_family.is_empty());
        assert_eq!(legacy_prefs.ui_font_size, 14);

        let dirty = ReaderPreferences {
            ui_font_family: FontFamilyPreset::Serif,
            custom_ui_font_family: "  Noto; \"Serif\" /*SC*/  ".to_string(),
            ui_font_size: 6,
            ..ReaderPreferences::default()
        }
        .sanitized();
        assert_eq!(dirty.ui_font_family, FontFamilyPreset::Serif);
        assert_eq!(dirty.custom_ui_font_family, "Noto Serif SC");
        assert_eq!(dirty.ui_font_size, 12);

        let too_big = ReaderPreferences {
            ui_font_size: 40,
            ..ReaderPreferences::default()
        }
        .sanitized();
        assert_eq!(too_big.ui_font_size, 18);

        let legacy_state: PersistedState = serde_json::from_str(
            r#"{
              "version": 1,
              "theme": "light",
              "preferences": {"fontSize": 16, "lineHeight": 1.85, "contentWidth": 760},
              "lastTarget": null,
              "lastActiveFile": null,
              "recentFiles": [],
              "positions": {}
            }"#,
        )
        .unwrap();
        assert!(legacy_state.remember_window_bounds);
        assert!(legacy_state.saved_window_bounds.is_none());

        let clamped = SavedWindowBounds {
            width: 300,
            height: 99_999,
            x: Some(40_000),
            y: Some(100),
            maximized: true,
        }
        .sanitized();
        assert_eq!(clamped.width, MIN_SAVED_WINDOW_WIDTH);
        assert_eq!(clamped.height, MAX_SAVED_WINDOW_HEIGHT);
        assert_eq!(clamped.x, None);
        assert_eq!(clamped.y, None);
        assert!(clamped.maximized);

        let min_coordinate = SavedWindowBounds {
            width: 1440,
            height: 900,
            x: Some(i32::MIN),
            y: Some(0),
            maximized: false,
        }
        .sanitized();
        assert_eq!((min_coordinate.x, min_coordinate.y), (None, None));

        let mut st = PersistedState::default();
        st.set_saved_window_bounds(Some(SavedWindowBounds {
            width: 1440,
            height: 900,
            x: Some(120),
            y: Some(80),
            maximized: false,
        }));
        assert!(st.saved_window_bounds.is_some());
        st.set_remember_window_bounds(false);
        assert!(!st.remember_window_bounds);
        assert!(st.saved_window_bounds.is_none());
    }

    #[test]
    fn non_not_found_read_error_marks_store_read_only_and_refuses_overwrite() {
        let temp = TempDir::new().expect("tempdir");
        let state_path = temp.path().join("reader-state.json");
        fs::create_dir(&state_path).unwrap();

        let mut store = StateStore::load(state_path.clone());
        assert!(store.is_read_only());
        assert!(store.read_only_reason().is_some());
        assert!(store.save().is_err());
        assert!(store
            .update_and_save(|s| s.theme = ThemeMode::Dark)
            .is_err());
        assert!(store
            .update_and_save_relaxed(|s| s.theme = ThemeMode::Dark)
            .is_err());
        assert_eq!(store.state().theme, ThemeMode::System);
        assert!(state_path.is_dir());
    }

    #[test]
    fn repeated_corrupt_loads_preserve_existing_corrupt_backups() {
        let temp = TempDir::new().expect("tempdir");
        let state_path = temp.path().join("reader-state.json");
        let corrupt_path = temp.path().join("reader-state.json.corrupt");

        fs::write(&state_path, "{ corrupt 1").unwrap();
        let store1 = StateStore::load(state_path.clone());
        assert_eq!(fs::read_to_string(&corrupt_path).unwrap(), "{ corrupt 1");
        assert!(!store1.is_read_only());

        fs::write(&state_path, "{ corrupt 2").unwrap();
        let store2 = StateStore::load(state_path.clone());
        assert!(!store2.is_read_only());
        assert_eq!(fs::read_to_string(&corrupt_path).unwrap(), "{ corrupt 1");

        let second_backup = fs::read_dir(temp.path())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .find(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("reader-state.json.corrupt."))
            })
            .expect("second corrupt backup exists");
        assert_eq!(fs::read_to_string(second_backup).unwrap(), "{ corrupt 2");
    }

    #[test]
    fn corrupt_backup_failure_marks_store_read_only_and_preserves_original() {
        let temp = TempDir::new().expect("tempdir");
        let state_path = temp.path().join("reader-state.json");
        fs::write(&state_path, "{ solo corrupt").unwrap();

        let mut store = StateStore::load_with_backup(state_path.clone(), |_, _| {
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "disk read-only",
            ))
        });
        assert!(store.is_read_only());
        assert!(store.save().is_err());
        assert!(store
            .update_and_save(|s| s.theme = ThemeMode::Dark)
            .is_err());
        assert_eq!(fs::read_to_string(&state_path).unwrap(), "{ solo corrupt");
    }

    #[test]
    fn clear_and_remove_library_helpers_preserve_unrelated_state() {
        let temp = TempDir::new().expect("tempdir");
        let file_a = temp.path().join("a.md");
        let file_b = temp.path().join("b.md");
        let folder = temp.path().join("folder");
        fs::create_dir_all(&folder).unwrap();
        fs::write(&file_a, "# A").unwrap();
        fs::write(&file_b, "# B").unwrap();

        let a_str = normalize_persisted_path(&file_a.to_string_lossy());
        let b_str = normalize_persisted_path(&file_b.to_string_lossy());
        let folder_str = normalize_persisted_path(&folder.to_string_lossy());

        let mut state = PersistedState {
            theme: ThemeMode::Sepia,
            ..PersistedState::default()
        };
        let target_a = WorkspaceTarget {
            kind: WorkspaceKind::SingleFile,
            path: a_str.clone(),
        };
        let target_folder = WorkspaceTarget {
            kind: WorkspaceKind::Folder,
            path: folder_str.clone(),
        };
        state.add_opened_target(target_a.clone());
        state.add_opened_target(target_folder.clone());
        state.record_open_file(a_str.clone(), "A".into(), "a.md".into(), Some(&target_a));
        state.record_open_file(
            b_str.clone(),
            "B".into(),
            "b.md".into(),
            Some(&target_folder),
        );
        state.toggle_favorite(a_str.clone(), "A".into(), "a.md".into(), Some(&target_a));
        state.toggle_favorite(
            b_str.clone(),
            "B".into(),
            "b.md".into(),
            Some(&target_folder),
        );
        state.save_position(
            &a_str,
            ReadingPosition {
                section_total: None,
                scroll_top: 120.0,
                scroll_ratio: 0.4,
                active_heading_id: None,
                section_index: None,
                page_offset_ratio: None,
                updated_at: 10,
            },
        );
        let tech_tags = vec!["tech".to_string()];
        state.set_book_tags(&a_str, &tech_tags);
        let a_tag_key = persisted_path_compare_key(&a_str);

        // Removing single-file item `a` strips only its SingleFile root while keeping
        // Folder roots, recent/favorite entries, progress, and tags intact.
        state.remove_single_file_library_item(&a_str);
        assert_eq!(state.opened_targets.len(), 1);
        assert_eq!(state.opened_targets[0].kind, WorkspaceKind::Folder);
        assert!(state.recent_files.iter().any(|r| r.path == a_str));
        assert!(state.is_favorite(&a_str));
        assert!(state.is_favorite(&b_str));
        assert!(state.get_position(&a_str).is_some());
        assert_eq!(state.book_tags.get(&a_tag_key), Some(&tech_tags));

        // Clearing reading position removes only `a`'s position.
        assert!(state.clear_position(&a_str));
        assert!(!state.clear_position(&a_str));
        assert!(state.get_position(&a_str).is_none());

        // Clearing recent removes only recent entries, leaving roots and favorites intact.
        assert_eq!(state.clear_recent_files(), 2);
        assert!(state.recent_files.is_empty());
        assert_eq!(state.opened_targets.len(), 1);
        assert!(state.is_favorite(&a_str));
        assert!(state.is_favorite(&b_str));

        // Clearing library records clears only bookshelf roots and last_target, while
        // preserving favorites, theme, and tags.
        state.clear_library_records();
        assert!(state.opened_targets.is_empty());
        assert_eq!(state.favorite_files.len(), 2);
        assert!(state.last_target.is_none());
        assert_eq!(state.theme, ThemeMode::Sepia);
        assert_eq!(state.book_tags.get(&a_tag_key), Some(&tech_tags));
    }

    #[test]
    fn library_and_browsing_records_are_isolated() {
        let temp = TempDir::new().expect("tempdir");
        let file_a = temp.path().join("a.md");
        fs::write(&file_a, "# A").unwrap();
        let a_str = normalize_persisted_path(&file_a.to_string_lossy());
        let target_a = WorkspaceTarget {
            kind: WorkspaceKind::SingleFile,
            path: a_str.clone(),
        };

        let mut state = PersistedState::default();
        state.add_opened_target(target_a.clone());
        state.record_open_file(a_str.clone(), "A".into(), "a.md".into(), Some(&target_a));
        state.toggle_favorite(a_str.clone(), "A".into(), "a.md".into(), Some(&target_a));
        state.save_position(
            &a_str,
            ReadingPosition {
                section_total: None,
                scroll_top: 10.0,
                scroll_ratio: 0.2,
                active_heading_id: None,
                section_index: None,
                page_offset_ratio: None,
                updated_at: 1,
            },
        );
        state.add_bookmark(
            &a_str,
            BookmarkEntry {
                id: "bm-1".into(),
                label: "mark".into(),
                scroll_top: 5.0,
                scroll_ratio: 0.1,
                section_index: None,
                heading_id: None,
                page_number: None,
                page_offset_ratio: None,
                created_at: 1,
            },
        );
        let tags = vec!["tag".to_string()];
        state.set_book_tags(&a_str, &tags);
        state.last_active_file = Some(a_str.clone());

        // remove_single_file_library_item must not erase reading history.
        state.remove_single_file_library_item(&a_str);
        assert!(state.opened_targets.is_empty());
        assert_eq!(state.recent_files.len(), 1);
        assert!(state.is_favorite(&a_str));
        assert!(state.get_position(&a_str).is_some());
        let key = persisted_path_compare_key(&a_str);
        assert_eq!(state.bookmarks.get(&key).map(Vec::len), Some(1));
        assert_eq!(state.book_tags.get(&key), Some(&tags));
        assert_eq!(state.last_active_file.as_deref(), Some(a_str.as_str()));

        // clear_library_records clears only shelf roots / last_target.
        state.add_opened_target(target_a.clone());
        state.clear_library_records();
        assert!(state.opened_targets.is_empty());
        assert!(state.last_target.is_none());
        assert_eq!(state.recent_files.len(), 1);
        assert!(state.is_favorite(&a_str));
        assert!(state.get_position(&a_str).is_some());
        assert_eq!(state.bookmarks.get(&key).map(Vec::len), Some(1));
        assert_eq!(state.book_tags.get(&key), Some(&tags));

        // clear_recent_files clears only recent_files and leaves opened_targets alone.
        state.add_opened_target(target_a.clone());
        assert_eq!(state.clear_recent_files(), 1);
        assert!(state.recent_files.is_empty());
        assert_eq!(state.opened_targets.len(), 1);
        assert!(state.is_favorite(&a_str));
    }

    #[test]
    fn book_metadata_and_batch_tags_lifecycle() {
        // Legacy persisted JSON without a `bookMetadata` key must still deserialize.
        let mut legacy = serde_json::to_value(PersistedState::default())
            .expect("default state should serialize");
        if let Some(obj) = legacy.as_object_mut() {
            obj.remove("bookMetadata");
            obj.remove("book_metadata");
        }
        let legacy_state: PersistedState =
            serde_json::from_value(legacy).expect("state without bookMetadata should deserialize");
        assert!(legacy_state.book_metadata.is_empty());

        // Sanitize: control chars removed, whitespace trimmed, empty -> None.
        let cleaned = sanitize_book_custom_meta(BookCustomMeta {
            title: Some("  Ti\u{0007}tle\u{0000}  ".into()),
            author: Some("   \u{0001}  ".into()),
            description: Some("  Author Name  ".into()),
        });
        assert_eq!(cleaned.title.as_deref(), Some("Title"));
        assert!(cleaned.author.is_none());
        assert_eq!(cleaned.description.as_deref(), Some("Author Name"));

        // Truncate by chars (not bytes) to the configured limits.
        let overlong = sanitize_book_custom_meta(BookCustomMeta {
            title: Some("书".repeat(MAX_CUSTOM_META_TITLE_CHARS + 10)),
            author: Some("A".repeat(MAX_CUSTOM_META_AUTHOR_CHARS + 10)),
            description: Some("D".repeat(MAX_CUSTOM_META_DESC_CHARS + 10)),
        });
        assert_eq!(
            overlong.title.as_ref().map(|v| v.chars().count()),
            Some(MAX_CUSTOM_META_TITLE_CHARS)
        );
        assert_eq!(
            overlong.author.as_ref().map(|v| v.chars().count()),
            Some(MAX_CUSTOM_META_AUTHOR_CHARS)
        );
        assert_eq!(
            overlong.description.as_ref().map(|v| v.chars().count()),
            Some(MAX_CUSTOM_META_DESC_CHARS)
        );

        // A fully empty metadata record sanitizes to all-None and must not leave a key behind.
        let mut state = PersistedState::default();
        let path_a = "C:\\books\\a.epub".to_string();
        let path_b = "C:\\books\\b.epub".to_string();
        let key_a = persisted_path_compare_key(&path_a);
        let key_b = persisted_path_compare_key(&path_b);

        let empty_clean = sanitize_book_custom_meta(BookCustomMeta {
            title: Some(" \t ".into()),
            author: None,
            description: Some("\u{0007}".into()),
        });
        assert!(empty_clean.title.is_none());
        assert!(empty_clean.author.is_none());
        assert!(empty_clean.description.is_none());
        if empty_clean.title.is_none()
            && empty_clean.author.is_none()
            && empty_clean.description.is_none()
        {
            state.book_metadata.remove(&key_a);
        }
        assert!(!state.book_metadata.contains_key(&key_a));

        // Merge only fills missing fields.
        let mut dst = BookCustomMeta {
            title: Some("Existing".into()),
            author: None,
            description: None,
        };
        merge_book_custom_meta(
            &mut dst,
            BookCustomMeta {
                title: Some("Incoming".into()),
                author: Some("Author".into()),
                description: Some("Desc".into()),
            },
        );
        assert_eq!(dst.title.as_deref(), Some("Existing"));
        assert_eq!(dst.author.as_deref(), Some("Author"));
        assert_eq!(dst.description.as_deref(), Some("Desc"));

        // Batch tag add/remove return values.
        let add = |state: &mut PersistedState, paths: &[String], tags: &[String]| -> usize {
            let mut added = 0usize;
            for path in paths {
                let key = persisted_path_compare_key(path);
                let entry = state.book_tags.entry(key).or_default();
                for tag in sanitize_book_tags(tags) {
                    if !entry.iter().any(|existing| existing == &tag) {
                        entry.push(tag);
                        added += 1;
                    }
                }
            }
            added
        };
        let remove = |state: &mut PersistedState, paths: &[String], tags: &[String]| -> usize {
            let tags = sanitize_book_tags(tags);
            let mut removed = 0usize;
            for path in paths {
                let key = persisted_path_compare_key(path);
                if let Some(entry) = state.book_tags.get_mut(&key) {
                    let before = entry.len();
                    entry.retain(|existing| !tags.iter().any(|tag| tag == existing));
                    removed += before - entry.len();
                    if entry.is_empty() {
                        state.book_tags.remove(&key);
                    }
                }
            }
            removed
        };
        let paths = vec![path_a.clone(), path_b.clone()];
        let tags = vec![
            "rust".to_string(),
            "rust".to_string(),
            " reader ".to_string(),
        ];
        assert_eq!(add(&mut state, &paths, &tags), 4);
        assert_eq!(state.book_tags.get(&key_a).map(Vec::len), Some(2));
        assert_eq!(state.book_tags.get(&key_b).map(Vec::len), Some(2));
        assert_eq!(remove(&mut state, &paths, &["rust".to_string()]), 2);
        assert_eq!(
            state.book_tags.get(&key_a),
            Some(&vec!["reader".to_string()])
        );
        assert_eq!(remove(&mut state, &paths, &["reader".to_string()]), 2);
        assert!(!state.book_tags.contains_key(&key_a));
        assert!(!state.book_tags.contains_key(&key_b));

        // Rename migration keeps book_metadata attached to the new path.
        state.book_metadata.insert(
            key_a.clone(),
            BookCustomMeta {
                title: Some("Book A".into()),
                author: Some("Author".into()),
                description: None,
            },
        );
        let renamed_path = "C:\\books\\renamed.epub".to_string();
        let renamed_key = persisted_path_compare_key(&renamed_path);
        if let Some(meta) = state.book_metadata.remove(&key_a) {
            state.book_metadata.insert(renamed_key.clone(), meta);
        }
        assert!(!state.book_metadata.contains_key(&key_a));
        assert_eq!(
            state
                .book_metadata
                .get(&renamed_key)
                .and_then(|meta| meta.title.as_deref()),
            Some("Book A")
        );
    }

    #[test]
    fn sanitizes_custom_theme_colors_and_defaults_paper_preset() {
        assert_eq!(
            ReaderPreferences::default().paper_preset,
            PaperPreset::Default
        );
        let prefs = ReaderPreferences {
            paper_preset: PaperPreset::Custom,
            custom_theme_colors: CustomThemeColors {
                bg_app: Some("#AABBCC".into()),
                bg_paper: Some("red; background:url(x)".into()),
                text_primary: Some("#12345".into()),
                text_accent: Some(" #2B5998 ".into()),
            },
            ..ReaderPreferences::default()
        }
        .sanitized();
        assert_eq!(prefs.paper_preset, PaperPreset::Custom);
        assert_eq!(prefs.custom_theme_colors.bg_app.as_deref(), Some("#aabbcc"));
        assert_eq!(prefs.custom_theme_colors.bg_paper, None);
        assert_eq!(prefs.custom_theme_colors.text_primary, None);
        assert_eq!(
            prefs.custom_theme_colors.text_accent.as_deref(),
            Some("#2b5998")
        );
    }

    #[test]
    fn oversized_state_write_rolls_back_in_memory_and_on_disk() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("state.json");
        let mut store = StateStore::load(path.clone());
        store
            .update_and_save(|s| s.set_theme(ThemeMode::Sepia))
            .unwrap();
        let before = fs::read(&path).unwrap();
        let result = store.update_and_save_relaxed(|s| {
            s.last_active_file = Some("a".repeat(MAX_STATE_FILE_BYTES as usize));
        });
        assert!(matches!(result, Err(CoreError::FileTooLarge { .. })));
        assert!(store.state().last_active_file.is_none());
        assert_eq!(fs::read(&path).unwrap(), before);
        let reopened = StateStore::load(path);
        assert_eq!(reopened.state().theme, ThemeMode::Sepia);
        assert!(reopened.save().is_ok());
    }

    #[test]
    fn legacy_large_state_recovers_read_only_without_replacing_the_original() {
        let tmp = TempDir::new().unwrap();
        let file = tmp.path().join("state.json");
        let mut state = PersistedState::default();
        state.set_theme(ThemeMode::Sepia);
        let mut bytes = serde_json::to_vec(&state).unwrap();
        bytes.resize(MAX_STATE_FILE_BYTES as usize + 1, b' ');
        fs::write(&file, &bytes).unwrap();
        let store = StateStore::load(file.clone());
        assert_eq!(store.state().theme, ThemeMode::Sepia);
        assert!(store.is_read_only());
        assert!(store.save().is_err());
        assert_eq!(fs::read(file).unwrap(), bytes);
    }

    #[test]
    fn oversized_state_file_marks_store_read_only_without_loading() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("reader-state.json");
        let file = fs::File::create(&state_file).unwrap();
        file.set_len(MAX_STATE_FILE_BYTES + 1).unwrap();
        drop(file);

        let store = StateStore::load(state_file);
        assert!(store.read_only_reason().is_some());
    }
}
