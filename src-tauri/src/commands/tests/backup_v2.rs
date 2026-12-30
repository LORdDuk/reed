use super::restore_and_shelf::note;
use super::*;
use crate::commands::backup::{
    self, BackupPreview, BackupSelection, Decision, MatchKind, SelectionItem,
};
use reader_core::backup::{Bundle, Section};
use std::collections::BTreeSet;

fn all() -> BTreeSet<Section> {
    use Section::*;
    [
        Preferences,
        Annotations,
        Bookmarks,
        BookTags,
        BookMetadata,
        Favorites,
        Positions,
        ReadingStats,
    ]
    .into()
}

fn reader(dir: &Path) -> (AppState, PathBuf) {
    let shelf = dir.join("books");
    fs::create_dir_all(&shelf).unwrap();
    let path = shelf.join("one.md");
    fs::write(&path, "# Hello world").unwrap();
    let state = AppState::new(dir.join("state.json"));
    open_workspace_internal(&shelf, None, &state).unwrap();
    (state, path)
}

fn position(ratio: f64) -> ReadingPosition {
    ReadingPosition {
        locator: None,
        scroll_top: 25.,
        scroll_ratio: ratio,
        active_heading_id: None,
        section_index: Some(1),
        section_total: Some(4),
        page_offset_ratio: None,
        updated_at: 165,
    }
}

fn mark(i: usize) -> BookmarkEntry {
    BookmarkEntry {
        id: format!("bookmark-{i}"),
        label: format!("line {i}"),
        scroll_top: 12.,
        scroll_ratio: 0.5,
        section_index: Some(0),
        heading_id: None,
        page_number: None,
        page_offset_ratio: None,
        created_at: 10,
    }
}

fn review(state: &AppState, data: &[u8]) -> BackupPreview {
    backup::preview(data, backup::begin_preview(state), state).unwrap()
}

fn choose(review: &BackupPreview, decision: Decision) -> BackupSelection {
    BackupSelection {
        token: review.token,
        sections: review.sections.clone(),
        documents: review
            .documents
            .iter()
            .map(|d| SelectionItem {
                index: d.index,
                target: d.target.unwrap(),
                decision,
            })
            .collect(),
    }
}

#[test]
fn source_credentials_do_not_enter_state_or_either_backup_format() {
    use reed_sources::{
        CredentialChange, SourceConfig, SourceCredentials, SourceKind, SourceRegistry,
    };
    let tmp = TempDir::new().unwrap();
    let root = canonical_display_path(tmp.path());
    let (state, _) = reader(&root);
    let registry = SourceRegistry::new(root.clone());
    registry
        .save_with_auth(
            SourceConfig {
                id: "example".into(),
                name: "private-source-name".into(),
                kind: SourceKind::Opds,
                base_url: "https://catalog.test/".into(),
                allow_lan: false,
                rule: None,
            },
            CredentialChange::Session {
                credentials: SourceCredentials::Basic {
                    username: "secret-user-value".into(),
                    password: "secret-password-value".into(),
                },
            },
        )
        .unwrap();
    state
        .session
        .lock()
        .unwrap()
        .store
        .update_and_save(|s| s.set_theme(ThemeMode::Sepia))
        .unwrap();
    for payload in [
        fs::read(root.join("state.json")).unwrap(),
        serde_json::to_vec(&build_sync_backup_bundle(&state).unwrap()).unwrap(),
        backup::build_v2(&state, all()).unwrap().encode().unwrap(),
    ] {
        let json = String::from_utf8(payload).unwrap();
        for marker in [
            "secret-user-value",
            "secret-password-value",
            "private-source-name",
            "catalog.test",
        ] {
            assert!(!json.contains(marker));
        }
    }
}

