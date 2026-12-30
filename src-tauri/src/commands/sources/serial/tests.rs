use super::*;
fn edition(dir: &Path, names: &[&str]) -> Prepared {
    let token = CancellationToken::new();
    let mut epub = EpubBuilder::new("series", "连载", None).unwrap();
    let mut chapters = vec![];
    for s in names {
        let id = hash(s.as_bytes());
        epub.add_stable_chapter(&id, s, s, &token).unwrap();
        chapters.push(Chapter {
            title: s.to_string(),
            summary: id.clone(),
            id,
        });
    }
    let bytes = epub.finish(None, &token).unwrap();
    Prepared {
        dir: dir.to_owned(),
        old: metadata(dir, META).ok(),
        meta: Meta {
            generation: String::new(),
            title: "连载".into(),
            source: "test".into(),
            origin: String::new(),
            digest: hash(&bytes),
            chapters,
        },
        bytes,
    }
}
#[test]
fn interrupted_import_or_update_restores_files_without_touching_the_shelf() {
    let temp = tempfile::tempdir().unwrap();
    let root = reader_core::canonical_display_path(temp.path());
    let dir = child(
        &child(&root, "sources-library").unwrap(),
        &format!("serial-{}", hash(b"partial")),
    )
    .unwrap();
    let state = AppState::new(root.join("state.json"));
    let token = CancellationToken::new();
    let stale = state.register_request(None, None);
    let current = state.register_request(None, None);
    let path = dir.join(filename("连载", Format::Epub));
    assert!(edition(&dir, &["a"])
        .publish(&token, stale, &state)
        .is_err());
    assert!(!path.exists() && !dir.join(META).exists() && !dir.join(JOURNAL).exists());
    edition(&dir, &["a"])
        .publish(&token, current, &state)
        .unwrap();
    let before = fs::read(&path).unwrap();
    let before_meta = fs::read(dir.join(META)).unwrap();
    assert!(edition(&dir, &["b", "a"])
        .publish(&token, stale, &state)
        .is_err());
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(fs::read(dir.join(META)).unwrap(), before_meta);
    assert!(!dir.join(JOURNAL).exists());
    let next = edition(&dir, &["b", "a"]);
    let generation = hash(b"another generation");
    let marker = serde_json::json!({
        "generation": generation, "title":"连载", "digest":next.meta.digest,
        "previous":next.old.unwrap().digest
    });
    // Crash after replacing the EPUB and before replacing the manifest.
    write(&dir, OLD, &before).unwrap();
    write(&dir, BACKUP, &before_meta).unwrap();
    write(&dir, JOURNAL, &serde_json::to_vec(&marker).unwrap()).unwrap();
    fs::write(&path, &next.bytes).unwrap();
    let reopened = AppState::new(root.join("state.json"));
    assert!(!reopened.session.lock().unwrap().store.is_read_only());
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(fs::read(dir.join(META)).unwrap(), before_meta);
    assert!(!dir.join(JOURNAL).exists());
    // Restart with only the metadata rename left to do.
    write(&dir, BACKUP, &before_meta).unwrap();
    write(&dir, JOURNAL, &serde_json::to_vec(&marker).unwrap()).unwrap();
    write(&dir, META, b"interrupted").unwrap();
    let _ = AppState::new(root.join("state.json"));
    assert_eq!(fs::read(dir.join(META)).unwrap(), before_meta);
    assert!(!dir.join(JOURNAL).exists());
    // An invalid backup must leave both files and the journal untouched.
    write(&dir, BACKUP, &before_meta).unwrap();
    write(&dir, OLD, b"truncated").unwrap();
    write(&dir, JOURNAL, &serde_json::to_vec(&marker).unwrap()).unwrap();
    let reopened = AppState::new(root.join("state.json"));
    assert!(reopened.session.lock().unwrap().store.is_read_only());
    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(dir.join(JOURNAL).exists());
}

