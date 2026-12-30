use super::*;
use reader_core::{MAX_OPENED_WORKSPACES, MAX_SHELF_FILES};

fn test_state(root: &Path) -> (AppState, PathBuf, PathBuf) {
    let ws = root.join("vault");
    fs::create_dir_all(&ws).unwrap();
    let a = ws.join("a.md");
    let b = ws.join("b.md");
    for path in [&a, &b] {
        fs::write(path, "# Apple\n\nHello world").unwrap();
    }
    let state = AppState::new(root.join("state.json"));
    open_workspace_internal(&ws, None, &state).unwrap();
    (state, a, b)
}
pub(super) fn note(path: &Path, state: &AppState) -> Annotation {
    create_annotation_impl(
        &path.to_string_lossy(),
        AnnotationAnchor {
            section_id: None,
            exact: "Hello".into(),
            prefix: "".into(),
            suffix: " world".into(),
            source_line: 3,
            section_index: None,
            heading_title: None,
            heading_id: None,
        },
        HighlightColor::Yellow,
        "First note".into(),
        state,
    )
    .unwrap()
}

#[test]
fn backup_ambiguous_and_unconfirmed_targets_receive_nothing() {
    let temp = TempDir::new().unwrap();
    let (source, a, _) = test_state(&temp.path().join("source"));
    let (dest, target, _) = test_state(&temp.path().join("dest"));
    note(&a, &source);
    let mut bundle = build_sync_backup_bundle(&source).unwrap();
    bundle.documents[0].relative_hint.clear();
    bundle.theme = ThemeMode::Sepia;
    let before = dest.session.lock().unwrap().store.state().theme;
    let cancelled = apply_sync_backup_with_confirmation(bundle.clone(), &dest, |prompt| {
        assert!(prompt.contains("a.md") && prompt.contains("dest"));
        false
    })
    .unwrap();
    assert!(cancelled.is_none());
    assert_eq!(dest.session.lock().unwrap().store.state().theme, before);
    assert!(dest.annotations.list(&target).unwrap().is_empty());

    let mut same_name = bundle.documents[0].clone();
    same_name.doc_path = "some-other-directory/a.md".into();
    same_name.annotations[0].id = "other".into();
    bundle.documents.push(same_name);
    let stats = apply_sync_backup_with_confirmation(bundle, &dest, |_| panic!("ambiguous match"))
        .unwrap()
        .unwrap();
    assert_eq!(
        (stats.restored_documents, stats.unmatched_documents),
        (0, 2)
    );
    assert!(dest.annotations.list(&target).unwrap().is_empty());
}

#[test]
fn backup_preserves_conflicts_and_retries_without_duplicates() {
    for delta in [0, 1] {
        let temp = TempDir::new().unwrap();
        let (state, a, _) = test_state(temp.path());
        let first = note(&a, &state);
        let mut bundle = build_sync_backup_bundle(&state).unwrap();
        let remote = &mut bundle.documents[0].annotations[0];
        remote.note = "other edit".into();
        remote.updated_at += delta;
        let stats = apply_sync_backup_bundle(bundle.clone(), &state).unwrap();
        assert_eq!((stats.merged_annotations, stats.conflict_copies), (1, 1));
        let again = apply_sync_backup_bundle(bundle, &state).unwrap();
        assert_eq!(
            (again.merged_annotations, again.skipped_annotations),
            (0, 1)
        );
        let annotations = state.annotations.list(&a).unwrap();
        assert_eq!(annotations.len(), 2);
        assert!(annotations.iter().any(|a| a.note == first.note));
        assert!(annotations.iter().any(|a| a.note == "other edit"));
    }
}