#[test]
fn v2_roundtrip_every_section_and_portable_notes_twice() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let (source, book) = reader(&root.join("src"));
    let (dest, to) = reader(&root.join("dst"));
    let path = normalize_display_path(&book);
    let target = normalize_display_path(&to);
    let key = path_compare_key_local(&target);
    note(&book, &source);
    source
        .session
        .lock()
        .unwrap()
        .store
        .update_and_save(|s| {
            s.set_theme(ThemeMode::Sepia);
            s.set_raw_html_policy(RawHtmlPolicy::Sanitized);
            s.set_book_tags(&path, &["tag".into()]);
            s.set_book_metadata(
                &path,
                BookCustomMeta {
                    author: Some("author".into()),
                    ..Default::default()
                },
            );
            s.add_bookmark(&path, mark(1));
            s.toggle_favorite(path.clone(), "favorite".into(), "one.md".into(), None);
            s.save_position(&path, position(0.63));
            s.record_reading_time(&path, "2026-12-28", 42);
        })
        .unwrap();
    dest.session
        .lock()
        .unwrap()
        .store
        .update_and_save(|s| s.set_annotation_storage(AnnotationStorageMode::WorkspacePortable))
        .unwrap();
    let bundle = backup::build_v2(&source, all()).unwrap();
    let identity = bundle.documents[0].identity.book_id.clone();
    let data = bundle.encode().unwrap();
    let text = std::str::from_utf8(&data).unwrap();
    for forbidden in [
        "rawHtmlPolicy",
        "closeBehavior",
        "annotationStorage",
        "dictionaryPath",
        "openedTargets",
    ] {
        assert!(!text.contains(forbidden));
    }
    let before = fs::read(root.join("dst/state.json")).unwrap();
    let view = review(&dest, &data);
    assert_eq!(view.documents[0].kind, MatchKind::Relocated);
    assert_eq!(view.documents[0].added_annotations, 1);
    assert_eq!(view.documents[0].parts.len(), 7);
    assert_eq!(fs::read(root.join("dst/state.json")).unwrap(), before);
    assert!(!root.join("dst/books/.reed").exists());
    assert!(backup::apply(choose(&view, Decision::Automatic), &dest).is_err());
    assert_eq!(fs::read(root.join("dst/state.json")).unwrap(), before);
    for first in [true, false] {
        let view = review(&dest, &data);
        let result = backup::apply(choose(&view, Decision::KeepLocal), &dest).unwrap();
        assert_eq!(result.summary.merged_annotations, usize::from(first));
        assert_eq!(
            view.documents[0].existing_parts.len(),
            if first { 0 } else { 7 }
        );
        assert_eq!(result.changed_positions.len(), usize::from(first));
        assert_eq!(result.shelf.workspaces.len(), 1);
        assert_eq!(result.shelf.reading_progress[&key], (1. + 0.63) / 4.);
        assert_eq!(result.favorite_files[0].path, target);
        assert_eq!(result.book_tags[&key], ["tag"]);
        assert_eq!(result.book_metadata[&key].author.as_deref(), Some("author"));
        assert_eq!(result.reading_stats.total_seconds, 42);
        let usage = dest.session.lock().unwrap().store.storage_usage().unwrap();
        assert_eq!((usage.folders.used, usage.folders.limit), (1, 20));
        assert_eq!((usage.files.used, usage.files.limit), (0, 1000));
        assert_eq!((usage.bookmarks.used, usage.bookmarks.limit), (1, 500));
        assert_eq!((usage.book_tags.used, usage.book_tags.limit), (1, 1000));
        assert_eq!(
            (usage.book_metadata.used, usage.book_metadata.limit),
            (1, 1000)
        );
        assert_eq!(
            usage.state_bytes.used,
            fs::metadata(root.join("dst/state.json")).unwrap().len()
        );
        assert_eq!(usage.state_bytes.limit, 16 * 1024 * 1024);
        assert_eq!(list_annotations_impl(&target, &dest).unwrap().len(), 1);
        assert_eq!(
            backup::build_v2(&dest, all()).unwrap().documents[0]
                .identity
                .book_id,
            identity
        );
    }
    let reopened = AppState::new(root.join("dst/state.json"));
    let session = reopened.session.lock().unwrap();
    let actual = session.store.state();
    assert_eq!(actual.theme, ThemeMode::Sepia);
    assert_eq!(actual.raw_html_policy, RawHtmlPolicy::Omit);
    assert_eq!(
        actual.annotation_storage,
        AnnotationStorageMode::WorkspacePortable
    );
    assert_eq!(actual.bookmarks[&key], vec![mark(1)]);
    assert_eq!(actual.book_tags[&key], ["tag"]);
    assert_eq!(actual.book_metadata[&key].author.as_deref(), Some("author"));
    assert_eq!(actual.favorite_files.len(), 1);
    assert_eq!(actual.favorite_files[0].path, target);
    assert_eq!(actual.positions[&key], position(0.63));
    assert_eq!(actual.reading_stats.document_seconds[&key], 42);
    assert_eq!(actual.reading_stats.total_seconds, 42);
    assert_eq!(actual.reading_stats.daily_seconds["2026-12-28"], 42);
}

