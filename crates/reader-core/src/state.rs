mod migration;
mod reading;
mod shelf;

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
pub(crate) const MAX_SAVED_POSITIONS: usize = 1_000;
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
pub(crate) const MAX_READING_STATS_DAYS: usize = 36_525;
pub(crate) const MAX_READING_STATS_DOCS: usize = 1_000;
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locator: Option<Box<crate::ParagraphLocator>>,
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
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub book_identities: HashMap<String, crate::backup::BookIdentity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) restore_commit: Option<String>,
    /// Opaque per-book generation, committed together with remapped reading records.
    /// This local recovery marker is excluded from both sync formats.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub serial_commits: HashMap<String, String>,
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
            book_identities: HashMap::new(),
            restore_commit: None,
            serial_commits: HashMap::new(),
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
}

pub(crate) fn sanitize_bookmark_entry(mut entry: BookmarkEntry) -> BookmarkEntry {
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

pub(crate) fn dedup_and_bound_bookmarks(entries: Vec<BookmarkEntry>) -> Vec<BookmarkEntry> {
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

pub(crate) fn sanitize_book_custom_meta(meta: BookCustomMeta) -> BookCustomMeta {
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

pub(crate) fn sanitize_book_tags(tags: &[String]) -> Vec<String> {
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

pub(crate) fn is_valid_date_key(date_key: &str) -> bool {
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

pub(crate) fn sanitize_reading_position(mut position: ReadingPosition) -> ReadingPosition {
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
    position.locator = position
        .locator
        .and_then(|value| value.sanitize())
        .map(Box::new);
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
    pub(crate) state_file: PathBuf,
    state: PersistedState,
    pub(crate) read_only_reason: Option<String>,
    receipts: ReceiptState,
}

#[derive(Debug, PartialEq, Eq)]
enum ReceiptState {
    Trusted,
    Lost,
    AwaitingDurableCommit,
}

pub(crate) const MAX_STATE_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_LEGACY_STATE_BYTES: u64 = 2 * MAX_STATE_FILE_BYTES;

#[derive(Debug, Serialize)]
pub struct Capacity {
    pub used: u64,
    pub limit: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageUsage {
    pub folders: Capacity,
    pub files: Capacity,
    pub bookmarks: Capacity,
    pub book_tags: Capacity,
    pub book_metadata: Capacity,
    pub state_bytes: Capacity,
    pub read_only_reason: Option<String>,
}

impl StateStore {
    /// Count persisted shelf entries (including offline ones) using the write limits.
    pub fn storage_usage(&self) -> Result<StorageUsage, CoreError> {
        let bytes = match fs::metadata(&self.state_file) {
            Ok(meta) => meta.len(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
            Err(e) => return Err(e.into()),
        };
        let shelf = self.state.shelf_usage();
        let count = |used: usize, limit: usize| Capacity {
            used: used as u64,
            limit: limit as u64,
        };
        Ok(StorageUsage {
            folders: count(shelf.folders, MAX_OPENED_WORKSPACES),
            files: count(shelf.files, MAX_SHELF_FILES),
            bookmarks: count(self.state.bookmarks.len(), MAX_BOOKMARK_DOCS),
            book_tags: count(self.state.book_tags.len(), MAX_TAGGED_BOOKS),
            book_metadata: count(self.state.book_metadata.len(), MAX_CUSTOM_META_BOOKS),
            state_bytes: Capacity {
                used: bytes,
                limit: MAX_STATE_FILE_BYTES,
            },
            read_only_reason: self.read_only_reason.clone(),
        })
    }

    /// Load persisted state from `state_file`, falling back to defaults if missing or invalid.
    pub fn load(state_file: PathBuf) -> Self {
        Self::load_with_backup(state_file, backup_corrupt_state_file)
    }

    fn load_with_backup<F>(state_file: PathBuf, backup_fn: F) -> Self
    where
        F: FnOnce(&Path, &[u8]) -> Result<PathBuf, std::io::Error>,
    {
        let mut read_only_reason = None;
        let mut receipts = ReceiptState::Trusted;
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
                        receipts = ReceiptState::Lost;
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
            receipts,
        }
    }

    /// A backed-up but unreadable snapshot cannot tell a coordinated transaction
    /// whether its commit reached disk. A brand-new library can.
    pub fn loaded_corrupt_state(&self) -> bool {
        self.receipts != ReceiptState::Trusted
    }

    /// Call after checking both serial publication and annotation restore logs.
    /// Only a subsequent durable commit can establish a new set of receipts.
    pub fn finish_startup_recovery(&mut self) {
        if self.receipts == ReceiptState::Lost && !self.is_read_only() {
            self.receipts = ReceiptState::AwaitingDurableCommit;
        }
    }

    pub fn read_only_reason(&self) -> Option<&str> {
        self.read_only_reason.as_deref()
    }

    /// Preserve the on-disk state if a coordinated file transaction cannot be recovered.
    pub fn suspend_writes(&mut self, reason: &str) {
        self.read_only_reason
            .get_or_insert_with(|| reason.to_owned());
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only_reason.is_some()
    }

    pub(crate) fn ensure_writable(&self) -> Result<(), CoreError> {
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
        if sync_disk && self.receipts == ReceiptState::AwaitingDurableCommit {
            self.receipts = ReceiptState::Trusted;
        }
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

        // The shelf is included in every position or navigation commit. Encode
        // compact JSON once and keep the same durable replace and size checks.
        let payload = serde_json::to_vec(state)?;
        if payload.len() as u64 > MAX_STATE_FILE_BYTES {
            return Err(CoreError::FileTooLarge {
                path: normalize_display_path(state_file),
                size_bytes: payload.len() as u64,
                limit_bytes: MAX_STATE_FILE_BYTES,
            });
        }
        let mut tmp = NamedTempFile::new_in(&parent)?;
        tmp.write_all(&payload)?;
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
mod tests;
