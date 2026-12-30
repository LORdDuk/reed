//! Regression tests for the 2026-12-24 Reed code audit findings owned by reader-core:
//! R-04 (backlink scan budget), B-01 (Windows root-relative wikilinks), B-02 (search
//! truncation flag), F-06 (English inflection candidates), S-05 (portable annotation hash).

use std::fs;
use std::path::Path;

use reader_core::annotations::{
    Annotation, DocumentAnnotations, FileAnnotationStore, HighlightColor,
    ANNOTATION_SCHEMA_VERSION, PORTABLE_ANNOTATIONS_SUBDIR, PORTABLE_REED_DIR,
};
use reader_core::{
    canonical_display_path, find_backlinks, load_local_dictionary, open_target, paths_equal,
    resolve_wikilink_target, AnnotationAnchor, BacklinkKind, SearchOptions, WikilinkResolution,
    WorkspaceScope, WorkspaceSearchEngine, WorkspaceSnapshot, MAX_BACKLINK_SCAN_BYTES,
    MAX_BACKLINK_SCAN_FILES, MAX_DOCUMENT_BYTES,
};
use tempfile::TempDir;

fn make_workspace(dir: &Path) -> Vec<(WorkspaceScope, WorkspaceSnapshot)> {
    let snap = open_target(dir).expect("open workspace");
    let scope = WorkspaceScope::from_snapshot(&snap).expect("scope");
    vec![(scope, snap)]
}

fn search(
    dir: &Path,
    query: &str,
    limit: usize,
    max_hits_per_file: usize,
) -> reader_core::WorkspaceSearchResponse {
    let workspaces = make_workspace(dir);
    let options = SearchOptions {
        query: query.to_string(),
        limit,
        max_hits_per_file,
        ..SearchOptions::default()
    };
    WorkspaceSearchEngine::new()
        .search_workspaces(&workspaces, &options, || false)
        .expect("search succeeds")
}

// ---------------------------------------------------------------------------
// R-04: backlink scan budgets must count invalid-UTF-8 files
// ---------------------------------------------------------------------------

#[test]
fn backlink_scan_counts_invalid_utf8_files_in_searched_files() {
    let temp = TempDir::new().unwrap();
    let target = temp.path().join("target.md");
    fs::write(&target, "# Target\n").unwrap();
    fs::write(temp.path().join("valid-source.md"), "[[target]]\n").unwrap();
    for i in 0..3 {
        fs::write(
            temp.path().join(format!("bad-{i}.md")),
            [0xFF_u8, 0xFE, 0x00, b'[', b'[', b't', b'a', b'r'],
        )
        .unwrap();
    }

    let response = find_backlinks(&target, &make_workspace(temp.path())).unwrap();
    assert_eq!(response.items.len(), 1);
    assert_eq!(
        response.searched_files, 4,
        "invalid UTF-8 files must count as searched attempts, not disappear before the budget"
    );
    assert!(!response.truncated);
}

#[test]
fn backlink_scan_file_budget_covers_invalid_utf8_files() {
    let temp = TempDir::new().unwrap();
    let target = temp.path().join("target.md");
    fs::write(&target, "# Target\n").unwrap();
    for i in 0..=MAX_BACKLINK_SCAN_FILES {
        fs::write(
            temp.path().join(format!("bad-{i:05}.md")),
            [0xFF_u8, 0xFE, 0xFD],
        )
        .unwrap();
    }
    // The reverse tree iteration used by the scanner visits this first, proving that a hit
    // found before the budget is still returned while the budget then stops the flood.
    fs::write(temp.path().join("zzz-source.md"), "[[target]]\n").unwrap();

    let response = find_backlinks(&target, &make_workspace(temp.path())).unwrap();
    assert_eq!(response.searched_files, MAX_BACKLINK_SCAN_FILES);
    assert!(
        response.truncated,
        "hitting the scan-file budget must set truncated"
    );
    assert_eq!(response.items.len(), 1);
}

#[test]
fn backlink_scan_byte_budget_covers_invalid_utf8_files() {
    let temp = TempDir::new().unwrap();
    let target = temp.path().join("target.md");
    fs::write(&target, "# Target\n").unwrap();
    let chunk = (MAX_BACKLINK_SCAN_BYTES / 8) as usize + 1;
    assert!(chunk as u64 <= MAX_DOCUMENT_BYTES);
    for i in 0..8 {
        fs::write(
            temp.path().join(format!("bad-{i}.md")),
            vec![0xFF_u8; chunk],
        )
        .unwrap();
    }

    let response = find_backlinks(&target, &make_workspace(temp.path())).unwrap();
    assert!(
        response.truncated,
        "hitting the scan-byte budget must set truncated"
    );
    assert_eq!(response.searched_files, 8);
    assert!(response.items.is_empty());
}