#[test]
fn backup_preflight_rejects_overflow_before_any_document_is_written() {
    let tmp = TempDir::new().unwrap();
    let (state, a, b) = test_state(&tmp.path().join("source"));
    let (dest, a2, b2) = test_state(&tmp.path().join("restored"));
    let first = note(&a, &state);
    let batch: Vec<_> = (0..500)
        .map(|i| Annotation {
            id: format!("incoming-{i}"),
            ..first.clone()
        })
        .collect();
    state
        .annotations
        .merge_annotations_with_root(&b, None, &batch)
        .unwrap();
    note(&b2, &dest);
    let json = serde_json::to_string_pretty(&build_sync_backup_bundle(&state).unwrap()).unwrap();
    assert!(json.len() < MAX_BACKUP_BYTES);
    let err = apply_sync_backup_bundle(serde_json::from_str(&json).unwrap(), &dest).unwrap_err();
    assert!(err.contains("500"), "{err}");
    let reopened = AppState::new(tmp.path().join("restored/state.json"));
    open_workspace_internal(&tmp.path().join("restored/vault"), None, &reopened).unwrap();
    assert_eq!(
        list_annotations_impl(&a2.to_string_lossy(), &reopened)
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        list_annotations_impl(&b2.to_string_lossy(), &reopened)
            .unwrap()
            .len(),
        1
    );
}

fn import(state: &AppState, paths: Vec<PathBuf>) -> Result<OpenTargetResponse, String> {
    open_authorized_target_with_stamp(
        state.authorize_targets(paths),
        state.register_request(None, None),
        Some(OpenTargetMode::Import),
        state,
    )
}

#[test]
fn full_shelf_allows_temporary_browsing_and_folder_promotion() {
    let temp = TempDir::new().unwrap();
    let state = AppState::new(temp.path().join("shelf.json"));
    let folder = temp.path().join("books");
    fs::create_dir(&folder).unwrap();
    let books: Vec<_> = (0..MAX_SHELF_FILES)
        .map(|n| {
            let path = folder.join(format!("book-{n}.md"));
            fs::write(&path, "# Chapter").unwrap();
            path
        })
        .collect();
    for batch in books.chunks(MAX_PICK_ITEMS) {
        import(&state, batch.to_vec()).unwrap();
    }
    assert_eq!(state.get_workspaces().len(), MAX_SHELF_FILES);
    let extra = temp.path().join("extra.md");
    fs::write(&extra, "# Temporary").unwrap();
    let opened = open_authorized_target_with_stamp(
        state.authorize_targets(vec![extra.clone()]),
        state.register_request(None, None),
        Some(OpenTargetMode::Browse),
        &state,
    )
    .unwrap();
    assert_eq!(opened.document.unwrap().title, "Temporary");
    assert_eq!(opened.workspaces.len(), MAX_SHELF_FILES);
    assert!(add_to_shelf_with_stamp(
        &extra.to_string_lossy(),
        state.register_request(None, None),
        &state
    )
    .is_err());
    let promoted = import(&state, vec![folder]).unwrap();
    assert_eq!(promoted.workspaces.len(), 1);
    assert_eq!(promoted.workspaces[0].kind, WorkspaceKind::Folder);
    assert_eq!(promoted.workspaces[0].file_count, MAX_SHELF_FILES);
    assert_eq!(import(&state, vec![extra]).unwrap().workspaces.len(), 2);
}