#[test]
fn v1_preview_legacy_cancel_replaced_and_invalid_preview_tokens() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let (state, a) = reader(&root);
    note(&a, &state);
    let mut v1 = build_sync_backup_bundle(&state).unwrap();
    v1.documents[0]
        .content_sha256
        .as_mut()
        .unwrap()
        .make_ascii_uppercase();
    let legacy = review(&state, &serde_json::to_vec(&v1).unwrap());
    assert_eq!(legacy.documents[0].kind, MatchKind::Exact);
    assert!(backup::cancel(legacy.token, &state));
    v1.documents[0].content_sha256 = None;
    v1.theme = ThemeMode::Sepia;
    let data = serde_json::to_vec(&v1).unwrap();
    let before = fs::read(root.join("state.json")).unwrap();
    let old = review(&state, &data);
    let view = review(&state, &data);
    assert_eq!(view.version, 1);
    assert_eq!(view.documents[0].kind, MatchKind::Unknown);
    assert!(!backup::cancel(old.token, &state));
    assert!(backup::apply(choose(&old, Decision::UseBackup), &state).is_err());
    assert!(backup::cancel(view.token, &state));
    assert!(backup::apply(choose(&view, Decision::UseBackup), &state).is_err());
    assert_eq!(fs::read(root.join("state.json")).unwrap(), before);
    let accepted = review(&state, &data);
    let result = backup::apply(choose(&accepted, Decision::KeepLocal), &state).unwrap();
    assert_eq!(result.summary.theme, ThemeMode::Sepia);
    assert_eq!(result.summary.merged_annotations, 0);
    assert!(backup::apply(choose(&accepted, Decision::KeepLocal), &state).is_err());
}

#[test]
fn no_annotation_records_partial_restore_and_changed_target_guard() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let (state, path) = reader(&root);
    let name = normalize_display_path(&path);
    let key = path_compare_key_local(&name);
    state
        .session
        .lock()
        .unwrap()
        .store
        .update_and_save(|s| {
            s.set_book_tags(&name, &["Keep".into()]);
            s.save_position(&name, position(0.35));
        })
        .unwrap();
    let mut bundle =
        backup::build_v2(&state, [Section::BookTags, Section::Positions].into()).unwrap();
    assert!(bundle.preferences.is_none());
    assert!(bundle.reading_stats.is_none());
    assert_eq!(bundle.documents.len(), 1);
    bundle.documents[0].book_tags = vec!["New".into()];
    bundle.documents[0].position = Some(position(0.88));
    let data = bundle.encode().unwrap();
    let view = review(&state, &data);
    assert_eq!(view.documents[0].kind, MatchKind::Exact);
    assert!(view.documents[0].conflicts.contains(&Section::Positions));
    let mut only_tags = choose(&view, Decision::Automatic);
    only_tags.sections = [Section::BookTags].into();
    backup::apply(only_tags, &state).unwrap();
    {
        let locked = state.session.lock().unwrap();
        assert_eq!(locked.store.state().book_tags[&key], ["Keep", "New"]);
        assert_eq!(locked.store.state().positions[&key].scroll_ratio, 0.35);
    }
    let view = review(&state, &data);
    let before = fs::read(root.join("state.json")).unwrap();
    fs::write(&path, "# Other title").unwrap();
    assert!(backup::apply(choose(&view, Decision::UseBackup), &state).is_err());
    let changed = review(&state, &data);
    assert_eq!(changed.documents[0].kind, MatchKind::Revised);
    assert!(backup::apply(choose(&changed, Decision::Automatic), &state).is_err());
    assert_eq!(fs::read(root.join("state.json")).unwrap(), before);
    let accepted = review(&state, &data);
    backup::apply(choose(&accepted, Decision::UseBackup), &state).unwrap();
    assert_eq!(
        state.session.lock().unwrap().store.state().positions[&key].scroll_ratio,
        0.88
    );
}

#[test]
fn duplicate_book_names_relocation_and_manual_mapping_require_unique_destinations() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let (source, book) = reader(&root.join("src"));
    note(&book, &source);
    let mut bundle = backup::build_v2(&source, [Section::Annotations].into()).unwrap();
    let (dest, target) = reader(&root.join("dst"));
    let parent = target.parent().unwrap();
    let renamed = parent.join("renamed.md");
    fs::rename(&target, &renamed).unwrap();
    refresh_active_workspace_with_stamp(dest.register_request(None, None), &dest).unwrap();
    let moved = review(&dest, &bundle.encode().unwrap());
    assert_eq!(moved.documents[0].kind, MatchKind::Relocated);
    assert!(moved.targets[moved.documents[0].target.unwrap()].ends_with("renamed.md"));
    fs::create_dir_all(parent.join("first")).unwrap();
    fs::create_dir_all(parent.join("second")).unwrap();
    fs::write(parent.join("first/one.md"), "first").unwrap();
    fs::write(parent.join("second/one.md"), "second").unwrap();
    refresh_active_workspace_with_stamp(dest.register_request(None, None), &dest).unwrap();
    bundle.documents[0].content_sha256 = None;
    let mut second = bundle.documents[0].clone();
    second.identity.book_id = "second".into();
    second.doc_path = "second/one.md".into();
    bundle.documents.push(second);
    let data = bundle.encode().unwrap();
    let view = review(&dest, &data);
    assert_eq!(view.documents[0].kind, MatchKind::Ambiguous);
    assert!(view.documents[0].target.is_none());
    let target = view.documents[0].candidates[0];
    let select = |token, indices: Vec<usize>| BackupSelection {
        token,
        sections: [Section::Annotations].into(),
        documents: indices
            .into_iter()
            .map(|index| SelectionItem {
                index,
                target,
                decision: Decision::KeepLocal,
            })
            .collect(),
    };
    assert!(backup::apply(select(view.token, vec![0, 1]), &dest).is_err());
    assert!(dest
        .annotations
        .list(Path::new(&view.targets[target]))
        .unwrap()
        .is_empty());
    let result = backup::apply(select(review(&dest, &data).token, vec![1]), &dest).unwrap();
    assert_eq!(
        (
            result.summary.merged_annotations,
            result.summary.unmatched_documents
        ),
        (1, 1)
    );
}