// ---------------------------------------------------------------------------
// B-01: Windows root-relative wikilinks must resolve and produce backlinks
// ---------------------------------------------------------------------------

#[test]
fn root_relative_wikilink_resolves_from_sibling_directory_and_counts_backlink() {
    let temp = TempDir::new().unwrap();
    let sub = temp.path().join("sub");
    let other = temp.path().join("other");
    fs::create_dir_all(&sub).unwrap();
    fs::create_dir_all(&other).unwrap();
    let guide = sub.join("Guide.md");
    let note = other.join("note.md");
    fs::write(&guide, "# Guide\n").unwrap();
    fs::write(&note, "# Note\nSee [[sub/guide]] for details.\n").unwrap();

    let workspaces = make_workspace(temp.path());
    let expected = canonical_display_path(&guide);
    match resolve_wikilink_target(&note, "sub/guide", &workspaces).unwrap() {
        WikilinkResolution::InWorkspace { path, .. } => {
            assert!(paths_equal(&path, &expected), "{path:?} != {expected:?}");
        }
        other => panic!("expected in-workspace resolution, got {other:?}"),
    }

    let response = find_backlinks(&guide, &workspaces).unwrap();
    assert_eq!(response.items.len(), 1, "items: {:?}", response.items);
    assert_eq!(response.items[0].link_kind, BacklinkKind::Wikilink);
    assert_eq!(response.items[0].source_file_name, "note.md");
    assert_eq!(response.items[0].line, 2);
}

// ---------------------------------------------------------------------------
// B-02: per-file max_hits_per_file truncation must set `truncated`
// ---------------------------------------------------------------------------

#[test]
fn search_sets_truncated_when_per_file_hit_cap_omits_matching_lines() {
    let temp = TempDir::new().unwrap();
    fs::write(temp.path().join("many.md"), "needle\n".repeat(6)).unwrap();

    let response = search(temp.path(), "needle", 200, 5);
    assert_eq!(response.groups.len(), 1);
    assert_eq!(response.groups[0].total_matches, 6);
    assert_eq!(response.groups[0].hits.len(), 5);
    assert!(
        response.truncated,
        "5 of 6 matching lines returned must report truncated"
    );
}

#[test]
fn search_hit_cap_truncation_does_not_flag_exact_or_single_line_matches() {
    // Exactly max_hits_per_file matching lines: all lines are represented, not truncated.
    let exact = TempDir::new().unwrap();
    fs::write(exact.path().join("exact.md"), "needle\n".repeat(5)).unwrap();
    let exact_response = search(exact.path(), "needle", 200, 5);
    assert_eq!(exact_response.groups[0].hits.len(), 5);
    assert!(!exact_response.truncated);

    // One matching line with repeated occurrences is fully represented by its single hit.
    let single = TempDir::new().unwrap();
    fs::write(single.path().join("single.md"), "needle needle needle\n").unwrap();
    let single_response = search(single.path(), "needle", 1, 5);
    assert_eq!(single_response.total_hits, 1);
    assert_eq!(single_response.groups[0].total_matches, 3);
    assert!(
        !single_response.truncated,
        "repeated occurrences on one line are not omitted matching lines"
    );

    // With a larger per-file cap all six lines are returned, so nothing is truncated.
    let raised = TempDir::new().unwrap();
    fs::write(raised.path().join("many.md"), "needle\n".repeat(6)).unwrap();
    let raised_response = search(raised.path(), "needle", 200, 10);
    assert_eq!(raised_response.groups[0].hits.len(), 6);
    assert!(!raised_response.truncated);
}

// ---------------------------------------------------------------------------
// F-06: English inflection candidates must prefer the `-s` stem
// ---------------------------------------------------------------------------