#[test]
fn a_hundred_books_and_portable_folders_survive_restart_and_watcher_limits() {
    let temp = TempDir::new().unwrap();
    let (state, a, _) = test_state(temp.path());
    set_annotation_storage_impl(AnnotationStorageMode::WorkspacePortable, &state).unwrap();
    note(&a, &state);
    let paths: Vec<_> = (0..101)
        .map(|n| {
            let path = temp.path().join(format!("{n}.md"));
            fs::write(&path, "# test").unwrap();
            path
        })
        .collect();
    let error = import(&state, paths.clone()).unwrap_err();
    assert!(error.contains("上限"));
    assert_eq!(state.get_workspaces().len(), 1);
    let result = import(&state, paths[..100].to_vec()).unwrap();
    assert_eq!(result.workspaces.len(), 101);
    assert_eq!(result.shelf_import.unwrap().added, 100);
    let repeated = import(
        &state,
        vec![
            paths[0].clone(),
            paths[0].clone(),
            temp.path().join("missing.md"),
        ],
    )
    .unwrap()
    .shelf_import
    .unwrap();
    assert_eq!(
        (
            repeated.requested,
            repeated.covered,
            repeated.added,
            repeated.failed
        ),
        (3, 2, 0, 1)
    );
    let last = paths[0].to_string_lossy();
    open_workspace_internal(&paths[0], None, &state).unwrap();
    save_reading_position_with_seq(
        &last,
        ReadingPosition {
            locator: None,
            scroll_top: 130.0,
            scroll_ratio: 0.63,
            active_heading_id: None,
            section_index: None,
            section_total: None,
            page_offset_ratio: None,
            updated_at: 1,
        },
        true,
        state.next_position_save_seq(),
        &state,
    )
    .unwrap();
    let fresh = AppState::new(temp.path().join("state.json"));
    let boot = bootstrap_session_with_samples(None, &fresh).unwrap();
    assert_eq!(boot.workspaces.len(), 101);
    assert_eq!(boot.active_position.unwrap().scroll_ratio, 0.63);
    let workspaces = fresh.get_workspaces();
    let first_canon = canonical_display_path(&paths[0]);
    let monitored = live_roots(&workspaces, None, Some(&first_canon));
    let ephemeral = monitored[0];
    let rest: Vec<_> = workspaces
        .iter()
        .filter(|w| w.snapshot.root_path != ephemeral.snapshot.root_path)
        .cloned()
        .collect();
    let with_temporary = live_roots(&rest, Some(ephemeral), Some(&first_canon));
    assert_eq!(with_temporary.len(), 20);
    assert!(std::ptr::eq(with_temporary[0], ephemeral));
    assert_eq!(
        live_roots(&[], Some(ephemeral), Some(&first_canon)).len(),
        1
    );
    assert!(live_roots(&[], Some(ephemeral), None).is_empty());
    assert_eq!(monitored.len(), 20);
    assert!(monitored[0].scope.allows_document(&first_canon));
    assert!(monitored
        .iter()
        .any(|ws| ws.snapshot.kind == WorkspaceKind::Folder));
    assert!(boot
        .workspaces
        .iter()
        .any(|w| w.kind == WorkspaceKind::Folder));
    assert!(boot.workspaces.iter().any(|w| w.display_name == "19.md"));
    assert!(!boot.workspaces.iter().any(|w| w.display_name == "100.md"));
    assert_eq!(build_sync_backup_bundle(&fresh).unwrap().documents.len(), 1);
    assert!(paths.iter().all(|path| path.exists()));
}

#[test]
fn folder_limit_is_independent_and_rejects_the_whole_overflowing_batch() {
    let temp = TempDir::new().unwrap();
    let state = AppState::new(temp.path().join("state.json"));
    let folders: Vec<_> = (0..=MAX_OPENED_WORKSPACES)
        .map(|i| {
            let p = temp.path().join(format!("folder-{i}"));
            fs::create_dir(&p).unwrap();
            p
        })
        .collect();
    assert!(import(&state, folders.clone())
        .unwrap_err()
        .contains("文件夹数量"));
    assert!(state.get_workspaces().is_empty());
    import(&state, folders[..MAX_OPENED_WORKSPACES].to_vec()).unwrap();
    let single = temp.path().join("independent.md");
    fs::write(&single, "# Independent").unwrap();
    import(&state, vec![single]).unwrap();
    assert!(import(&state, vec![folders[MAX_OPENED_WORKSPACES].clone()]).is_err());
    assert_eq!(state.get_workspaces().len(), MAX_OPENED_WORKSPACES + 1);
}