#[test]
fn thousand_books_survive_roundtrip_and_overflow_is_rejected_without_eviction() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let shelf = root.join("books");
    fs::create_dir(&shelf).unwrap();
    let mut paths = Vec::new();
    for i in 0..1000 {
        let book = shelf.join(format!("item-{i:04}.md"));
        fs::write(&book, format!("# Book {i}")).unwrap();
        paths.push(normalize_display_path(&book));
    }
    let source = AppState::new(root.join("source.json"));
    open_workspace_internal(&shelf, None, &source).unwrap();
    source
        .session
        .lock()
        .unwrap()
        .store
        .update_and_save(|s| {
            for (index, path) in paths.iter().enumerate() {
                s.set_book_tags(path, &[format!("tag-{index}")]);
                s.save_position(path, position(0.42));
                if index < 500 {
                    s.add_bookmark(path, mark(index));
                }
            }
        })
        .unwrap();
    let bundle = backup::build_v2(
        &source,
        [Section::BookTags, Section::Bookmarks, Section::Positions].into(),
    )
    .unwrap();
    assert_eq!(bundle.documents.len(), 1000);
    let data = bundle.encode().unwrap();
    let target_file = root.join("dest.json");
    let dest = AppState::new(target_file.clone());
    open_workspace_internal(&shelf, None, &dest).unwrap();
    let view = review(&dest, &data);
    assert!(view.documents.iter().all(|d| d.kind == MatchKind::Exact));
    let queued = dest.next_position_save_seq();
    let restored = backup::apply(choose(&view, Decision::Automatic), &dest).unwrap();
    assert_eq!(restored.summary.restored_documents, 1000);
    assert_eq!(restored.changed_positions.len(), 1000);
    // A small FIFO of save sequence numbers loses the first books in this batch.
    super::super::reader_session::save_reading_position_with_seq(
        &restored.changed_positions[0],
        position(0.11),
        true,
        queued,
        &dest,
    )
    .unwrap();
    let live = AppState::new(target_file.clone());
    let lock = live.session.lock().unwrap();
    let src = source.session.lock().unwrap();
    assert_eq!(lock.store.state().bookmarks.len(), 500);
    assert_eq!(lock.store.state().book_tags.len(), 1000);
    assert_eq!(lock.store.state().bookmarks, src.store.state().bookmarks);
    assert_eq!(lock.store.state().book_tags, src.store.state().book_tags);
    assert_eq!(lock.store.state().positions, src.store.state().positions);
    drop(src);
    drop(lock);
    let before = fs::read(&target_file).unwrap();
    let mut extra = bundle;
    extra.documents.retain(|d| d.bookmarks.is_empty());
    extra.documents.truncate(1);
    extra.documents[0].bookmarks.push(mark(1001));
    let view = review(&dest, &extra.encode().unwrap());
    let result = backup::apply(choose(&view, Decision::UseBackup), &dest).unwrap_err();
    assert!(result.contains("500"), "{result}");
    assert_eq!(fs::read(target_file).unwrap(), before);
}