#[test]
fn dictionary_prefers_s_stem_for_cares_and_notes() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("inflections.tsv");
    fs::write(
        &path,
        "car\t汽车\ncare\t关心\nnot\t不\nnote\t笔记\nbox\t盒子\nwatch\t手表\nbook\t书\nrun\t跑\n",
    )
    .unwrap();
    let dict = load_local_dictionary(&path).unwrap();

    assert_eq!(dict.lookup("cares").entries[0].word, "care");
    assert_eq!(dict.lookup("notes").entries[0].word, "note");
    // Genuine -es plurals and ordinary -s plurals still fall back to the other candidate.
    assert_eq!(dict.lookup("boxes").entries[0].word, "box");
    assert_eq!(dict.lookup("watches").entries[0].word, "watch");
    assert_eq!(dict.lookup("books").entries[0].word, "book");
    assert_eq!(dict.lookup("cars").entries[0].word, "car");
    assert_eq!(dict.lookup("running").entries[0].word, "run");
}

// ---------------------------------------------------------------------------
// S-05: portable annotation sidecar hashes must not collide case variants
// ---------------------------------------------------------------------------

fn sample_anchor(exact: &str) -> AnnotationAnchor {
    AnnotationAnchor {
        section_id: None,
        exact: exact.to_string(),
        prefix: String::new(),
        suffix: String::new(),
        source_line: 1,
        section_index: None,
        heading_id: None,
        heading_title: None,
    }
}

fn sample_annotation(id: &str, exact: &str) -> Annotation {
    Annotation {
        id: id.to_string(),
        anchor: sample_anchor(exact),
        color: HighlightColor::Yellow,
        note: String::new(),
        created_at: 1,
        updated_at: 1,
    }
}

// sha256("note.md"), the filename the legacy lowercase-hash scheme used for a root `Note.md`.
const LEGACY_NOTE_MD_SHA256: &str =
    "1188c3be78790ea66821b418d8c34e47cb3da9e6367735c64d9b9a9edc010508";

#[test]
fn portable_sidecar_keeps_legacy_lowercase_hash_for_new_document() {
    let temp = TempDir::new().unwrap();
    let root = temp.path().join("vault");
    fs::create_dir_all(&root).unwrap();

    let (_, upper_path, upper_rel) =
        FileAnnotationStore::portable_sidecar_for(&root.join("Note.md"), &root)
            .unwrap()
            .unwrap();

    assert_eq!(upper_rel, "Note.md");
    assert_eq!(
        upper_path.file_name().unwrap().to_string_lossy(),
        format!("{LEGACY_NOTE_MD_SHA256}.json"),
        "new sidecars must stay compatible with the pre-existing lowercase-hash filename"
    );
}

#[cfg(unix)]
#[test]
fn case_variant_sidecar_paths_are_distinct_once_primary_is_owned() {
    let temp = TempDir::new().unwrap();
    let root = temp.path().join("vault");
    let ann_dir = root
        .join(PORTABLE_REED_DIR)
        .join(PORTABLE_ANNOTATIONS_SUBDIR);
    fs::create_dir_all(&ann_dir).unwrap();
    let upper = root.join("Note.md");
    let lower = root.join("note.md");
    fs::write(&upper, "upper\n").unwrap();
    fs::write(&lower, "lower\n").unwrap();
    let legacy = DocumentAnnotations {
        version: ANNOTATION_SCHEMA_VERSION,
        doc_path: "Note.md".to_string(),
        annotations: vec![sample_annotation("ann-legacy", "legacy quote")],
    };
    fs::write(
        ann_dir.join(format!("{LEGACY_NOTE_MD_SHA256}.json")),
        serde_json::to_vec_pretty(&legacy).unwrap(),
    )
    .unwrap();

    let (_, upper_path, _) = FileAnnotationStore::portable_sidecar_for(&upper, &root)
        .unwrap()
        .unwrap();
    let (_, lower_path, lower_rel) = FileAnnotationStore::portable_sidecar_for(&lower, &root)
        .unwrap()
        .unwrap();
    assert_eq!(lower_rel, "note.md");
    assert_eq!(
        upper_path.file_name().unwrap().to_string_lossy(),
        format!("{LEGACY_NOTE_MD_SHA256}.json")
    );
    assert_ne!(
        upper_path, lower_path,
        "case variants must not share a portable annotation sidecar path once the primary slot is owned"
    );
}

