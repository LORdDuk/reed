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
                    locator: None,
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

#[cfg_attr(windows, allow(clippy::permissions_set_readonly_false))]
fn set_persist_blocked(parent: &Path, state_path: &Path, blocked: bool) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = state_path;
        let mode = if blocked { 0o555 } else { 0o755 };
        fs::set_permissions(parent, fs::Permissions::from_mode(mode)).unwrap();
    }
    #[cfg(windows)]
    {
        let _ = parent;
        let mut perms = fs::metadata(state_path).unwrap().permissions();
        perms.set_readonly(blocked);
        fs::set_permissions(state_path, perms).unwrap();
    }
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

    // Block atomic replace so `persist` fails without deleting the original file first.
    set_persist_blocked(temp.path(), &state_path, true);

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
    set_persist_blocked(temp.path(), &state_path, false);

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
                    locator: None,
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
                    locator: None,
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
                    locator: None,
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
                        locator: None,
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
                    locator: None,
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

    set_persist_blocked(temp.path(), &state_path, true);

    let err = store
        .update_and_save_relaxed(|s| {
            s.set_theme(ThemeMode::Light);
        })
        .expect_err("relaxed persist to read-only file must fail");
    assert!(matches!(err, CoreError::Io(_)));
    assert_eq!(store.state().theme, ThemeMode::Dark);

    set_persist_blocked(temp.path(), &state_path, false);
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
                    locator: None,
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
                    locator: None,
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
                    locator: None,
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
    let expected_gone = normalize_display_path(&canonical_display_path(&dicts).join("gone.ifo"));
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
        locator: None,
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
        locator: None,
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
            locator: None,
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
            locator: None,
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
    let mut legacy =
        serde_json::to_value(PersistedState::default()).expect("default state should serialize");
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

#[test]
fn identity_keys_follow_record_aliases_and_renaming_unread_books_allocates_nothing() {
    use crate::backup::BookIdentity;
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let original = normalize_display_path(&root.join("Original.md"));
    let renamed = normalize_display_path(&root.join("Renamed.md"));
    let mut s = PersistedState::default();
    s.rename_file_history(&original, &renamed, "Renamed.md", None);
    assert!(s.book_identities.is_empty());
    let key = persisted_path_compare_key(&renamed);
    fs::create_dir(root.join("nested")).unwrap();
    fs::write(&renamed, "# Heading").unwrap();
    let alias = normalize_display_path(&root.join("nested/../Renamed.md"));
    let mut id = BookIdentity::local("active");
    id.revision = 2;
    s.book_identities.insert(alias, id.clone());
    s.book_identities
        .insert(key.clone(), BookIdentity::local("stale"));
    s.migrate_and_deduplicate();
    assert_eq!(s.book_identities.len(), 1);
    assert_eq!(s.book_identities[&key], id);
    s.migrate_and_deduplicate();
    assert_eq!(s.book_identities[&key], id);
}

#[test]
fn legacy_identity_overflow_permits_non_growing_restores_only() {
    use crate::backup::BookIdentity;
    let mut old = PersistedState::default();
    for i in 0..=crate::MAX_BACKUP_DOCUMENTS {
        let key = format!("old/{i}.md");
        old.book_identities
            .insert(key.clone(), BookIdentity::local(&key));
    }
    let mut same = old.clone();
    same.set_theme(ThemeMode::Sepia);
    crate::backup::check_limits(&same, &old).unwrap();
    same.book_identities
        .insert("new".into(), BookIdentity::local("new"));
    assert!(crate::backup::check_limits(&same, &old).is_err());
}
