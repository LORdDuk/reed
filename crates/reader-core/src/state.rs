use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::error::CoreError;
use crate::workspace::{path_compare_key, WorkspaceKind};

const STATE_SCHEMA_VERSION: u32 = 1;
const MAX_RECENT_FILES: usize = 15;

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
    pub updated_at: u64,
}

/// Full JSON-persisted reader state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedState {
    pub version: u32,
    pub theme: ThemeMode,
    #[serde(default)]
    pub preferences: ReaderPreferences,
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
        let target_key = path_compare_key(&path);

        self.last_active_file = Some(path.clone());
        self.recent_files
            .retain(|entry| path_compare_key(&entry.path) != target_key);

        self.recent_files.insert(
            0,
            RecentEntry {
                path,
                title,
                file_name,
                last_opened_at: now,
                workspace_kind: workspace_target.map(|t| t.kind),
                workspace_root: workspace_target.map(|t| t.path.clone()),
            },
        );
        self.recent_files.truncate(MAX_RECENT_FILES);
    }

    pub fn find_recent(&self, path: &str) -> Option<RecentEntry> {
        let key = path_compare_key(path);
        self.recent_files
            .iter()
            .find(|entry| path_compare_key(&entry.path) == key)
            .cloned()
    }

    pub fn save_position(&mut self, path: &str, mut position: ReadingPosition) {
        position.scroll_top = position.scroll_top.max(0.0);
        position.scroll_ratio = position.scroll_ratio.clamp(0.0, 1.0);
        if position.updated_at == 0 {
            position.updated_at = unix_timestamp_secs();
        }
        let key = path_compare_key(path);
        self.positions.insert(key, position);
    }

    pub fn get_position(&self, path: &str) -> Option<ReadingPosition> {
        let key = path_compare_key(path);
        self.positions.get(&key).cloned()
    }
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
        state.preferences = state.preferences.sanitized();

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
        Self::write_state_file(&self.state_file, &candidate)?;
        self.state = candidate;
        Ok(())
    }

    /// Persist current in-memory state to disk using `NamedTempFile::persist`.
    pub fn save(&self) -> Result<(), CoreError> {
        Self::write_state_file(&self.state_file, &self.state)
    }

    fn write_state_file(state_file: &Path, state: &PersistedState) -> Result<(), CoreError> {
        let parent = state_file
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        fs::create_dir_all(&parent)?;

        let payload = serde_json::to_string_pretty(state)?;
        let mut tmp = NamedTempFile::new_in(&parent)?;
        tmp.write_all(payload.as_bytes())?;
        tmp.as_file().sync_all()?;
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

        let pos = reloaded
            .get_position("c:/docs/intro.md")
            .expect("position exists");
        assert!((pos.scroll_top - 420.5).abs() < f64::EPSILON);
        assert!((pos.scroll_ratio - 1.0).abs() < f64::EPSILON);
        assert_eq!(pos.active_heading_id.as_deref(), Some("intro"));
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
}