#[test]
fn corrupt_state_does_not_roll_back_a_possibly_committed_import() {
    let tmp = tempfile::tempdir().unwrap();
    let root = reader_core::canonical_display_path(tmp.path());
    let dir = child(
        &child(&root, "sources-library").unwrap(),
        &format!("serial-{}", hash(b"ambiguous")),
    )
    .unwrap();
    let file = root.join("state.json");
    let state = AppState::new(file.clone());
    let token = CancellationToken::new();
    let publish = |names: &[&str]| {
        edition(&dir, names).publish_with_hooks(
            &token,
            state.register_request(None, None),
            &state,
            || {},
            |_| Err("busy".into()),
        )
    };
    publish(&["a"]).unwrap();
    let book = dir.join(filename("连载", Format::Epub));
    let committed = fs::read(&file).unwrap();
    let original = fs::read(&book).unwrap();
    fs::write(&file, "{partial").unwrap();
    let reopened = AppState::new(file.clone());
    assert!(reopened.session.lock().unwrap().store.is_read_only());
    assert!(dir.join(JOURNAL).is_file() && dir.join(META).is_file());
    assert_eq!(fs::read(&book).unwrap(), original);
    fs::write(&file, committed).unwrap();
    let recovered = AppState::new(file);
    assert!(!recovered.session.lock().unwrap().store.is_read_only());
    assert!(!dir.join(JOURNAL).exists());
    assert_eq!(fs::read(&book).unwrap(), original);
}

#[test]
fn remap_insertion_reorder_append_and_protect_removed_reading_records() {
    let tmp = tempfile::tempdir().unwrap();
    let root = reader_core::canonical_display_path(tmp.path());
    let dir = child(
        &child(&root, "sources-library").unwrap(),
        &format!("serial-{}", hash(b"series")),
    )
    .unwrap();
    let state = AppState::new(root.join("state.json"));
    let token = CancellationToken::new();
    let import = |names: &[&str]| {
        edition(&dir, names).publish(&token, state.register_request(None, None), &state)
    };
    let first = import(&["a", "b", "c"]).unwrap();
    let path = first.workspaces[0].root_path.clone();
    let first_id = reader_core::parse_epub_file(Path::new(&path), Some(1), None)
        .unwrap()
        .section
        .unwrap()
        .section_ids[1]
        .clone();
    state
        .session
        .lock()
        .unwrap()
        .store
        .update_and_save(|s| {
            s.save_position(
                &path,
                reader_core::ReadingPosition {
                    locator: None,
                    scroll_top: 15.,
                    scroll_ratio: 0.3,
                    active_heading_id: None,
                    section_index: Some(1),
                    section_total: Some(3),
                    page_offset_ratio: None,
                    updated_at: 1,
                },
            );
            s.add_bookmark(
                &path,
                reader_core::BookmarkEntry {
                    id: "bm".into(),
                    label: "bm".into(),
                    scroll_top: 0.,
                    scroll_ratio: 0.5,
                    section_index: Some(1),
                    heading_id: None,
                    page_number: None,
                    page_offset_ratio: None,
                    created_at: 5,
                },
            );
        })
        .unwrap();
    state
        .annotations
        .create(
            Path::new(&path),
            reader_core::AnnotationAnchor {
                section_id: Some(first_id.clone()),
                exact: "b".into(),
                prefix: String::new(),
                suffix: String::new(),
                source_line: 1,
                section_index: Some(1),
                heading_id: None,
                heading_title: None,
            },
            reader_core::HighlightColor::Yellow,
            "保留批注".into(),
        )
        .unwrap();
    // A failed journal unlink simulates process termination immediately after
    // committing state, before cleanup. The restarted reader must keep the new edition.
    edition(&dir, &["c", "x", "a", "b", "d"])
        .publish_with_hooks(
            &token,
            state.register_request(None, None),
            &state,
            || {},
            |_| Err(IO.into()),
        )
        .unwrap();
    assert!(dir.join(JOURNAL).exists());
    let restarted = AppState::new(root.join("state.json"));
    assert!(!dir.join(JOURNAL).exists());
    let committed = restarted.session.lock().unwrap();
    let meta = metadata(&dir, META).unwrap();
    assert_eq!(meta.chapters.len(), 5);
    assert_eq!(
        committed.store.state().serial_commits[&hash(b"series")],
        meta.generation
    );
    assert_eq!(
        committed.store.get_position(&path).unwrap().section_index,
        Some(3)
    );
    assert_eq!(
        committed.store.get_bookmarks(&path)[0].section_index,
        Some(3)
    );
    assert_eq!(
        restarted.annotations.list(Path::new(&path)).unwrap().len(),
        1
    );
    drop(committed);
    let session = state.session.lock().unwrap();
    let saved = session.store.state();
    assert_eq!(saved.get_position(&path).unwrap().section_index, Some(3));
    assert_eq!(saved.get_bookmarks(&path)[0].section_index, Some(3));
    drop(session);
    assert_eq!(
        reader_core::parse_epub_file(Path::new(&path), Some(3), None)
            .unwrap()
            .section
            .unwrap()
            .section_ids[3],
        first_id
    );
    assert!(import(&["c", "x", "a", "d"]).is_err());
    import(&["c", "b", "d"]).unwrap();
    let saved = fs::read(&path).unwrap();
    write(&dir, OLD, &saved).unwrap();
    write(&dir, BACKUP, &fs::read(dir.join(META)).unwrap()).unwrap();
    write(&dir, JOURNAL, b"pending").unwrap();
    fs::write(&path, b"interrupted").unwrap();
    let _reopened = AppState::new(root.join("state.json"));
    assert_eq!(saved, fs::read(&path).unwrap());
    assert!(!dir.join(JOURNAL).exists());
    let note = state
        .annotations
        .list(Path::new(&path))
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(note.note, "保留批注");
    assert_eq!(note.anchor.section_id.as_deref(), Some(first_id.as_str()));
}