#[test]
fn legacy_lowercase_hash_sidecar_is_read_only_for_its_recorded_doc_path() {
    let temp = TempDir::new().unwrap();
    let root = temp.path().join("vault");
    let ann_dir = root
        .join(PORTABLE_REED_DIR)
        .join(PORTABLE_ANNOTATIONS_SUBDIR);
    fs::create_dir_all(&ann_dir).unwrap();
    let doc = root.join("Note.md");
    fs::write(&doc, "# Note\n").unwrap();

    let legacy = DocumentAnnotations {
        version: ANNOTATION_SCHEMA_VERSION,
        doc_path: "Note.md".to_string(),
        annotations: vec![sample_annotation("ann-legacy", "legacy quote")],
    };
    fs::write(
        ann_dir.join(format!("{LEGACY_NOTE_MD_SHA256}.json")),
        serde_json::to_vec_pretty(&legacy).unwrap(),
    )
    .unwrap();

    let store = FileAnnotationStore::new(temp.path().join("app-data"));
    let listed = store.list_with_root(&doc, Some(&root)).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, "ann-legacy");

    // A legacy file recorded for another document is not attributed to this one.
    let foreign = DocumentAnnotations {
        doc_path: "SomeoneElse.md".to_string(),
        ..legacy.clone()
    };
    fs::write(
        ann_dir.join(format!("{LEGACY_NOTE_MD_SHA256}.json")),
        serde_json::to_vec_pretty(&foreign).unwrap(),
    )
    .unwrap();
    assert!(store.list_with_root(&doc, Some(&root)).unwrap().is_empty());
    assert!(FileAnnotationStore::portable_sidecar_for(&doc, &root)
        .unwrap()
        .unwrap()
        .1
        .file_name()
        .unwrap()
        .to_string_lossy()
        .ne(LEGACY_NOTE_MD_SHA256));
}

#[cfg(windows)]
#[test]
fn windows_case_only_rename_keeps_legacy_and_new_portable_annotations() {
    let temp = TempDir::new().unwrap();
    let root = temp.path().join("vault");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(
        root.join(PORTABLE_REED_DIR)
            .join(PORTABLE_ANNOTATIONS_SUBDIR),
    )
    .unwrap();

    // Legacy sidecar whose recorded path differs only by case from the current filename.
    let legacy_doc = root.join("Legacy.md");
    fs::write(&legacy_doc, "legacy\n").unwrap();
    let legacy_primary = FileAnnotationStore::portable_sidecar_for(&legacy_doc, &root)
        .unwrap()
        .unwrap()
        .1;
    let legacy = DocumentAnnotations {
        version: ANNOTATION_SCHEMA_VERSION,
        doc_path: "Legacy.md".to_string(),
        annotations: vec![sample_annotation("ann-legacy-case", "legacy quote")],
    };
    fs::write(&legacy_primary, serde_json::to_vec_pretty(&legacy).unwrap()).unwrap();
    let legacy_lower = root.join("legacy.md");
    fs::rename(&legacy_doc, &legacy_lower).unwrap();

    let store = FileAnnotationStore::new(temp.path().join("app-data"));
    let listed = store.list_with_root(&legacy_lower, Some(&root)).unwrap();
    assert_eq!(
        listed.len(),
        1,
        "a case-only rename must not orphan the pre-upgrade sidecar"
    );
    assert_eq!(listed[0].id, "ann-legacy-case");

    // New sidecars use the same lowercase-hash primary slot, so they also survive a case-only
    // rename on a case-insensitive filesystem.
    let new_doc = root.join("New.md");
    fs::write(&new_doc, "new\n").unwrap();
    let created = store
        .create_with_root(
            &new_doc,
            Some(&root),
            sample_anchor("new quote"),
            HighlightColor::Green,
            "new note".to_string(),
        )
        .unwrap();
    let new_lower = root.join("new.md");
    fs::rename(&new_doc, &new_lower).unwrap();
    let listed = store.list_with_root(&new_lower, Some(&root)).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, created.id);

    // Writing through either casing updates the same sidecar rather than creating a split.
    let second = store
        .create_with_root(
            &new_doc,
            Some(&root),
            sample_anchor("second quote"),
            HighlightColor::Blue,
            "second note".to_string(),
        )
        .unwrap();
    let listed = store.list_with_root(&new_lower, Some(&root)).unwrap();
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().any(|ann| ann.id == second.id));
}