#[test]
fn rejects_undeclared_sections_and_tampered_selections() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let (state, path) = reader(&root);
    note(&path, &state);
    let data = backup::build_v2(&state, [Section::Annotations].into())
        .unwrap()
        .encode()
        .unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&data).unwrap();
    json["documents"][0]["bookTags"] = serde_json::json!(["unselected"]);
    assert!(Bundle::decode(&serde_json::to_vec(&json).unwrap()).is_err());
    assert!(Bundle::decode(b"{\"version\":22}").is_err());
    assert!(Bundle::decode(b"{").is_err());
    let before = fs::read(root.join("state.json")).unwrap();
    let mut bad = choose(&review(&state, &data), Decision::KeepLocal);
    bad.documents[0].target = usize::MAX;
    assert!(backup::apply(bad, &state).is_err());
    let mut bad = choose(&review(&state, &data), Decision::KeepLocal);
    bad.sections.insert(Section::Preferences);
    assert!(backup::apply(bad, &state).is_err());
    assert_eq!(fs::read(root.join("state.json")).unwrap(), before);
}

#[test]
fn renaming_a_book_then_reusing_its_path_keeps_distinct_ids() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let (state, a) = reader(&root);
    let name = normalize_display_path(&a);
    let b = a.with_file_name("two.md");
    let renamed = normalize_display_path(&b);
    state
        .session
        .lock()
        .unwrap()
        .store
        .update_and_save(|s| {
            s.set_book_tags(&name, &["first".into()]);
        })
        .unwrap();
    let first = backup::build_v2(&state, [Section::BookTags].into())
        .unwrap()
        .documents[0]
        .identity
        .book_id
        .clone();
    fs::rename(&a, &b).unwrap();
    fs::write(&a, "different book").unwrap();
    state
        .session
        .lock()
        .unwrap()
        .store
        .update_and_save(|s| {
            s.rename_file_history(&name, &renamed, "two.md", None);
            s.set_book_tags(&name, &["replacement".into()]);
        })
        .unwrap();
    refresh_active_workspace_with_stamp(state.register_request(None, None), &state).unwrap();
    let bundle = backup::build_v2(&state, [Section::BookTags].into()).unwrap();
    assert_eq!(bundle.documents.len(), 2);
    for row in bundle.documents {
        if row.book_tags == ["first"] {
            assert_eq!(row.identity.book_id, first);
            assert!(row.identity.known_paths.contains(&name));
        } else {
            assert_eq!(row.book_tags, ["replacement"]);
            assert_ne!(row.identity.book_id, first);
        }
    }
}

#[test]
fn missing_book_remains_unmatched_until_it_is_on_the_destination_shelf() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let (state, book) = reader(&root.join("source"));
    note(&book, &state);
    let data = backup::build_v2(&state, [Section::Annotations].into())
        .unwrap()
        .encode()
        .unwrap();
    let dest = AppState::new(root.join("dest/state.json"));
    let view = review(&dest, &data);
    assert!(view.targets.is_empty());
    assert_eq!(view.documents[0].kind, MatchKind::Unknown);
    assert!(view.documents[0].target.is_none());
    assert!(backup::cancel(view.token, &dest));
    assert!(!root.join("dest/state.json").exists());
    open_workspace_internal(&book, None, &dest).unwrap();
    let view = review(&dest, &data);
    assert_eq!(view.documents[0].kind, MatchKind::Exact);
    let restored = backup::apply(choose(&view, Decision::Automatic), &dest).unwrap();
    assert_eq!(restored.summary.merged_annotations, 1);
    assert_eq!(dest.annotations.list(&book).unwrap().len(), 1);
}

#[test]
fn manual_target_rechecks_conflicts_without_mutating_the_preview_or_state() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let (state, one) = reader(&root);
    let two = one.with_file_name("other.md");
    fs::write(&two, "other").unwrap();
    refresh_active_workspace_with_stamp(state.register_request(None, None), &state).unwrap();
    let other = normalize_display_path(&two);
    state
        .session
        .lock()
        .unwrap()
        .store
        .update_and_save(|s| {
            s.save_position(&normalize_display_path(&one), position(0.25));
            s.save_position(&other, position(0.75));
        })
        .unwrap();
    let data = backup::build_v2(&state, [Section::Positions].into())
        .unwrap()
        .encode()
        .unwrap();
    let before = fs::read(root.join("state.json")).unwrap();
    let view = review(&state, &data);
    let index = view
        .documents
        .iter()
        .find(|r| r.source_path != other)
        .unwrap()
        .index;
    let target = view.targets.iter().position(|p| p == &other).unwrap();
    let mapped = backup::review_target(view.token, index, target, &state).unwrap();
    assert_eq!(mapped.target, Some(target));
    assert_eq!(mapped.conflicts, [Section::Positions]);
    assert!(mapped.existing_parts.contains(&Section::Positions));
    assert!(backup::review_target(view.token, index, view.targets.len(), &state).is_err());
    assert!(backup::review_target(view.token, view.documents.len(), target, &state).is_err());
    assert_eq!(fs::read(root.join("state.json")).unwrap(), before);
    let mut auto = choose(&view, Decision::Automatic);
    auto.documents.retain(|x| x.index == index);
    auto.documents[0].target = target;
    assert!(backup::apply(auto, &state).is_err());
    assert!(backup::review_target(view.token, index, target, &state).is_err());
    assert_eq!(fs::read(root.join("state.json")).unwrap(), before);
}