#[test]
fn offline_folder_keeps_its_catalog_entry_without_authorizing_reads_until_refresh() {
    let temp = TempDir::new().unwrap();
    let (source, a, _) = test_state(temp.path());
    set_annotation_storage_impl(AnnotationStorageMode::WorkspacePortable, &source).unwrap();
    let original = note(&a, &source);
    let folder = temp.path().join("vault");
    let detached = temp.path().join("offline");
    fs::rename(&folder, &detached).unwrap();
    let fresh = AppState::new(temp.path().join("state.json"));
    let boot = bootstrap_session_with_samples(None, &fresh).unwrap();
    assert!(boot.workspaces.is_empty());
    assert_eq!(boot.unavailable_targets.len(), 1);
    assert!(fresh.find_workspace_for_document(&a).is_none());
    fs::rename(&detached, &folder).unwrap();
    assert!(fresh.find_workspace_for_document(&a).is_none());
    let result =
        refresh_active_workspace_with_stamp(fresh.register_request(None, None), &fresh).unwrap();
    assert!(result.unavailable_targets.is_empty());
    assert_eq!(result.workspaces.len(), 1);
    assert_eq!(
        list_annotations_impl(&a.to_string_lossy(), &fresh).unwrap(),
        vec![original]
    );
}

#[test]
fn record_limits_reject_entire_writes_without_evicting_other_books() {
    let tmp = TempDir::new().unwrap();
    let (state, a, b) = test_state(tmp.path());
    let a = normalize_display_path(&canonical_display_path(&a));
    let b = normalize_display_path(&canonical_display_path(&b));
    let file = tmp.path().join("state.json");
    state
        .session
        .lock()
        .unwrap()
        .store
        .update_and_save(|s| {
            for i in 0..1000 {
                let path = if i == 0 {
                    b.clone()
                } else {
                    format!("{b}-{i}.md")
                };
                s.set_book_tags(&path, &["before".into()]);
                s.set_book_metadata(
                    &path,
                    BookCustomMeta {
                        title: Some("before".into()),
                        author: None,
                        description: None,
                    },
                );
                if i < 500 {
                    s.add_bookmark(
                        &path,
                        BookmarkEntry {
                            label: "note".into(),
                            id: format!("mark-{i}"),
                            scroll_top: 0.,
                            scroll_ratio: 0.1,
                            section_index: None,
                            heading_id: None,
                            page_number: None,
                            page_offset_ratio: None,
                            created_at: i + 1,
                        },
                    );
                }
            }
        })
        .unwrap();
    let before = fs::read(&file).unwrap();
    let mark = || NewBookmarkInput {
        label: "new".into(),
        scroll_top: 0.,
        scroll_ratio: 0.1,
        section_index: None,
        heading_id: None,
        page_number: None,
        page_offset_ratio: None,
    };
    assert!(add_bookmark_impl(&a, mark(), &state)
        .unwrap_err()
        .contains("500"));
    assert!(
        set_book_metadata_impl(&a, Some("new".into()), None, None, &state)
            .unwrap_err()
            .contains("1000")
    );
    assert!(set_book_tags_impl(&a, vec!["new".into()], &state).is_err());
    for paths in [[b.clone(), a.clone()], [a.clone(), b.clone()]] {
        assert!(
            batch_update_book_tags_impl(&paths, &["new".into()], &[], &state)
                .unwrap_err()
                .contains("1000")
        );
    }
    assert_eq!(fs::read(&file).unwrap(), before);
    let key = path_compare_key_local(&b);
    assert_eq!(
        state.session.lock().unwrap().store.state().book_tags[&key],
        ["before"]
    );
    assert_eq!(add_bookmark_impl(&b, mark(), &state).unwrap().len(), 2);
    set_book_metadata_impl(&b, Some("updated".into()), None, None, &state).unwrap();
    state
        .session
        .lock()
        .unwrap()
        .store
        .update_and_save(|s| {
            s.set_book_tags(&a, &["new".into()]);
            s.set_book_tags(&b, &[]);
        })
        .unwrap();
    let fresh = AppState::new(file);
    let lock = fresh.session.lock().unwrap();
    assert!(lock.store.get_bookmarks(&a).is_empty());
    assert_eq!(lock.store.get_bookmarks(&b).len(), 2);
    assert_eq!(
        lock.store.state().book_tags[&path_compare_key_local(&a)],
        ["new"]
    );
    assert_eq!(
        lock.store.state().book_metadata[&key].title.as_deref(),
        Some("updated")
    );
}