// A request can be queued on the IPC thread before the worker acquires session.
fn position(index: usize) -> reader_core::ReadingPosition {
    reader_core::ReadingPosition {
        section_index: Some(index),
        section_total: Some(3),
        locator: None,
        scroll_top: 15.,
        scroll_ratio: 0.3,
        active_heading_id: None,
        page_offset_ratio: None,
        updated_at: 1,
    }
}

#[test]
fn delayed_save_cannot_undo_a_remapped_position_but_new_saves_work() {
    let tmp = tempfile::tempdir().unwrap();
    let root = reader_core::canonical_display_path(tmp.path());
    let dir = child(
        &child(&root, "sources-library").unwrap(),
        &format!("serial-{}", hash(b"seq")),
    )
    .unwrap();
    let state = AppState::new(root.join("state.json"));
    let token = CancellationToken::new();
    let res = edition(&dir, &["a", "b", "c"])
        .publish(&token, state.register_request(None, None), &state)
        .unwrap();
    let path = res.workspaces[0].root_path.clone();
    let save = |seq| {
        crate::commands::reader_session::save_reading_position_with_seq(
            &path,
            position(1),
            true,
            seq,
            &state,
        )
        .unwrap()
    };
    save(state.next_position_save_seq());
    let delayed = state.next_position_save_seq();
    assert!(res.shelf_import.unwrap().updated_path.is_none());
    let updated = edition(&dir, &["a", "added", "b", "c"])
        .publish(&token, state.register_request(None, None), &state)
        .unwrap();
    assert_eq!(
        updated.shelf_import.unwrap().updated_path.as_deref(),
        Some(path.as_str())
    );
    let read = || {
        state
            .session
            .lock()
            .unwrap()
            .store
            .get_position(&path)
            .unwrap()
            .section_index
    };
    assert_eq!(read(), Some(2));
    save(delayed);
    assert_eq!(read(), Some(2));
    assert_eq!(
        AppState::new(root.join("state.json"))
            .session
            .lock()
            .unwrap()
            .store
            .get_position(&path)
            .unwrap()
            .section_index,
        Some(2)
    );
    save(state.next_position_save_seq());
    assert_eq!(read(), Some(1));
}

#[test]
fn old_mixed_case_receipt_prevents_rollback_and_new_ids_are_lowercase() {
    let tmp = tempfile::tempdir().unwrap();
    let root = reader_core::canonical_display_path(tmp.path());
    let id = hash(b"cases");
    let upper = id.to_ascii_uppercase();
    let dir = child(
        &child(&root, "sources-library").unwrap(),
        &format!("serial-{id}"),
    )
    .unwrap();
    let file = root.join("state.json");
    let state = AppState::new(file.clone());
    let token = CancellationToken::new();
    edition(&dir, &["a"])
        .publish(&token, state.register_request(None, None), &state)
        .unwrap();
    let previous = metadata(&dir, META).unwrap().generation;
    edition(&dir, &["a", "b"])
        .publish_with_hooks(
            &token,
            state.register_request(None, None),
            &state,
            || {},
            |_| Err(IO.into()),
        )
        .unwrap();
    // Old Windows builds could leave two spellings for the very same directory.
    state
        .session
        .lock()
        .unwrap()
        .store
        .update_and_save(|s| {
            let current = s.serial_commits.insert(id.clone(), previous).unwrap();
            s.serial_commits.insert(upper.clone(), current);
        })
        .unwrap();
    assert!(dir.join(JOURNAL).exists());
    drop(state);
    let reopened = AppState::new(file);
    assert!(!reopened.session.lock().unwrap().store.is_read_only());
    assert_eq!(metadata(&dir, META).unwrap().chapters.len(), 2);
    assert!(!dir.join(JOURNAL).exists());
    assert!(!valid_id(&upper));
    assert!(valid_id(&id));
}