#[test]
fn single_file_export_keeps_spelling_and_empty_legacy_hint_matches_nothing() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let src = root.join("source");
    let dst = root.join("dest");
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(&dst).unwrap();
    let a = src.join("Novel-A.md");
    let b = dst.join("Unrelated-B.md");
    fs::write(&a, "# Hello world").unwrap();
    fs::write(&b, "# Different title and body").unwrap();
    let source = AppState::new(src.join("state.json"));
    let dest = AppState::new(dst.join("state.json"));
    open_workspace_internal(&a, None, &source).unwrap();
    open_workspace_internal(&b, None, &dest).unwrap();
    note(&a, &source);
    let mut bundle = backup::build_v2(&source, [Section::Annotations].into()).unwrap();
    assert_eq!(bundle.documents[0].relative_hint, "Novel-A.md");
    for legacy in [false, true] {
        if legacy {
            bundle.documents[0].relative_hint.clear();
            bundle.documents[0].content_sha256 = None;
        }
        let view = review(&dest, &bundle.encode().unwrap());
        let row = &view.documents[0];
        assert_eq!(row.kind, MatchKind::Unknown);
        assert!(row.candidates.is_empty() && row.target.is_none());
        assert_eq!(view.targets.len(), 1);
        assert!(backup::cancel(view.token, &dest));
    }
    assert!(dest.annotations.list(&b).unwrap().is_empty());
}

#[test]
fn records_without_notes_export_the_original_relative_path() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let (state, first) = reader(&root);
    let folder = first.parent().unwrap().join("PartOne");
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join("MixedCase.md");
    fs::write(&path, "# Book").unwrap();
    refresh_active_workspace_with_stamp(state.register_request(None, None), &state).unwrap();
    state
        .session
        .lock()
        .unwrap()
        .store
        .update_and_save(|s| s.save_position(&normalize_display_path(&path), position(0.3)))
        .unwrap();
    let bundle = backup::build_v2(&state, [Section::Positions].into()).unwrap();
    assert_eq!(bundle.documents[0].relative_hint, "PartOne/MixedCase.md");
    assert_eq!(bundle.documents[0].file_name, "MixedCase.md");
}

#[test]
fn shared_target_has_no_stale_diff_until_a_manual_choice() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let (source, book) = reader(&root.join("src"));
    let (dest, to) = reader(&root.join("dst"));
    note(&book, &source);
    source
        .session
        .lock()
        .unwrap()
        .store
        .update_and_save(|s| s.save_position(&normalize_display_path(&book), position(0.6)))
        .unwrap();
    dest.session
        .lock()
        .unwrap()
        .store
        .update_and_save(|s| s.save_position(&normalize_display_path(&to), position(0.1)))
        .unwrap();
    let mut bundle =
        backup::build_v2(&source, [Section::Annotations, Section::Positions].into()).unwrap();
    let mut other = bundle.documents[0].clone();
    other.identity.book_id = "another".into();
    other.doc_path = "/other/one.md".into();
    bundle.documents.push(other);
    let before = fs::read(root.join("dst/state.json")).unwrap();
    let view = review(&dest, &bundle.encode().unwrap());
    assert_eq!(view.documents.len(), 2);
    for row in &view.documents {
        assert_eq!(row.kind, MatchKind::Ambiguous);
        assert!(row.target.is_none() && row.issue.is_none());
        assert!(row.conflicts.is_empty() && row.existing_parts.is_empty());
        assert_eq!((row.added_annotations, row.conflict_copies), (0, 0));
        assert_eq!(row.candidates, [0]);
    }
    let manual = backup::review_target(view.token, 0, 0, &dest).unwrap();
    assert_eq!(manual.added_annotations, 1);
    assert_eq!(manual.conflicts, [Section::Positions]);
    assert!(manual.existing_parts.contains(&Section::Positions));
    assert!(backup::cancel(view.token, &dest));
    assert_eq!(fs::read(root.join("dst/state.json")).unwrap(), before);
    assert!(dest.annotations.list(&to).unwrap().is_empty());
}