#[test]
fn detached_book_saves_progress_before_and_after_watcher_refresh() {
    let tmp = TempDir::new().unwrap();
    let (state, a, _) = test_state(tmp.path());
    let name = normalize_display_path(&canonical_display_path(&a));
    read_markdown_file_impl(&name, &state).unwrap();
    let save = |ratio| {
        save_reading_position_with_seq(
            &name,
            ReadingPosition {
                locator: None,
                scroll_top: 130.,
                scroll_ratio: ratio,
                active_heading_id: None,
                section_index: None,
                section_total: None,
                page_offset_ratio: None,
                updated_at: 1,
            },
            true,
            state.next_position_save_seq(),
            &state,
        )
        .unwrap()
    };
    save(0.25);
    let vault = tmp.path().join("vault");
    let offline = tmp.path().join("offline");
    fs::rename(&vault, &offline).unwrap();
    save(0.85);
    assert_eq!(
        state
            .session
            .lock()
            .unwrap()
            .store
            .get_position(&name)
            .unwrap()
            .scroll_ratio,
        0.85
    );
    refresh_shelf_with_stamp(state.register_request(None, None), &state, true).unwrap();
    save(0.90);
    assert!(!vault.exists());
    fs::rename(&offline, &vault).unwrap();
    let fresh = AppState::new(tmp.path().join("state.json"));
    assert_eq!(
        bootstrap_session_with_samples(None, &fresh)
            .unwrap()
            .active_position
            .unwrap()
            .scroll_ratio,
        0.90
    );
}

#[test]
fn reimport_and_refresh_restore_progress_without_restarting() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("return.md");
    fs::write(&path, "# A\n\nHello").unwrap();
    let name = normalize_display_path(&canonical_display_path(&path));
    let key = path_compare_key_local(&name);
    let file = tmp.path().join("state.json");
    let initial = AppState::new(file.clone());
    open_workspace_internal(&path, None, &initial).unwrap();
    save_reading_position_with_seq(
        &name,
        ReadingPosition {
            locator: None,
            scroll_top: 130.,
            scroll_ratio: 0.63,
            active_heading_id: None,
            section_index: None,
            section_total: None,
            page_offset_ratio: None,
            updated_at: 1,
        },
        true,
        initial.next_position_save_seq(),
        &initial,
    )
    .unwrap();
    close_workspace_root_with_stamp(
        &name,
        Some(&name),
        initial.register_request(None, None),
        &initial,
    )
    .unwrap();
    clear_recent_files_impl(&initial).unwrap();
    let state = AppState::new(file.clone());
    assert!(!bootstrap_session_with_samples(None, &state)
        .unwrap()
        .reading_progress
        .contains_key(&key));
    let response = import(&state, vec![path]).unwrap();
    assert!(response.position.is_none());
    assert_eq!(response.shelf_import.unwrap().reading_progress[&key], 0.63);
    let refreshed =
        refresh_active_workspace_with_stamp(state.register_request(None, None), &state).unwrap();
    assert_eq!(refreshed.reading_progress[&key], 0.63);
    assert_eq!(collect_reading_progress_map(&state)[&key], 0.63);
    let fresh = AppState::new(file);
    assert_eq!(
        bootstrap_session_with_samples(None, &fresh)
            .unwrap()
            .reading_progress[&key],
        0.63
    );
}