#[test]
fn missing_library_is_empty_but_unreadable_library_suspends_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = reader_core::canonical_display_path(tmp.path());
    let file = root.join("state.json");
    assert!(!AppState::new(file.clone())
        .session
        .lock()
        .unwrap()
        .store
        .is_read_only());
    fs::write(root.join("sources-library"), "not a directory").unwrap();
    let state = AppState::new(file.clone());
    assert!(state.session.lock().unwrap().store.is_read_only());
    assert!(!file.exists());
}

#[test]
fn newly_saved_position_blocks_a_removal_at_final_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let root = reader_core::canonical_display_path(tmp.path());
    let dir = child(
        &child(&root, "sources-library").unwrap(),
        &format!("serial-{}", hash(b"late")),
    )
    .unwrap();
    let file = root.join("state.json");
    let state = AppState::new(file.clone());
    let token = CancellationToken::new();
    let res = edition(&dir, &["a", "b", "c"])
        .publish(&token, state.register_request(None, None), &state)
        .unwrap();
    let path = &res.workspaces[0].root_path;
    let before = fs::read(path).unwrap();
    let before_meta = fs::read(dir.join(META)).unwrap();
    let update = edition(&dir, &["a", "c"]).publish_with_hooks(
        &token,
        state.register_request(None, None),
        &state,
        || {
            assert!(dir.join(JOURNAL).is_file());
            crate::commands::reader_session::save_reading_position_with_seq(
                path,
                position(1),
                true,
                state.next_position_save_seq(),
                &state,
            )
            .unwrap();
        },
        |_| panic!("a rejected update cannot be committed"),
    );
    assert_eq!(update.unwrap_err(), REVIEW);
    assert_eq!(fs::read(path).unwrap(), before);
    assert_eq!(fs::read(dir.join(META)).unwrap(), before_meta);
    assert!(!dir.join(JOURNAL).exists());
    let reopened = AppState::new(file);
    let session = reopened.session.lock().unwrap();
    assert_eq!(
        session.store.get_position(path).unwrap().section_index,
        Some(1)
    );
    assert!(!session.store.is_read_only());
}

#[test]
fn legacy_directory_and_path_alias_remap_bookmarks_and_locator_only_once() {
    let tmp = tempfile::tempdir().unwrap();
    let root = reader_core::canonical_display_path(tmp.path());
    let parent = child(&root, "sources-library").unwrap();
    let key = hash(b"old-directory");
    let name = format!("serial-{}", key.to_ascii_uppercase());
    let dir = child(&parent, &name).unwrap();
    let alias = child(&parent, "nested").unwrap().join("..").join(&name);
    let file = root.join("state.json");
    let state = AppState::new(file.clone());
    let token = CancellationToken::new();
    let res = edition(&dir, &["a", "b", "c"])
        .publish(&token, state.register_request(None, None), &state)
        .unwrap();
    assert_eq!(list(&root).unwrap()[0].key, key);
    let path = &res.workspaces[0].root_path;
    let id = section_id(&metadata(&dir, META).unwrap().chapters[1]);
    // Use the stable chapter ID even if an older client saved a stale ordinal.
    let mut p = position(0);
    p.locator = Some(Box::new(reader_core::ParagraphLocator {
        section_id: Some(id.clone()),
        exact: "b".into(),
        ..Default::default()
    }));
    state
        .session
        .lock()
        .unwrap()
        .store
        .update_and_save(|s| {
            s.save_position(path, p);
            s.add_bookmark(
                path,
                reader_core::BookmarkEntry {
                    id: "mark".into(),
                    label: "b".into(),
                    scroll_top: 0.,
                    scroll_ratio: 0.5,
                    section_index: Some(1),
                    heading_id: None,
                    page_number: None,
                    page_offset_ratio: None,
                    created_at: 5,
                },
            );
        })
        .unwrap();
    for _ in 0..2 {
        let updated = edition(&alias, &["new", "a", "b", "c"])
            .publish(&token, state.register_request(None, None), &state)
            .unwrap();
        assert_eq!(
            updated.shelf_import.unwrap().updated_path.as_ref(),
            Some(path)
        );
    }
    let restarted = AppState::new(file);
    let session = restarted.session.lock().unwrap();
    let s = session.store.state();
    assert_eq!(s.serial_commits.len(), 1);
    assert!(s.serial_commits.contains_key(&key));
    assert_eq!(s.get_bookmarks(path)[0].section_index, Some(2));
    let p = s.get_position(path).unwrap();
    assert_eq!((p.section_index, p.section_total), (Some(2), Some(4)));
    let locator = p.locator.unwrap();
    assert_eq!(locator.section_id, Some(id));
    assert_eq!(locator.book_ratio, 2.3 / 4.);
}