#[test]
fn complete_and_partial_time_merges_are_idempotent_and_saturate() {
    let tmp = TempDir::new().unwrap();
    let root = canonical_display_path(tmp.path());
    let (state, a) = reader(&root);
    let b = a.with_file_name("two.md");
    fs::write(&b, "# Two").unwrap();
    refresh_active_workspace_with_stamp(state.register_request(None, None), &state).unwrap();
    let path = normalize_display_path(&a);
    let other = normalize_display_path(&b);
    state
        .session
        .lock()
        .unwrap()
        .store
        .update_and_save(|s| {
            s.record_reading_time(&path, "2026-12-26", 60);
            s.record_reading_time(&other, "2026-12-27", 90);
        })
        .unwrap();
    let mut bundle = backup::build_v2(&state, [Section::ReadingStats].into()).unwrap();
    let totals = bundle.reading_stats.as_mut().unwrap();
    totals.daily_seconds.clear();
    totals.daily_seconds.insert("2026-12-28".into(), 180);
    totals.total_seconds = 180;
    for d in &mut bundle.documents {
        d.reading_seconds = Some(if d.doc_path == path { 80 } else { 100 });
    }
    let data = bundle.encode().unwrap();
    for partial in [true, true, false, false] {
        let view = review(&state, &data);
        let mut select = choose(&view, Decision::UseBackup);
        if partial {
            select
                .documents
                .retain(|d| view.documents[d.index].source_path == path);
        }
        let stats = backup::apply(select, &state).unwrap().reading_stats;
        assert_eq!(stats.total_seconds, if partial { 170 } else { 330 });
        assert_eq!(stats.document_seconds[&path_compare_key_local(&path)], 80);
        assert_eq!(
            stats.document_seconds[&path_compare_key_local(&other)],
            if partial { 90 } else { 100 }
        );
        assert_eq!(stats.daily_seconds.contains_key("2026-12-28"), !partial);
    }
    let mut stats = reader_core::ReadingStats::default();
    stats.document_seconds.insert("abc".into(), 200);
    let totals = bundle.reading_stats.unwrap();
    totals.merge(&mut stats);
    assert_eq!(stats.total_seconds, 200);
    stats.document_seconds.insert("def".into(), u64::MAX);
    totals.merge(&mut stats);
    assert_eq!(stats.total_seconds, u64::MAX);
}

#[test]
fn v2_rejects_invalid_identity_digest_and_favorite_text_before_preview() {
    let temp = TempDir::new().unwrap();
    let (state, book) = reader(&canonical_display_path(temp.path()));
    state
        .session
        .lock()
        .unwrap()
        .store
        .update_and_save(|s| {
            s.toggle_favorite(
                normalize_display_path(&book),
                "原版".into(),
                "one.md".into(),
                None,
            );
        })
        .unwrap();
    let bundle = backup::build_v2(&state, [Section::Favorites].into()).unwrap();
    let invalid = |change: fn(&mut reader_core::backup::Document)| {
        let mut test = bundle.clone();
        change(&mut test.documents[0]);
        assert!(test.validate().is_err());
        assert!(Bundle::decode(&serde_json::to_vec(&test).unwrap()).is_err());
    };
    invalid(|d| d.content_sha256 = Some("A".repeat(64)));
    invalid(|d| d.identity.book_id = "id\r".into());
    invalid(|d| d.identity.source_id = Some("tool\n".into()));
    invalid(|d| d.identity.source_book_id = Some("x".repeat(32769)));
    invalid(|d| d.identity.known_paths.push("old\0book".into()));
    invalid(|d| d.identity.known_paths.push("x".repeat(32769)));
    invalid(|d| {
        d.identity
            .chapters
            .push(reader_core::backup::ChapterIdentity {
                chapter_id: "id\t".into(),
                index: 0,
                content_sha256: None,
            })
    });
    invalid(|d| d.favorite.as_mut().unwrap().title = "   ".into());
    invalid(|d| d.favorite.as_mut().unwrap().title = "title\n".into());
    invalid(|d| d.favorite.as_mut().unwrap().title = "名".repeat(4097));
    assert!(bundle.validate().is_ok());
}

#[test]
fn queued_save_cannot_overwrite_restored_position() {
    let temp = TempDir::new().unwrap();
    let (state, book) = reader(&canonical_display_path(temp.path()));
    let path = normalize_display_path(&book);
    let save = |ratio, seq| {
        super::super::reader_session::save_reading_position_with_seq(
            &path,
            position(ratio),
            true,
            seq,
            &state,
        )
        .unwrap()
    };
    save(0.65, state.next_position_save_seq());
    let data = backup::build_v2(&state, [Section::Positions].into())
        .unwrap()
        .encode()
        .unwrap();
    save(0.2, state.next_position_save_seq());
    let old = state.next_position_save_seq();
    let view = review(&state, &data);
    let result = backup::apply(choose(&view, Decision::UseBackup), &state).unwrap();
    assert_eq!(result.changed_positions, vec![path.clone()]);
    let read = || {
        state
            .session
            .lock()
            .unwrap()
            .store
            .get_position(&path)
            .unwrap()
            .scroll_ratio
    };
    save(0.3, old);
    assert_eq!(read(), 0.65);
    save(0.75, state.next_position_save_seq());
    assert_eq!(read(), 0.75);
}