#[test]
fn promotion_then_refresh_preserves_active_document_and_resource_root() {
    let tmp = TempDir::new().unwrap();
    let state = AppState::new(tmp.path().join("state.json"));
    let dir = tmp.path().join("vault");
    let nested = dir.join("chapter");
    fs::create_dir_all(&nested).unwrap();
    fs::write(nested.join("p.png"), b"image data").unwrap();
    let path = nested.join("visible.md");
    fs::write(&path, "# Hello\n\n![test](p.png)").unwrap();
    let path = canonical_display_path(&path);
    let opened = open_workspace_internal(&path, None, &state).unwrap();
    assert!(opened.document.is_some());
    assert!(state.get_active_mdasset_scope().is_some());
    let imported = import(&state, vec![dir]).unwrap();
    assert!(contains_file(
        &imported.workspaces[0],
        &path.to_string_lossy()
    ));
    assert!(state.get_active_mdasset_scope().is_some());
    assert!(state.session.lock().unwrap().active_document_path.is_some());
    let refreshed =
        refresh_shelf_with_stamp(state.register_request(None, None), &state, true).unwrap();
    assert!(contains_file(
        &refreshed.workspaces[0],
        &path.to_string_lossy()
    ));
    assert!(state.get_active_mdasset_scope().is_some());
    assert!(state.session.lock().unwrap().active_document_path.is_some());
    refresh_active_workspace_with_stamp(state.register_request(None, None), &state).unwrap();
    let doc = refresh_active_document_with_stamp(
        &path.to_string_lossy(),
        None,
        state.register_request(None, None),
        &state,
    )
    .unwrap();
    assert_eq!(doc.html, opened.document.unwrap().html);
    let scope = state.get_active_mdasset_scope().unwrap();
    let asset = reader_core::workspace::read_scoped_asset_in_scope(&scope, "p.png").unwrap();
    assert_eq!(asset.bytes, b"image data");
}
#[test]
fn truncated_folder_never_hides_explicit_book_or_counts_it_as_covered() {
    let tmp = TempDir::new().unwrap();
    let folder = tmp.path().join("vault");
    let file = (0..14)
        .fold(folder.clone(), |dir, _| dir.join("d"))
        .join("deep.md");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "# Deep").unwrap();
    fs::write(folder.join("base.md"), "# First").unwrap();
    for (i, batches) in [
        vec![vec![file.clone()], vec![folder.clone()]],
        vec![vec![folder.clone()], vec![file.clone()]],
        vec![vec![folder.clone(), file.clone()]],
        vec![vec![file.clone(), folder.clone()]],
    ]
    .into_iter()
    .enumerate()
    {
        let path = tmp.path().join(format!("{i}.json"));
        let state = AppState::new(path.clone());
        for batch in batches {
            let count = batch.len();
            let result = import(&state, batch).unwrap().shelf_import.unwrap();
            assert_eq!((result.added, result.covered), (count, 0));
        }
        let fresh = AppState::new(path);
        let boot = bootstrap_session_with_samples(None, &fresh).unwrap();
        assert_eq!(boot.workspaces.len(), 2);
        assert!(boot.workspaces.iter().any(|ws| ws.truncated));
        let file_canon = normalize_display_path(&canonical_display_path(&file));
        assert!(boot
            .workspaces
            .iter()
            .any(|ws| contains_file(ws, &file_canon)));
        assert!(boot.unavailable_targets.is_empty());
        assert_eq!(
            import(&fresh, vec![file.clone()])
                .unwrap()
                .shelf_import
                .unwrap()
                .covered,
            1
        );
    }
}

#[test]
fn search_stop_only_invalidates_its_own_request() {
    let tmp = TempDir::new().unwrap();
    let root = canonical_display_path(tmp.path());
    let state = AppState::new(root.join("state.json"));
    let first = state.begin_search(Some("a".into())).unwrap();
    let second = state.begin_search(Some("b".into())).unwrap();
    state.finish_search(first);
    assert!(!state.cancel_search("a".into()));
    assert!(!state.cancel_search("early".into()));
    assert!(state.begin_search(Some("early".into())).is_err());
    assert_eq!(state.current_search_seq(), second);
    assert!(state.cancel_search("b".into()));
    assert_ne!(state.current_search_seq(), second);
    assert!(!state.cancel_search("b".into()));
    let third = state.begin_search(Some("c".into())).unwrap();
    state.finish_search(third);
    assert!(!state.cancel_search("c".into()));
    assert_eq!(state.current_search_seq(), third);
}

