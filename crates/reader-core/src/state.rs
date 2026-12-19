use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::dialect::RawHtmlPolicy;
use crate::error::CoreError;
use crate::workspace::{
    canonical_display_path, is_unc_path, normalize_display_path, path_compare_key, WorkspaceKind,
};

const STATE_SCHEMA_VERSION: u32 = 1;
const MAX_RECENT_FILES: usize = 15;
const MAX_SAVED_POSITIONS: usize = 1_000;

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

/// Window close action preference when the user closes the main window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum CloseBehavior {
    #[default]
    Ask,
    MinimizeToTray,
    Exit,
}

/// Persisted typography preferences for the reader viewport.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReaderPreferences {
    pub font_size: u16,
    pub line_height: f64,
    pub content_width: u16,
}

impl Default for ReaderPreferences {
    fn default() -> Self {
        Self {
            font_size: 16,
            line_height: 1.85,
            content_width: 760,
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
        Self {
            font_size,
            line_height,
            content_width,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_offset_ratio: Option<f64>,
    pub updated_at: u64,
}

fn default_auto_check_updates() -> bool {
    true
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
    pub close_behavior: CloseBehavior,
    #[serde(default)]
    pub raw_html_policy: RawHtmlPolicy,
    #[serde(default = "default_auto_check_updates")]
    pub auto_check_updates: bool,
    pub last_target: Option<WorkspaceTarget>,
    pub last_active_file: Option<String>,
    pub recent_files: Vec<RecentEntry>,
    pub positions: HashMap<String, ReadingPosition>,
}

impl Default for PersistedState {
    fn default() -> Self {
        Self {
            version: STATE_SCHEMA_VERSION,
            theme: ThemeMode::System,
            preferences: ReaderPreferences::default(),
            close_behavior: CloseBehavior::Ask,
            raw_html_policy: RawHtmlPolicy::Omit,
            auto_check_updates: true,
            last_target: None,
            last_active_file: None,
            recent_files: Vec::new(),
            positions: HashMap::new(),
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

    pub fn set_close_behavior(&mut self, behavior: CloseBehavior) {
        self.close_behavior = behavior;
    }

    pub fn set_raw_html_policy(&mut self, policy: RawHtmlPolicy) {
        self.raw_html_policy = policy;
    }

    pub fn set_auto_check_updates(&mut self, enabled: bool) {
        self.auto_check_updates = enabled;
    }

    pub fn record_open_target(&mut self, target: WorkspaceTarget) {
        self.last_target = Some(target);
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
                path: normalized_path,
                title,
                file_name,
                last_opened_at: now,
                workspace_kind: workspace_target.map(|t| t.kind),
                workspace_root: normalized_root,
            },
        );
        self.recent_files.truncate(MAX_RECENT_FILES);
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

    pub fn migrate_and_deduplicate(&mut self) {
        self.preferences = self.preferences.sanitized();

        if let Some(target) = self.last_target.as_mut() {
            target.path = normalize_persisted_path(&target.path);
        }
        if let Some(active) = self.last_active_file.as_mut() {
            *active = normalize_persisted_path(active);
        }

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

        merged_recent.sort_by(|a, b| b.last_opened_at.cmp(&a.last_opened_at));
        merged_recent.truncate(MAX_RECENT_FILES);
        self.recent_files = merged_recent;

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
        self.positions = merged_positions;
        self.prune_positions();
    }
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
    position.page_offset_ratio = position
        .page_offset_ratio
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, 1.0));
    position
}

fn normalize_persisted_path(raw: &str) -> String {
    let stripped = normalize_display_path(Path::new(raw));
    let candidate = Path::new(&stripped);
    if !is_unc_path(candidate) && candidate.exists() {
        normalize_display_path(&canonical_display_path(candidate))
    } else {
        stripped
    }
}

fn persisted_path_compare_key(path: &str) -> String {
    path_compare_key(&normalize_persisted_path(path))
}

/// File-backed store managing theme, preferences, recent files, and per-file reading positions.
#[derive(Debug)]
pub struct StateStore {
    state_file: PathBuf,
    state: PersistedState,
}

impl StateStore {
    /// Load persisted state from `state_file`, falling back to defaults if missing or invalid.
    pub fn load(state_file: PathBuf) -> Self {
        let mut state = match fs::read_to_string(&state_file) {
            Ok(raw) => serde_json::from_str::<PersistedState>(&raw).unwrap_or_default(),
            Err(_) => PersistedState::default(),
        };
        state.migrate_and_deduplicate();

        Self { state_file, state }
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

    pub fn record_open_target(&mut self, target: WorkspaceTarget) {
        self.state.record_open_target(target);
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

    pub fn save_position(&mut self, path: &str, position: ReadingPosition) {
        self.state.save_position(path, position);
    }

    pub fn get_position(&self, path: &str) -> Option<ReadingPosition> {
        self.state.get_position(path)
    }

    /// Transactionally mutate a cloned state snapshot, persist to disk atomically, and commit in-memory only on success.
    pub fn update_and_save<F>(&mut self, mutate: F) -> Result<(), CoreError>
    where
        F: FnOnce(&mut PersistedState),
    {
        let mut candidate = self.state.clone();
        mutate(&mut candidate);
        Self::write_state_file(&self.state_file, &candidate, true)?;
        self.state = candidate;
        Ok(())
    }

    /// Transactionally mutate a cloned state snapshot and replace the state file atomically without forcing `sync_all`.
    pub fn update_and_save_relaxed<F>(&mut self, mutate: F) -> Result<(), CoreError>
    where
        F: FnOnce(&mut PersistedState),
    {
        let mut candidate = self.state.clone();
        mutate(&mut candidate);
        Self::write_state_file(&self.state_file, &candidate, false)?;
        self.state = candidate;
        Ok(())
    }

    /// Persist current in-memory state to disk using `NamedTempFile::persist`.
    pub fn save(&self) -> Result<(), CoreError> {
        Self::write_state_file(&self.state_file, &self.state, true)
    }

    fn write_state_file(
        state_file: &Path,
        state: &PersistedState,
        sync_disk: bool,
    ) -> Result<(), CoreError> {
        let parent = state_file
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        fs::create_dir_all(&parent)?;

        let payload = serde_json::to_string_pretty(state)?;
        let mut tmp = NamedTempFile::new_in(&parent)?;
        tmp.write_all(payload.as_bytes())?;
        if sync_disk {
            tmp.as_file().sync_all()?;
        }
        tmp.persist(state_file)
            .map_err(|err| CoreError::Io(err.error))?;
        Ok(())
    }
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
        let pos = reloaded
            .get_position(lookup_key)
            .expect("position exists");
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
            close_behavior: CloseBehavior::Ask,
            raw_html_policy: RawHtmlPolicy::Omit,
            auto_check_updates: true,
            last_target: Some(WorkspaceTarget {
                kind: WorkspaceKind::Folder,
                path: r"\\?\C:\Docs\".to_string(),
            }),
            last_active_file: Some(r"\\?\C:\Docs\Guide.md".to_string()),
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
                        scroll_top: 640.0,
                        scroll_ratio: 0.8,
                        active_heading_id: Some("latest".to_string()),
                        section_index: None,
                        page_offset_ratio: None,
                        updated_at: 300,
                    },
                ),
            ]),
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
        let alias_note = sub_dir.join("..").join("note.md").to_string_lossy().into_owned();

        let state_path = temp.path().join("alias-state.json");
        let legacy = PersistedState {
            version: 1,
            theme: ThemeMode::System,
            preferences: ReaderPreferences::default(),
            close_behavior: CloseBehavior::Ask,
            raw_html_policy: RawHtmlPolicy::Omit,
            auto_check_updates: true,
            last_target: None,
            last_active_file: None,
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
            reloaded.get_position(r"C:\Docs\Story.md").unwrap().scroll_top,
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

        let found_by_canonical = store.find_recent(&canonical_note).expect("find by canonical");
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
}