#[test]
fn clear_shelf_only_prunes_proven_unused_identity_and_preserves_note_only_renames() {
    use reader_core::backup::BookIdentity;
    for mode in [
        AnnotationStorageMode::AppData,
        AnnotationStorageMode::WorkspacePortable,
    ] {
        let temp = TempDir::new().unwrap();
        let root = canonical_display_path(temp.path());
        let (state, book) = reader(&root);
        let old = book.with_file_name("Notes.md");
        let renamed = book.with_file_name("Moved.md");
        let unused = book.with_file_name("Empty.md");
        let favorite = book.with_file_name("Saved.md");
        let offline = book.with_file_name("Offline.md");
        for path in [&old, &unused, &favorite] {
            fs::write(path, "# Hello world").unwrap();
        }
        refresh_active_workspace_with_stamp(state.register_request(None, None), &state).unwrap();
        let key = |p: &Path| path_compare_key_local(&normalize_display_path(p));
        state
            .session
            .lock()
            .unwrap()
            .store
            .update_and_save(|s| {
                s.set_annotation_storage(mode);
                s.save_position(&normalize_display_path(&book), position(0.8));
                s.toggle_favorite(
                    normalize_display_path(&favorite),
                    "Saved".into(),
                    "Saved.md".into(),
                    None,
                );
                for path in [&book, &unused, &favorite, &offline] {
                    let k = key(path);
                    s.book_identities.insert(k.clone(), BookIdentity::local(&k));
                }
            })
            .unwrap();
        note(&old, &state);
        let id = backup::build_v2(&state, [Section::Annotations].into())
            .unwrap()
            .documents[0]
            .identity
            .book_id
            .clone();
        rename_scoped_file_with_stamp(
            &normalize_display_path(&old),
            "Moved.md",
            None,
            state.register_request(None, None),
            &state,
        )
        .unwrap();
        let data = backup::build_v2(&state, [Section::Annotations].into()).unwrap();
        assert_eq!(data.documents[0].identity.book_id, id);
        assert_eq!(data.documents[0].annotations.len(), 1);
        clear_library_records_with_stamp(state.register_request(None, None), &state).unwrap();
        let loaded = AppState::new(root.join("state.json"));
        let session = loaded.session.lock().unwrap();
        let s = session.store.state();
        assert!(s.opened_targets.is_empty());
        assert_eq!(s.book_identities[&key(&renamed)].book_id, id);
        assert!(!s.book_identities.contains_key(&key(&old)));
        assert!(!s.book_identities.contains_key(&key(&unused)));
        for path in [&book, &favorite, &offline] {
            assert!(s.book_identities.contains_key(&key(path)));
        }
        drop(session);
        open_workspace_internal(book.parent().unwrap(), None, &loaded).unwrap();
        let next = backup::build_v2(&loaded, [Section::Annotations].into()).unwrap();
        assert_eq!(next.documents[0].identity.book_id, id);
        assert_eq!(next.documents[0].annotations.len(), 1);
    }
}

#[test]
fn newly_conflicting_note_requires_fresh_confirmation_before_automatic_restore() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let (state, path) = reader(&root);
    let local = note(&path, &state);
    let mut backup =
        backup::build_v2(&state, [Section::Annotations, Section::Preferences].into()).unwrap();
    backup.preferences.as_mut().unwrap().theme = ThemeMode::Sepia;
    let data = backup.encode().unwrap();
    let view = review(&state, &data);
    assert!(view.documents[0].conflicts.is_empty());
    update_annotation_impl(
        &normalize_display_path(&path),
        &local.id,
        None,
        Some("edited after preview".into()),
        &state,
    )
    .unwrap();
    let before = fs::read(root.join("state.json")).unwrap();
    assert!(backup::apply(choose(&view, Decision::Automatic), &state).is_err());
    assert_eq!(fs::read(root.join("state.json")).unwrap(), before);
    assert!(!root.join("state.restore-pending.json").exists());
    let notes = state.annotations.list(&path).unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].note, "edited after preview");
    let confirmed = review(&state, &data);
    assert_eq!(confirmed.documents[0].conflicts, [Section::Annotations]);
    let result = backup::apply(choose(&confirmed, Decision::KeepLocal), &state).unwrap();
    assert_eq!(result.summary.conflict_copies, 1);
    assert_eq!(state.annotations.list(&path).unwrap().len(), 2);
}