#[test]
fn search_early_stops_replays_dropped_commands_and_shutdown_are_isolated() {
    let tmp = TempDir::new().unwrap();
    let state = AppState::new(canonical_display_path(tmp.path()).join("state.json"));
    let seq = state.begin_search(Some("active".into())).unwrap();
    let old = crate::commands::knowledge::SearchGuard(&state, Some(seq));
    assert!(!state.cancel_search("early".into()));
    for _ in 0..200 {
        assert!(!state.cancel_search("repeat".into()));
    }
    for id in ["active", "early", "repeat"] {
        assert!(state.begin_search(Some(id.into())).is_err());
    }
    assert_eq!(state.current_search_seq(), seq);
    let next = state.begin_search(Some("next".into())).unwrap();
    drop(old);
    assert_eq!(state.current_search_seq(), next);
    assert!(state.begin_search(Some("active".into())).is_err());
    drop(crate::commands::knowledge::SearchGuard(&state, Some(next)));
    assert_ne!(state.current_search_seq(), next);
    assert!(!state.cancel_search("next".into()));
    let last = state.begin_search(None).unwrap();
    state.stop_searches(false);
    assert_ne!(state.current_search_seq(), last);
    let resumed = state.begin_search(Some("resumed".to_owned())).unwrap();
    state.stop_searches(true);
    assert_ne!(state.current_search_seq(), resumed);
    assert!(state.begin_search(None).is_err());
}

#[test]
fn skipped_paths_are_bounded_and_retries_stay_in_snapshot() {
    let tmp = TempDir::new().unwrap();
    let root = canonical_display_path(tmp.path());
    let state = AppState::new(root.join("state.json"));
    let folder = root.join("books");
    fs::create_dir(&folder).unwrap();
    for i in 0..101 {
        fs::write(folder.join(format!("bad-{i}.md")), "sample").unwrap();
    }
    fs::write(folder.join("other.md"), "sample").unwrap();
    let outside = root.join("outside.md");
    fs::write(&outside, "sample").unwrap();
    import(&state, vec![folder.clone()]).unwrap();
    for i in 0..101 {
        fs::remove_file(folder.join(format!("bad-{i}.md"))).unwrap();
    }
    let options = SearchOptions {
        query: "sample".into(),
        ..Default::default()
    };
    let result = search_workspace_impl(options.clone(), state.next_search_seq(), &state).unwrap();
    let wire = serde_json::to_value(&result).unwrap();
    assert_eq!(wire["skippedCount"], 101);
    assert_eq!(wire["skippedEntries"].as_array().unwrap().len(), 100);
    assert_eq!(wire["skippedEntries"][0]["reason"], "unreadable");
    let path = &result.coverage.skipped_entries[0].path;
    fs::write(path, "sample").unwrap();
    let retry = HashSet::from([
        path_compare_key_local(path),
        path_compare_key_local(&normalize_display_path(&outside)),
    ]);
    let result =
        search_selected_impl(options, state.next_search_seq(), &state, Some(&retry)).unwrap();
    assert_eq!(result.searched_files, 1);
    assert_eq!(&result.groups[0].path, path);
    assert_eq!(result.coverage.skipped_count, 0);
}