#[cfg(unix)]
#[test]
fn case_variant_documents_keep_portable_annotations_separate_on_unix() {
    let temp = TempDir::new().unwrap();
    let root = temp.path().join("vault");
    fs::create_dir_all(&root).unwrap();
    let upper = root.join("Note.md");
    let lower = root.join("note.md");
    fs::write(&upper, "upper\n").unwrap();
    fs::write(&lower, "lower\n").unwrap();

    let store = FileAnnotationStore::new(temp.path().join("app-data"));
    let upper_ann = store
        .create_with_root(
            &upper,
            Some(&root),
            sample_anchor("upper quote"),
            HighlightColor::Yellow,
            "upper note".to_string(),
        )
        .unwrap();
    let lower_ann = store
        .create_with_root(
            &lower,
            Some(&root),
            sample_anchor("lower quote"),
            HighlightColor::Blue,
            "lower note".to_string(),
        )
        .unwrap();

    let upper_list = store.list_with_root(&upper, Some(&root)).unwrap();
    let lower_list = store.list_with_root(&lower, Some(&root)).unwrap();
    assert_eq!(upper_list.len(), 1);
    assert_eq!(upper_list[0].id, upper_ann.id);
    assert_eq!(lower_list.len(), 1);
    assert_eq!(lower_list[0].id, lower_ann.id);

    assert!(store
        .delete_with_root(&upper, Some(&root), &upper_ann.id)
        .unwrap());
    assert!(store
        .list_with_root(&upper, Some(&root))
        .unwrap()
        .is_empty());
    assert_eq!(
        store.list_with_root(&lower, Some(&root)).unwrap().len(),
        1,
        "deleting one case variant must not delete the other's annotations"
    );
}

#[cfg(unix)]
#[test]
fn legacy_lowercase_hash_collision_isolated_on_unix() {
    let temp = TempDir::new().unwrap();
    let root = temp.path().join("vault");
    let ann_dir = root
        .join(PORTABLE_REED_DIR)
        .join(PORTABLE_ANNOTATIONS_SUBDIR);
    fs::create_dir_all(&ann_dir).unwrap();
    let upper = root.join("Note.md");
    let lower = root.join("note.md");
    fs::write(&upper, "upper\n").unwrap();
    fs::write(&lower, "lower\n").unwrap();

    // Pre-upgrade sidecar: lowercased-hash filename, recorded owner `Note.md`.
    let legacy = DocumentAnnotations {
        version: ANNOTATION_SCHEMA_VERSION,
        doc_path: "Note.md".to_string(),
        annotations: vec![sample_annotation("ann-legacy", "legacy quote")],
    };
    let legacy_path = ann_dir.join(format!("{LEGACY_NOTE_MD_SHA256}.json"));
    fs::write(&legacy_path, serde_json::to_vec_pretty(&legacy).unwrap()).unwrap();

    let store = FileAnnotationStore::new(temp.path().join("app-data"));
    // The recorded owner keeps reading its legacy sidecar.
    let upper_list = store.list_with_root(&upper, Some(&root)).unwrap();
    assert_eq!(upper_list.len(), 1);
    assert_eq!(upper_list[0].id, "ann-legacy");

    // The lowercase variant must not see the other document's legacy annotations ...
    assert!(store
        .list_with_root(&lower, Some(&root))
        .unwrap()
        .is_empty());
    let lower_ann = store
        .create_with_root(
            &lower,
            Some(&root),
            sample_anchor("lower quote"),
            HighlightColor::Blue,
            "lower note".to_string(),
        )
        .unwrap();
    let lower_path = FileAnnotationStore::portable_sidecar_for(&lower, &root)
        .unwrap()
        .unwrap()
        .1;
    assert_ne!(lower_path, legacy_path);
    assert_eq!(
        serde_json::from_str::<DocumentAnnotations>(&fs::read_to_string(&legacy_path).unwrap())
            .unwrap()
            .doc_path,
        "Note.md",
        "writing the lowercase document must not overwrite the legacy collision file"
    );

    // ... and deleting/removing either document must leave the other's annotations intact.
    assert!(store
        .delete_with_root(&upper, Some(&root), "ann-legacy")
        .unwrap());
    assert!(store
        .list_with_root(&upper, Some(&root))
        .unwrap()
        .is_empty());
    let lower_list = store.list_with_root(&lower, Some(&root)).unwrap();
    assert_eq!(lower_list.len(), 1);
    assert_eq!(lower_list[0].id, lower_ann.id);
    assert!(
        !store
            .remove_document_with_root(&upper, Some(&root))
            .unwrap(),
        "the upper sidecar was already emptied; cleanup must not reach the lower sidecar"
    );
    assert_eq!(store.list_with_root(&lower, Some(&root)).unwrap().len(), 1);
}