#[test]
fn single_folder_refresh_leaves_other_roots_untouched_and_reconnects_only_members() {
    let tmp = TempDir::new().unwrap();
    let root = canonical_display_path(tmp.path());
    let state = AppState::new(root.join("state.json"));
    let a = root.join("a");
    let b = root.join("b");
    for folder in [&a, &b] {
        fs::create_dir(folder).unwrap();
        fs::write(folder.join("book.md"), "book").unwrap();
    }
    import(&state, vec![a.clone(), b.clone()]).unwrap();
    let path = normalize_display_path(&canonical_display_path(&a));
    fs::rename(&a, root.join("gone")).unwrap();
    fs::write(b.join("new.md"), "abc").unwrap();
    let refresh = |root: &str| {
        refresh_selected(
            state.register_request(None, None),
            &state,
            false,
            Some(root),
        )
    };
    assert!(refresh(&normalize_display_path(&root)).is_err());
    let disconnected = refresh(&path).unwrap();
    assert_eq!(disconnected.unavailable_targets.len(), 1);
    assert_eq!(disconnected.workspaces[0].file_count, 1);
    let results = search_workspace_impl(
        SearchOptions {
            query: "book".into(),
            ..Default::default()
        },
        state.next_search_seq(),
        &state,
    )
    .unwrap();
    assert_eq!(results.coverage.offline_roots, vec![path.clone()]);
    fs::rename(root.join("gone"), &a).unwrap();
    let connected = refresh(&path).unwrap();
    assert!(connected.unavailable_targets.is_empty());
    assert_eq!(connected.workspaces.len(), 2);
    assert!(connected
        .workspaces
        .iter()
        .all(|ws| ws.file_count == 1 && ws.scanned_at > 0));
}

#[test]
fn search_reports_broken_documents_and_unsupported_formats_separately() {
    let tmp = TempDir::new().unwrap();
    let state = AppState::new(tmp.path().join("state.json"));
    let books = tmp.path().join("shelf");
    fs::create_dir(&books).unwrap();
    fs::write(books.join("good.md"), "# Example").unwrap();
    fs::write(books.join("broken.epub"), "invalid archive").unwrap();
    fs::write(books.join("comic.cbz"), "unsupported").unwrap();
    import(&state, vec![books]).unwrap();
    for (query, matched) in [("Example", 1), ("missing", 0)] {
        let response = search_workspace_impl(
            SearchOptions {
                query: query.into(),
                ..Default::default()
            },
            state.next_search_seq(),
            &state,
        )
        .unwrap();
        assert_eq!(
            (response.searched_files, response.matched_files),
            (1, matched)
        );
        assert_eq!(
            (
                response.skipped_unreadable_files,
                response.skipped_unsupported_files
            ),
            (1, 1)
        );
        assert_eq!(response.skipped_large_files + response.skipped_pdf_files, 0);
        assert!(!response.truncated);
    }
}

#[test]
fn same_path_backup_checks_content_legacy_documents_and_changes_during_confirmation() {
    let tmp = TempDir::new().unwrap();
    let (source, a, _) = test_state(tmp.path());
    note(&a, &source);
    let bundle = build_sync_backup_bundle(&source).unwrap();
    assert!(bundle.documents[0].content_sha256.is_some());
    let dest = AppState::new(tmp.path().join("other/state.json"));
    open_workspace_internal(a.parent().unwrap(), None, &dest).unwrap();
    let mut legacy = serde_json::to_value(&bundle).unwrap();
    legacy["documents"][0]
        .as_object_mut()
        .unwrap()
        .remove("contentSha256");
    let old = serde_json::from_value(legacy).unwrap();
    assert!(apply_sync_backup_with_confirmation(old, &dest, |prompt| {
        assert!(prompt.contains("无法自动核对内容") && prompt.contains("Hello"));
        false
    })
    .unwrap()
    .is_none());
    fs::write(&a, "# Other book").unwrap();
    assert!(
        apply_sync_backup_with_confirmation(bundle.clone(), &dest, |prompt| {
            assert!(prompt.contains("内容已变化") && prompt.contains("a.md"));
            false
        })
        .unwrap()
        .is_none()
    );
    assert!(
        apply_sync_backup_with_confirmation(bundle.clone(), &dest, |_| {
            fs::write(&a, "# Third book").unwrap();
            true
        })
        .is_err()
    );
    assert!(dest.annotations.list(&a).unwrap().is_empty());
    fs::write(&a, "# Apple\n\nHello world").unwrap();
    let stats =
        apply_sync_backup_with_confirmation(bundle, &dest, |_| panic!("identical document"))
            .unwrap()
            .unwrap();
    assert_eq!(stats.restored_documents, 1);
    assert_eq!(dest.annotations.list(&a).unwrap().len(), 1);
}
