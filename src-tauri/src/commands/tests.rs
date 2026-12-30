use std::fs;

use tempfile::TempDir;

use crate::state::CloseIntent;

use super::*;

mod backup_v2;
mod large_shelf;
mod restore_and_shelf;

/// Create a directory link (Windows junction or Unix symlink) redirecting `link` to `target`.
fn create_test_directory_link(link: &Path, target: &Path) -> bool {
    #[cfg(windows)]
    {
        let created = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false);
        created && link.exists()
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok() && link.exists()
    }
}

#[cfg(windows)]
fn remove_test_directory_link(link: &Path) {
    let _ = fs::remove_dir(link);
}

#[cfg(unix)]
fn remove_test_directory_link(link: &Path) {
    let _ = fs::remove_file(link);
}

#[test]
fn enforces_scope_on_read_and_relative_links_and_switches_workspace_for_recent_files() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("state.json");
    let folder_a = temp.path().join("folder-a");
    let folder_b = temp.path().join("folder-b");
    fs::create_dir_all(&folder_a).unwrap();
    fs::create_dir_all(&folder_b).unwrap();

    let a1 = folder_a.join("a1.md");
    let a2 = folder_a.join("a2.md");
    let b1 = folder_b.join("b1.md");
    let single = temp.path().join("single.md");

    fs::write(&a1, "# A1\n\n[Go A2](a2.md#sec)").unwrap();
    fs::write(&a2, "# A2\n\n## sec").unwrap();
    fs::write(&b1, "# B1").unwrap();
    fs::write(&single, "# Single").unwrap();

    let state = AppState::new(state_file);

    // Open folder A -> opens a1.md
    let opened_a = open_workspace_internal(&folder_a, None, &state).unwrap();
    assert_eq!(opened_a.workspace.kind, WorkspaceKind::Folder);

    // Relative link inside folder A works and returns fragment
    let rel = open_relative_markdown_impl(&a1.to_string_lossy(), "a2.md#sec", &state).unwrap();
    match rel {
        RelativeOpenResponse::Opened {
            document, fragment, ..
        } => {
            assert_eq!(document.title, "A2");
            assert_eq!(fragment.as_deref(), Some("sec"));
        }
        other => panic!("expected Opened, got {other:?}"),
    }

    // Relative link escaping folder A requires explicit confirmation and does NOT switch scope yet
    let escape =
        open_relative_markdown_impl(&a1.to_string_lossy(), "../folder-b/b1.md", &state).unwrap();
    assert!(matches!(
        escape,
        RelativeOpenResponse::RequiresConfirmation {
            single_file_mode: false,
            ..
        }
    ));
    assert_eq!(
        state.get_active_workspace().unwrap().snapshot.display_name,
        "folder-a"
    );

    // Direct read_markdown_file outside active scope is rejected
    let direct_outside = read_markdown_file_impl(&b1.to_string_lossy(), &state);
    assert!(direct_outside.is_err());

    // Open folder B and single file so both appear in recent history
    open_workspace_internal(&folder_b, None, &state).unwrap();
    open_workspace_internal(&single, None, &state).unwrap();

    // Clicking a1.md in recent files switches workspace back to folder A
    let switched = open_recent_file_impl(&a1.to_string_lossy(), &state).unwrap();
    assert_eq!(switched.workspace.kind, WorkspaceKind::Folder);
    assert_eq!(switched.workspace.display_name, "folder-a");
    assert_eq!(switched.document.as_ref().unwrap().title, "A1");

    // Clicking single.md in recent files opens it as a single-file workspace
    let switched_single = open_recent_file_impl(&single.to_string_lossy(), &state).unwrap();
    assert_eq!(switched_single.workspace.kind, WorkspaceKind::SingleFile);
    assert_eq!(switched_single.document.as_ref().unwrap().title, "Single");
}

#[test]
fn preserves_active_workspace_and_scope_when_state_save_fails() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("state.json");
    let folder_a = temp.path().join("folder-a");
    let folder_b = temp.path().join("folder-b");
    fs::create_dir_all(&folder_a).unwrap();
    fs::create_dir_all(&folder_b).unwrap();

    let a1 = folder_a.join("a1.md");
    let b1 = folder_b.join("b1.md");
    fs::write(&a1, "# A1").unwrap();
    fs::write(&b1, "# B1").unwrap();

    let state = AppState::new(state_file.clone());
    open_workspace_internal(&folder_a, None, &state).unwrap();

    // Lock state file read-only so switching to folder_b fails at persistence time.
    let mut perms = fs::metadata(&state_file).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&state_file, perms).unwrap();

    let err = open_workspace_internal(&folder_b, None, &state)
        .expect_err("workspace switch must fail when state persistence fails");
    assert!(!err.is_empty());

    // Restore write permission for cleanup.
    let mut restore_perms = fs::metadata(&state_file).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    restore_perms.set_readonly(false);
    fs::set_permissions(&state_file, restore_perms).unwrap();

    // Active workspace, scope, and persisted store must all remain at folder_a.
    let active = state.get_active_workspace().expect("folder_a still active");
    assert_eq!(active.snapshot.display_name, "folder-a");
    assert!(active.scope.allows_markdown(&canonical_display_path(&a1)));
    assert!(!active.scope.allows_markdown(&canonical_display_path(&b1)));

    assert!(read_markdown_file_impl(&b1.to_string_lossy(), &state).is_err());
    assert!(read_markdown_file_impl(&a1.to_string_lossy(), &state).is_ok());

    let session = state.session.lock().unwrap();
    assert_eq!(
        session.store.state().last_active_file.as_deref(),
        Some(canonical_display_path(&a1).to_string_lossy().as_ref())
    );
}

#[test]
fn rejects_stale_out_of_order_workspace_switch_without_mutating_backend_state() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("state.json");
    let folder_a = temp.path().join("folder-a");
    let folder_b = temp.path().join("folder-b");
    fs::create_dir_all(&folder_a).unwrap();
    fs::create_dir_all(&folder_b).unwrap();

    let a1 = folder_a.join("a1.md");
    let b1 = folder_b.join("b1.md");
    fs::write(&a1, "# A1").unwrap();
    fs::write(&b1, "# B1").unwrap();

    let state = AppState::new(state_file);

    // (a) seq=1 registered first, seq=2 registered & committed to folder-b
    let stamp1 = state.register_request(Some(1), Some(1));
    let stamp2 = state.register_request(Some(1), Some(2));
    open_workspace_internal_with_stamp(&folder_b, None, stamp2, &state).unwrap();

    // Out-of-order seq=1 trying to commit folder-a must be rejected and leave folder-b intact
    let stale_err = open_workspace_internal_with_stamp(&folder_a, None, stamp1, &state)
        .expect_err("stale seq=1 must be rejected");
    assert_eq!(stale_err, STALE_REQUEST_ERR);

    let active = state.get_active_workspace().unwrap();
    assert_eq!(active.snapshot.display_name, "folder-b");
    assert!(active.scope.allows_markdown(&canonical_display_path(&b1)));
    assert!(!active.scope.allows_markdown(&canonical_display_path(&a1)));

    // (b) seq=3 registered, seq=4 registered (not yet committed) -> seq=3 already stale
    let stamp3 = state.register_request(Some(1), Some(3));
    let _stamp4 = state.register_request(Some(1), Some(4));
    let superseded_err = open_workspace_internal_with_stamp(&folder_a, None, stamp3, &state)
        .expect_err("seq=3 superseded by registered seq=4");
    assert_eq!(superseded_err, STALE_REQUEST_ERR);
    assert_eq!(
        state.get_active_workspace().unwrap().snapshot.display_name,
        "folder-b"
    );
}

#[test]
fn rejects_stale_document_read_after_workspace_switch() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("state.json");
    let folder_a = temp.path().join("folder-a");
    let folder_b = temp.path().join("folder-b");
    fs::create_dir_all(&folder_a).unwrap();
    fs::create_dir_all(&folder_b).unwrap();

    let a1 = folder_a.join("a1.md");
    let a2 = folder_a.join("a2.md");
    let b1 = folder_b.join("b1.md");
    fs::write(&a1, "# A1").unwrap();
    fs::write(&a2, "# A2").unwrap();
    fs::write(&b1, "# B1").unwrap();

    let state = AppState::new(state_file);

    let stamp1 = state.register_request(Some(1), Some(1));
    open_workspace_internal_with_stamp(&folder_a, None, stamp1, &state).unwrap();

    // Register read for a2 at seq=2, then workspace switches to folder-b at seq=3
    let stamp2 = state.register_request(Some(1), Some(2));
    let stamp3 = state.register_request(Some(1), Some(3));
    open_workspace_internal_with_stamp(&folder_b, None, stamp3, &state).unwrap();

    let err = read_markdown_file_with_stamp(&a2.to_string_lossy(), stamp2, &state)
        .expect_err("stale read after workspace switch must be rejected");
    assert_eq!(err, STALE_REQUEST_ERR);

    let session = state.session.lock().unwrap();
    assert_eq!(
        session.store.state().last_active_file.as_deref(),
        Some(canonical_display_path(&b1).to_string_lossy().as_ref())
    );
}

#[test]
fn prompts_and_authorizes_relative_link_from_single_file_workspace() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("state.json");
    let book_dir = temp.path().join("book");
    fs::create_dir_all(&book_dir).unwrap();

    let guide = book_dir.join("guide.md");
    let chapter = book_dir.join("chapter.md");
    fs::write(&guide, "# Guide\n\n[Next](chapter.md#part2)").unwrap();
    fs::write(&chapter, "# Chapter\n\n## part2").unwrap();

    let state = AppState::new(state_file);
    open_workspace_internal(&guide, None, &state).unwrap();

    // Following sibling link from SingleFile workspace prompts instead of reading silently
    let prompt =
        open_relative_markdown_impl(&guide.to_string_lossy(), "chapter.md#part2", &state).unwrap();
    let token = match prompt {
        RelativeOpenResponse::RequiresConfirmation {
            token,
            target_file_name,
            suggested_folder_name,
            fragment,
            single_file_mode,
            ..
        } => {
            assert!(single_file_mode);
            assert_eq!(target_file_name, "chapter.md");
            assert_eq!(suggested_folder_name, "book");
            assert_eq!(fragment.as_deref(), Some("part2"));
            token
        }
        other => panic!("expected RequiresConfirmation, got {other:?}"),
    };

    // Workspace remains SingleFile(guide.md) before confirmation
    assert_eq!(
        state.get_active_workspace().unwrap().snapshot.kind,
        WorkspaceKind::SingleFile
    );

    // Wrong token fails cleanly
    let bad_stamp = state.register_request(None, None);
    assert!(confirm_relative_markdown_with_stamp(token + 999, true, bad_stamp, &state).is_err());

    // Confirm with open_folder=true switches to parent folder and opens chapter.md
    let confirm_stamp = state.register_request(None, None);
    let confirmed = confirm_relative_markdown_with_stamp(token, true, confirm_stamp, &state)
        .expect("confirmed folder switch");
    assert_eq!(confirmed.workspace.kind, WorkspaceKind::Folder);
    assert_eq!(confirmed.workspace.display_name, "book");
    assert_eq!(confirmed.document.as_ref().unwrap().title, "Chapter");
    assert_eq!(confirmed.fragment.as_deref(), Some("part2"));

    // Re-open guide as SingleFile (close `book` folder first so single-file scope is isolated)
    let close_stamp = state.register_request(None, None);
    close_workspace_root_with_stamp(&book_dir.to_string_lossy(), None, close_stamp, &state)
        .expect("close book folder");
    open_workspace_internal(&guide, None, &state).unwrap();
    let prompt2 =
        open_relative_markdown_impl(&guide.to_string_lossy(), "chapter.md", &state).unwrap();
    let token2 = match prompt2 {
        RelativeOpenResponse::RequiresConfirmation { token, .. } => token,
        other => panic!("expected RequiresConfirmation, got {other:?}"),
    };
    let confirm_stamp2 = state.register_request(None, None);
    let single_res = confirm_relative_markdown_with_stamp(token2, false, confirm_stamp2, &state)
        .expect("confirmed single-file switch");
    assert_eq!(single_res.workspace.kind, WorkspaceKind::SingleFile);
    assert_eq!(single_res.document.as_ref().unwrap().title, "Chapter");
}

#[test]
fn allows_fresh_bootstrap_and_navigation_after_webview_reload() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("state.json");
    let samples_dir = temp.path().join("samples");
    let folder_a = temp.path().join("folder-a");
    let folder_b = temp.path().join("folder-b");
    fs::create_dir_all(&samples_dir).unwrap();
    fs::create_dir_all(&folder_a).unwrap();
    fs::create_dir_all(&folder_b).unwrap();

    fs::write(samples_dir.join("welcome.md"), "# Welcome").unwrap();
    let a1 = folder_a.join("a1.md");
    let a2 = folder_a.join("a2.md");
    let b1 = folder_b.join("b1.md");
    fs::write(&a1, "# A1").unwrap();
    fs::write(&a2, "# A2").unwrap();
    fs::write(&b1, "# B1").unwrap();

    let state = AppState::new(state_file);

    // Session 1: initial bootstrap -> epoch=1, then advance request seq to 6
    let boot1 = bootstrap_session_with_samples(Some(samples_dir.clone()), &state).unwrap();
    assert_eq!(boot1.session_epoch, 1);

    let s1_open_a = state.register_request(Some(1), Some(2));
    open_workspace_internal_with_stamp(&folder_a, None, s1_open_a, &state).unwrap();

    let s1_read_a2 = state.register_request(Some(1), Some(6));
    read_markdown_file_with_stamp(&a2.to_string_lossy(), s1_read_a2, &state).unwrap();

    // Simulate WebView reload without restarting Tauri process -> fresh session_epoch=2
    let boot2 = bootstrap_session_with_samples(Some(samples_dir), &state).unwrap();
    assert_eq!(boot2.session_epoch, 2);
    assert_eq!(boot2.workspace.as_ref().unwrap().display_name, "folder-a");
    assert_eq!(boot2.active_document.as_ref().unwrap().title, "A2");

    // Late in-flight request from epoch=1 (even with seq=99) must be rejected in epoch=2
    let late_epoch1 = state.register_request(Some(1), Some(99));
    let stale_err = open_workspace_internal_with_stamp(&folder_b, None, late_epoch1, &state)
        .expect_err("old epoch request must be rejected after reload");
    assert_eq!(stale_err, STALE_REQUEST_ERR);
    assert_eq!(
        state.get_active_workspace().unwrap().snapshot.display_name,
        "folder-a"
    );

    // Fresh navigation in epoch=2 starting with low client seq=2 must succeed immediately!
    let fresh_epoch2 = state.register_request(Some(2), Some(2));
    let opened_b = open_workspace_internal_with_stamp(&folder_b, None, fresh_epoch2, &state)
        .expect("fresh navigation in epoch=2 must not be treated as stale");
    assert_eq!(opened_b.workspace.display_name, "folder-b");
    assert_eq!(opened_b.document.as_ref().unwrap().title, "B1");
}

#[test]
fn close_requested_never_waits_for_the_session_writer() {
    let temp = TempDir::new().unwrap();
    let state = std::sync::Arc::new(AppState::new(temp.path().join("busy-close.json")));
    state.set_tray_available(true);
    state.mark_webview_ready();
    set_close_behavior_impl(CloseBehavior::MinimizeToTray, &state).unwrap();
    let writer = state.session.lock().unwrap();
    let ui = state.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let join = std::thread::spawn(move || {
        tx.send(ui.resolve_window_close_intent()).unwrap();
    });
    let intent = rx.recv_timeout(std::time::Duration::from_secs(3));
    drop(writer);
    join.join().unwrap();
    assert_eq!(intent.unwrap(), CloseIntent::HideToTray);
}

#[test]
fn close_intent_handles_preferences_tray_fallback_and_exit_override() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("close-state.json");
    let state = AppState::new(state_file.clone());

    state.set_tray_available(true);
    assert_eq!(state.resolve_close_intent(), CloseIntent::PromptUser);

    set_close_behavior_impl(CloseBehavior::MinimizeToTray, &state).expect("save minimize-to-tray");
    assert_eq!(state.resolve_close_intent(), CloseIntent::HideToTray);

    // When tray is unavailable, MinimizeToTray safely falls back to exit rather than stranding hidden windows.
    state.set_tray_available(false);
    assert_eq!(
        state.resolve_close_intent(),
        CloseIntent::RequestFlushAndExit
    );

    // Transactional persistence failure keeps previous close_behavior unchanged.
    let mut perms = fs::metadata(&state_file).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&state_file, perms).unwrap();
    assert!(set_close_behavior_impl(CloseBehavior::Exit, &state).is_err());
    assert_eq!(state.get_close_behavior(), CloseBehavior::MinimizeToTray);

    let mut restore_perms = fs::metadata(&state_file).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    restore_perms.set_readonly(false);
    fs::set_permissions(&state_file, restore_perms).unwrap();

    set_close_behavior_impl(CloseBehavior::Exit, &state).expect("save exit");
    assert_eq!(
        state.resolve_close_intent(),
        CloseIntent::RequestFlushAndExit
    );

    state.mark_allow_exit();
    assert_eq!(state.resolve_close_intent(), CloseIntent::AllowExit);
}

#[test]
fn opens_txt_document_and_switches_sections_with_saved_progress() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("txt-state.json");
    let docs_dir = temp.path().join("books");
    fs::create_dir_all(&docs_dir).unwrap();

    let txt_path = docs_dir.join("story.txt");
    let filler = "这是用于填充分节阈值的正文段落文字。\n".repeat(4500);
    let full_txt =
        format!("第一章 开始\n{filler}\n第二章 转折\n{filler}\n第三章 尾声\n最终结局段落。\n");
    fs::write(&txt_path, full_txt.as_bytes()).unwrap();

    let state = AppState::new(state_file.clone());
    let opened = open_workspace_internal(&txt_path, None, &state).expect("open txt");
    let doc0 = opened.document.as_ref().expect("doc0 present");
    assert_eq!(doc0.toc.len(), 3);
    let sec0 = doc0.section.as_ref().expect("section info present");
    assert_eq!(sec0.index, 0);
    assert_eq!(sec0.total, 3);

    let stamp = state.register_request(None, None);
    let switched = read_document_section_with_stamp(&txt_path.to_string_lossy(), 2, stamp, &state)
        .expect("switch to section 2");
    assert_eq!(switched.document.section.as_ref().unwrap().index, 2);
    assert!(switched.document.html.contains("最终结局段落。"));

    // Reload AppState from disk and verify re-opening restores section 2 automatically
    let reloaded = AppState::new(state_file);
    let restored = open_workspace_internal(&txt_path, None, &reloaded).expect("reopen txt");
    assert_eq!(restored.document.unwrap().section.unwrap().index, 2);
}

#[test]
fn epub_workspace_opens_switches_chapters_and_restores_saved_chapter() {
    use reader_core::DocumentFormat;
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("epub-state.json");
    let docs_dir = temp.path().join("library");
    fs::create_dir_all(&docs_dir).unwrap();
    let epub_path = docs_dir.join("reader-test.epub");

    {
        let file = fs::File::create(&epub_path).unwrap();
        let mut zip = ZipWriter::new(file);
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        zip.start_file("mimetype", stored).unwrap();
        zip.write_all(b"application/epub+zip").unwrap();

        zip.start_file("META-INF/container.xml", deflated).unwrap();
        zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#,
            )
            .unwrap();

        zip.start_file("OEBPS/content.opf", deflated).unwrap();
        zip.write_all(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>电子书闭环测试</dc:title></metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>
    <item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine><itemref idref="c1"/><itemref idref="c2"/></spine>
</package>"#
                    .as_bytes(),
            )
            .unwrap();

        zip.start_file("OEBPS/nav.xhtml", deflated).unwrap();
        zip.write_all(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body><nav epub:type="toc"><ol>
  <li><a href="c1.xhtml">第一章</a></li>
  <li><a href="c2.xhtml">第二章</a></li>
</ol></nav></body></html>"#
                .as_bytes(),
        )
        .unwrap();

        zip.start_file("OEBPS/c1.xhtml", deflated).unwrap();
        zip.write_all(b"<html><body><h1>Ch 1</h1><p>First chapter</p></body></html>")
            .unwrap();
        zip.start_file("OEBPS/c2.xhtml", deflated).unwrap();
        zip.write_all(b"<html><body><h1>Ch 2</h1><p>Second chapter body</p></body></html>")
            .unwrap();
        zip.finish().unwrap();
    }

    let state = AppState::new(state_file.clone());
    let opened = open_workspace_internal(&epub_path, None, &state).expect("open epub");
    let doc0 = opened.document.as_ref().expect("doc0");
    assert_eq!(doc0.format, DocumentFormat::Epub);
    assert_eq!(doc0.toc.len(), 2);
    assert_eq!(doc0.section.as_ref().unwrap().index, 0);

    let stamp = state.register_request(None, None);
    let switched = read_document_section_with_stamp(&epub_path.to_string_lossy(), 1, stamp, &state)
        .expect("switch to chapter 1");
    assert_eq!(switched.document.section.as_ref().unwrap().index, 1);
    assert!(switched.document.html.contains("Second chapter body"));

    let reloaded = AppState::new(state_file);
    let restored = open_workspace_internal(&epub_path, None, &reloaded).expect("reopen epub");
    assert_eq!(restored.document.unwrap().section.unwrap().index, 1);
}

#[test]
fn pdf_workspace_opens_and_persists_saved_page_position() {
    use reader_core::DocumentFormat;

    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("pdf-state.json");
    let docs_dir = temp.path().join("library");
    fs::create_dir_all(&docs_dir).unwrap();
    let pdf_path = docs_dir.join("manual.pdf");
    let pdf_bytes = b"%PDF-1.4\n%minimal pdf stream\n%%EOF\n";
    fs::write(&pdf_path, pdf_bytes).unwrap();

    let state = AppState::new(state_file.clone());
    let opened = open_workspace_internal(&pdf_path, None, &state).expect("open pdf");
    let doc = opened.document.as_ref().expect("pdf document");
    assert_eq!(doc.format, DocumentFormat::Pdf);
    assert_eq!(doc.title, "manual");
    assert_eq!(doc.file_size_bytes, Some(pdf_bytes.len() as u64));
    assert!(doc
        .resource_url
        .as_deref()
        .is_some_and(|url| url.contains("pdfdoc")));

    let canonical_key = doc.path.clone().unwrap();
    {
        let mut session = state.session.lock().unwrap();
        session
            .store
            .update_and_save(|persisted| {
                persisted.save_position(
                    &canonical_key,
                    ReadingPosition {
                        locator: None,
                        section_total: None,
                        scroll_top: 420.0,
                        scroll_ratio: 0.45,
                        active_heading_id: Some("pdf-page-5".to_string()),
                        section_index: Some(4),
                        page_offset_ratio: Some(0.35),
                        updated_at: 1700000555,
                    },
                );
            })
            .expect("save pdf position");
    }

    let reloaded = AppState::new(state_file);
    let restored = open_workspace_internal(&pdf_path, None, &reloaded).expect("reopen pdf");
    let restored_pos = restored.position.expect("saved pdf position");
    assert_eq!(restored_pos.section_index, Some(4));
    assert_eq!(restored_pos.page_offset_ratio, Some(0.35));
    assert_eq!(
        restored_pos.active_heading_id.as_deref(),
        Some("pdf-page-5")
    );
}

#[test]
fn exit_generation_cancels_cleanly_on_save_failure_and_allows_retry() {
    let temp = TempDir::new().unwrap();
    let state = AppState::new(temp.path().join("exit-gen.json"));

    let gen1 = state.try_begin_exit().expect("first graceful exit begins");
    assert!(state.is_exit_generation_active(gen1));
    assert!(
        state.try_begin_exit().is_none(),
        "duplicate begin while in progress must be ignored"
    );

    state.cancel_exit();
    assert!(
        !state.is_exit_generation_active(gen1),
        "cancelled generation must prevent 1500ms failsafe exit"
    );

    let gen2 = state
        .try_begin_exit()
        .expect("retry after cancel starts new generation");
    assert!(gen2 > gen1);
    assert!(state.is_exit_generation_active(gen2));

    state.mark_allow_exit();
    assert!(!state.is_exit_generation_active(gen2));
}

#[test]
fn validate_external_url_allows_web_and_mailto_and_blocks_dangerous_schemes() {
    assert_eq!(
        validate_external_url(" https://github.com/LORdDuk/reed ").unwrap(),
        "https://github.com/LORdDuk/reed"
    );
    assert_eq!(
        validate_external_url("http://example.com").unwrap(),
        "http://example.com/"
    );
    assert_eq!(
        validate_external_url("mailto:reader@example.com").unwrap(),
        "mailto:reader@example.com"
    );
    assert_eq!(
        validate_external_url("https://en.wikipedia.org/wiki/O'Brien").unwrap(),
        "https://en.wikipedia.org/wiki/O'Brien"
    );
    assert!(validate_external_url(&format!("https://example.com/{}", "a".repeat(4100))).is_err());

    assert!(validate_external_url("javascript:alert(1)").is_err());
    assert!(validate_external_url("file:///C:/Windows/win.ini").is_err());
    assert!(validate_external_url("ms-msdt:/id").is_err());
    assert!(validate_external_url("https://").is_err());
    assert!(validate_external_url("https://example.com/a b").is_err());
    assert!(validate_external_url("https://\"").is_err());
    assert!(validate_external_url(r"https://\foo").is_err());
    assert!(validate_external_url("http://@").is_err());
    assert!(validate_external_url("mailto:a\" --arg").is_err());
    assert!(validate_external_url("http://mdasset.localhost/pic.png").is_err());
}

#[test]
fn validate_external_url_requires_explicit_web_authority_and_normalizes() {
    assert_eq!(
        validate_external_url("HTTP://Example.COM:80/Path?q=1").unwrap(),
        "http://example.com/Path?q=1"
    );
    assert_eq!(
        validate_external_url("https://Example.COM:443/").unwrap(),
        "https://example.com/"
    );
    assert_eq!(
        validate_external_url("https://example.com").unwrap(),
        "https://example.com/"
    );
    assert_eq!(
        validate_external_url("https://example.com:8443/a").unwrap(),
        "https://example.com:8443/a"
    );
    assert_eq!(
        validate_external_url("MAILTO:reader@example.com").unwrap(),
        "mailto:reader@example.com"
    );

    // Scheme-relative or slash-less forms must be rejected before the OS handler sees them.
    assert!(validate_external_url("http:example.com").is_err());
    assert!(validate_external_url("http:/example.com").is_err());
    assert!(validate_external_url("https:host").is_err());
    assert!(validate_external_url("http:///").is_err());
    assert!(validate_external_url("http:///example.com").is_err());
    assert!(validate_external_url("https:///example.com").is_err());
    assert!(validate_external_url(r"https://\example.com").is_err());
    assert!(validate_external_url("//example.com").is_err());
    assert!(validate_external_url("mailto:").is_err());
    assert!(validate_external_url("mailto:   ").is_err());
    assert!(validate_external_url("https://tauri.localhost/").is_err());
    assert!(validate_external_url(&format!("{}https://example.com", " ".repeat(4097))).is_err());

    // Unicode whitespace and C1 control characters are rejected too.
    assert!(validate_external_url("https://example.com/a\u{00a0}b").is_err());
    assert!(validate_external_url("https://example.com/a\u{0085}b").is_err());
    assert!(validate_external_url("https://example.com/a\u{2028}b").is_err());
}

#[test]
fn bootstrap_prioritizes_pending_launch_target_over_last_target() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("launch-state.json");
    let last_dir = temp.path().join("last-dir");
    let cli_doc = temp.path().join("cli-note.md");
    fs::create_dir_all(&last_dir).unwrap();
    fs::write(last_dir.join("old.md"), "# Old").unwrap();
    fs::write(&cli_doc, "# CLI Launch").unwrap();

    let state = AppState::new(state_file);
    open_workspace_internal(&last_dir, None, &state).unwrap();

    state.set_pending_launch_target(cli_doc.clone());
    let boot = bootstrap_session_with_samples(None, &state).unwrap();
    assert_eq!(boot.active_document.as_ref().unwrap().title, "CLI Launch");
    assert!(boot.opened_file_explicitly);
    assert_eq!(boot.consumed_launch_token, None);
    assert!(state.take_pending_launch_target().is_none());
}

#[test]
fn set_raw_html_policy_persists_and_affects_markdown_rendering() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("html-policy-state.json");
    let docs = temp.path().join("docs");
    fs::create_dir_all(&docs).unwrap();
    let note = docs.join("note.md");
    fs::write(
            &note,
            "# Title\n\n<details><summary>Open</summary><p>Safe</p></details>\n<script>alert(1)</script>\n",
        )
        .unwrap();

    let state = AppState::new(state_file.clone());
    let first = open_workspace_internal(&note, None, &state).unwrap();
    assert!(!first.document.unwrap().html.contains("<details>"));

    let saved = set_raw_html_policy_impl(RawHtmlPolicy::Sanitized, &state).unwrap();
    assert_eq!(saved, RawHtmlPolicy::Sanitized);

    let updated = read_markdown_file_impl(&note.to_string_lossy(), &state).unwrap();
    assert!(updated
        .document
        .html
        .contains("<details><summary>Open</summary>"));
    assert!(!updated.document.html.contains("<script"));

    let reloaded = AppState::new(state_file);
    assert_eq!(reloaded.get_raw_html_policy(), RawHtmlPolicy::Sanitized);
}

#[test]
fn open_workspace_clears_stale_pending_launch_target_before_reload() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("reload-launch-state.json");
    let file_a = temp.path().join("file-a.md");
    let file_b = temp.path().join("file-b.md");
    fs::write(&file_a, "# File A").unwrap();
    fs::write(&file_b, "# File B").unwrap();

    let state = AppState::new(state_file);
    state.set_pending_launch_target(file_a.clone());
    open_workspace_internal(&file_a, None, &state).unwrap();
    open_workspace_internal(&file_b, None, &state).unwrap();

    let reboot = bootstrap_session_with_samples(None, &state).unwrap();
    assert_eq!(reboot.active_document.as_ref().unwrap().title, "File B");
}

#[test]
fn open_authorized_target_requires_valid_single_use_token() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("auth-open-state.json");
    let doc_path = temp.path().join("doc.md");
    fs::write(&doc_path, "# Authorized Doc").unwrap();

    let state = AppState::new(state_file);
    let token = state.authorize_target(doc_path);

    let stamp1 = state.register_request(None, None);
    let opened = open_authorized_target_with_stamp(token, stamp1, None, &state)
        .expect("single-use authorized token opens target");
    assert_eq!(opened.document.unwrap().title, "Authorized Doc");

    // Replaying the same token or passing an unknown token must be rejected.
    let stamp2 = state.register_request(None, None);
    assert!(open_authorized_target_with_stamp(token, stamp2, None, &state).is_err());
    let stamp3 = state.register_request(None, None);
    assert!(open_authorized_target_with_stamp(token + 42, stamp3, None, &state).is_err());
}

#[test]
fn opening_unrelated_workspace_does_not_clobber_pending_launch_target() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("pending-match-state.json");
    let file_a = temp.path().join("a.md");
    let file_b = temp.path().join("b.md");
    fs::write(&file_a, "# A").unwrap();
    fs::write(&file_b, "# B").unwrap();

    let state = AppState::new(state_file);
    let token = state.set_pending_launch_target_and_authorize(file_b.clone());

    // Opening unrelated file A must preserve pending launch target file B.
    open_workspace_internal(&file_a, None, &state).unwrap();
    let still_pending = state
        .take_pending_launch_target()
        .expect("unrelated open must keep pending launch target");
    assert_eq!(still_pending.authorized_token, Some(token));
    assert!(reader_core::paths_equal(
        &canonical_display_path(&still_pending.path),
        &canonical_display_path(&file_b)
    ));
}

#[test]
fn bootstrap_keeps_recovery_error_when_launch_target_fails() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let state = AppState::new(root.join("state.json"));
    state
        .session
        .lock()
        .unwrap()
        .store
        .suspend_writes("first recovery error");
    state.set_pending_launch_target(root.join("missing.md"));
    let boot = bootstrap_session_with_samples(None, &state).unwrap();
    assert_eq!(
        boot.bootstrap_error.as_deref(),
        Some("first recovery error")
    );
}

#[test]
fn bootstrap_surfaces_error_and_falls_back_when_launch_target_fails() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("bootstrap-fallback-state.json");
    let samples_dir = temp.path().join("samples");
    fs::create_dir_all(&samples_dir).unwrap();
    fs::write(samples_dir.join("welcome.md"), "# Welcome").unwrap();

    let missing_launch = temp.path().join("nonexistent-launch.md");
    let state = AppState::new(state_file);
    let token = state.set_pending_launch_target_and_authorize(missing_launch);

    let boot = bootstrap_session_with_samples(Some(samples_dir), &state).unwrap();
    assert!(boot.bootstrap_error.is_some());
    assert_eq!(boot.consumed_launch_token, Some(token));
    assert!(!boot.opened_file_explicitly);
    assert_eq!(
        boot.active_document.as_ref().unwrap().title,
        "Welcome",
        "should fall back to sample workspace instead of blank state"
    );
}

#[test]
fn mobile_bootstrap_keeps_the_guide_available_without_opening_it() {
    let temp = TempDir::new().unwrap();
    let samples = temp.path().join("samples");
    fs::create_dir(&samples).unwrap();
    fs::write(samples.join("welcome.md"), "# Welcome").unwrap();
    let state = AppState::new(temp.path().join("state.json"));
    let boot = bootstrap_session_with_stamp(Some(samples), state.begin_new_session(), &state, true)
        .unwrap();
    assert!(boot.samples_available);
    assert!(boot.active_document.is_none());
    assert!(boot.workspaces.is_empty());
    assert!(boot.recent_files.is_empty());
    assert!(state.get_active_document_path().is_none());
}

#[test]
fn mobile_bootstrap_restores_shelf_progress_and_defers_reading_until_requested() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("state.json");
    let path = temp.path().join("book.md");
    fs::write(&path, "# Book").unwrap();
    let state = AppState::new(state_file.clone());
    let book = open_workspace_internal(&path, None, &state).unwrap();
    let name = book.document.unwrap().path.unwrap();
    save_reading_position_with_seq(
        &name,
        ReadingPosition {
            locator: None,
            scroll_top: 120.0,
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

    let fresh = AppState::new(state_file);
    let boot = bootstrap_session_with_stamp(None, fresh.begin_new_session(), &fresh, true).unwrap();
    assert_eq!(boot.workspaces.len(), 1);
    assert_eq!(boot.recent_files[0].path, name);
    assert_eq!(boot.reading_progress[&path_compare_key_local(&name)], 0.63);
    assert!(boot.active_document.is_none());
    assert!(boot.active_position.is_none());
    assert!(fresh.get_active_document_path().is_none());

    let resumed = read_markdown_file_impl(&name, &fresh).unwrap();
    assert_eq!(resumed.document.title, "Book");
    assert_eq!(resumed.position.unwrap().scroll_ratio, 0.63);
}

#[test]
fn bootstrap_opens_single_sample_guide_file_instead_of_folder() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("single-guide-state.json");
    let samples_dir = temp.path().join("samples");
    fs::create_dir_all(&samples_dir).unwrap();
    fs::write(samples_dir.join("welcome.md"), "# 留白 · Reed 使用指南\n").unwrap();

    let state = AppState::new(state_file);
    let boot = bootstrap_session_with_samples(Some(samples_dir), &state).unwrap();
    assert_eq!(
        boot.workspace.as_ref().unwrap().kind,
        WorkspaceKind::SingleFile
    );
    assert_eq!(
        boot.active_document.as_ref().unwrap().title,
        "留白 · Reed 使用指南"
    );
}

#[test]
fn bootstrap_migrates_legacy_samples_folder_target_to_single_guide() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("migrate-guide-state.json");
    let samples_dir = temp.path().join("samples");
    fs::create_dir_all(&samples_dir).unwrap();
    let welcome_path = samples_dir.join("welcome.md");
    fs::write(&welcome_path, "# 留白 · Reed 使用指南\n").unwrap();
    let samples_canon = canonical_display_path(&samples_dir);
    let welcome_canon = canonical_display_path(&welcome_path);
    let legacy_recent_path = samples_canon.join("01-welcome.md");

    let state = AppState::new(state_file);
    {
        let mut session = state.session.lock().unwrap();
        let folder_target = WorkspaceTarget {
            kind: WorkspaceKind::Folder,
            path: normalize_display_path(&samples_canon),
        };
        session
            .store
            .update_and_save(|s| {
                s.opened_targets = vec![folder_target.clone()];
                s.last_target = Some(folder_target.clone());
                s.recent_files.push(reader_core::RecentEntry {
                    path: normalize_display_path(&legacy_recent_path),
                    title: "Legacy Welcome".to_string(),
                    file_name: "01-welcome.md".to_string(),
                    last_opened_at: 100,
                    workspace_root: Some(normalize_display_path(&samples_canon)),
                    workspace_kind: Some(WorkspaceKind::Folder),
                });
            })
            .unwrap();
    }

    let boot = bootstrap_session_with_samples(Some(samples_dir), &state).unwrap();
    let ws = boot.workspace.as_ref().unwrap();
    assert_eq!(ws.kind, WorkspaceKind::SingleFile);
    assert!(paths_equal(Path::new(&ws.root_path), &welcome_canon));
    assert!(boot
        .workspaces
        .iter()
        .all(|item| item.kind != WorkspaceKind::Folder));
    assert!(boot
        .recent_files
        .iter()
        .all(|r| r.file_name != "01-welcome.md"));
}

#[test]
fn save_reading_position_ignores_out_of_order_older_sequence() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("pos-seq-state.json");
    let doc = temp.path().join("note.md");
    fs::write(&doc, "# Note").unwrap();
    let doc_str = normalize_display_path(&doc);

    let state = AppState::new(state_file.clone());
    open_workspace_internal(&doc, None, &state).unwrap();
    let seq1 = state.next_position_save_seq();
    let seq2 = state.next_position_save_seq();

    save_reading_position_with_seq(
        &doc_str,
        ReadingPosition {
            locator: None,
            section_total: None,
            scroll_top: 900.0,
            scroll_ratio: 0.9,
            active_heading_id: Some("newer".to_string()),
            section_index: None,
            page_offset_ratio: None,
            updated_at: 200,
        },
        true,
        seq2,
        &state,
    )
    .unwrap();

    // Delayed older seq1 must be ignored so it cannot overwrite seq2.
    save_reading_position_with_seq(
        &doc_str,
        ReadingPosition {
            locator: None,
            section_total: None,
            scroll_top: 100.0,
            scroll_ratio: 0.1,
            active_heading_id: Some("older".to_string()),
            section_index: None,
            page_offset_ratio: None,
            updated_at: 100,
        },
        false,
        seq1,
        &state,
    )
    .unwrap();

    let reloaded = AppState::new(state_file);
    let session = reloaded.session.lock().unwrap();
    let saved = session.store.get_position(&doc_str).unwrap();
    assert_eq!(saved.active_heading_id.as_deref(), Some("newer"));
    assert!((saved.scroll_top - 900.0).abs() < f64::EPSILON);
}

#[test]
fn save_reading_position_handles_deleted_in_scope_doc_without_blocking_and_rejects_outside() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let vault = root.join("vault");
    let outside = root.join("outside");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&outside).unwrap();
    let doc = vault.join("a.md");
    fs::write(&doc, "# A").unwrap();
    let state = AppState::new(root.join("state.json"));
    open_workspace_internal(&vault, None, &state).unwrap();

    fs::remove_file(&doc).unwrap();
    let pos = ReadingPosition {
        locator: None,
        section_total: None,
        scroll_top: 120.0,
        scroll_ratio: 0.4,
        active_heading_id: Some("sec-1".to_string()),
        section_index: None,
        page_offset_ratio: None,
        updated_at: 300,
    };
    let seq = state.next_position_save_seq();
    assert!(save_reading_position_with_seq(
        &normalize_display_path(&doc),
        pos.clone(),
        true,
        seq,
        &state,
    )
    .is_ok());

    let outside_missing = outside.join("gone.md");
    let err_out = save_reading_position_with_seq(
        &normalize_display_path(&outside_missing),
        pos.clone(),
        true,
        state.next_position_save_seq(),
        &state,
    )
    .unwrap_err();
    assert_eq!(err_out, OPAQUE_SCOPE_ERR);

    let inside_unsupported = vault.join("gone.exe");
    let err_unsup = save_reading_position_with_seq(
        &normalize_display_path(&inside_unsupported),
        pos,
        true,
        state.next_position_save_seq(),
        &state,
    )
    .unwrap_err();
    assert_eq!(err_unsup, OPAQUE_SCOPE_ERR);
}

#[test]
fn failed_authorized_open_clears_matching_pending_launch_target() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("failed-launch-clear.json");
    let missing = temp.path().join("missing-launch.md");

    let state = AppState::new(state_file);
    let token = state.set_pending_launch_target_and_authorize(missing);
    let stamp = state.register_request(None, None);
    assert!(open_authorized_target_with_stamp(token, stamp, None, &state).is_err());
    assert!(
        state.take_pending_launch_target().is_none(),
        "failed authorized open must clear matching pending launch target"
    );
}

#[test]
fn open_recent_file_does_not_commit_unrelated_folder_when_truncated() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("recent-truncated.json");
    let docs = temp.path().join("docs");
    let deep = docs.join((0..=13).map(|i| format!("d{i}")).collect::<PathBuf>());
    fs::create_dir_all(&deep).unwrap();

    let top = docs.join("00-top.md");
    let deep_note = deep.join("deep.md");
    fs::write(&top, "# Top").unwrap();
    fs::write(&deep_note, "# Deep Note").unwrap();

    let state = AppState::new(state_file);
    {
        let mut session = state.session.lock().unwrap();
        let deep_str = normalize_display_path(&canonical_display_path(&deep_note));
        let docs_str = normalize_display_path(&canonical_display_path(&docs));
        session
            .store
            .update_and_save(|persisted| {
                persisted.record_open_file(
                    deep_str,
                    "Deep Note".to_string(),
                    "deep.md".to_string(),
                    Some(&WorkspaceTarget {
                        kind: WorkspaceKind::Folder,
                        path: docs_str,
                    }),
                );
            })
            .unwrap();
    }

    let res = open_recent_file_impl(&deep_note.to_string_lossy(), &state).unwrap();
    assert_eq!(res.workspace.kind, WorkspaceKind::SingleFile);
    assert_eq!(res.document.as_ref().unwrap().title, "Deep Note");

    // Ensure `00-top.md` was never polluted into recent files.
    let session = state.session.lock().unwrap();
    assert!(session
        .store
        .state()
        .recent_files
        .iter()
        .all(|entry| entry.file_name != "00-top.md"));
}

#[test]
fn bootstrap_exposes_version_install_kind_and_auto_check_updates() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("updater-bootstrap.json");
    let state = AppState::new(state_file);

    let boot = bootstrap_session_with_samples(None, &state).unwrap();
    assert_eq!(boot.app_version, env!("CARGO_PKG_VERSION"));
    assert!(boot.auto_check_updates);
    assert_eq!(boot.install_kind, crate::updater::InstallKind::Dev);

    assert!(!set_auto_check_updates_impl(false, &state).unwrap());
    let reboot = bootstrap_session_with_samples(None, &state).unwrap();
    assert!(!reboot.auto_check_updates);
}

#[test]
fn bootstrap_exposes_and_toggles_remember_window_bounds() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("window-bounds-state.json");
    let state = AppState::new(state_file);

    let boot = bootstrap_session_with_samples(None, &state).unwrap();
    assert!(boot.remember_window_bounds);

    state.record_normal_window_bounds(1440, 900, 120, 80);
    {
        let mut session = state.session.lock().unwrap();
        let cached = state.current_cached_window_bounds();
        session
            .store
            .update_and_save(|p| p.set_saved_window_bounds(cached))
            .unwrap();
    }
    assert!(state
        .session
        .lock()
        .unwrap()
        .store
        .state()
        .saved_window_bounds
        .is_some());

    assert!(!set_remember_window_bounds_impl(false, &state).unwrap());
    let reboot = bootstrap_session_with_samples(None, &state).unwrap();
    assert!(!reboot.remember_window_bounds);
    assert!(state
        .session
        .lock()
        .unwrap()
        .store
        .state()
        .saved_window_bounds
        .is_none());
    assert!(state.current_cached_window_bounds().is_none());
}

#[test]
fn refresh_active_document_and_workspace_respect_scope_without_reordering_recent() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("refresh-test.json");
    let docs = temp.path().join("docs");
    let outside = temp.path().join("outside.md");
    fs::create_dir_all(&docs).unwrap();
    let a = docs.join("a.md");
    let b = docs.join("b.md");
    fs::write(&a, "# A v1").unwrap();
    fs::write(&b, "# B").unwrap();
    fs::write(&outside, "# Secret").unwrap();

    let state = AppState::new(state_file);
    open_workspace_internal(&docs, Some(&a.to_string_lossy()), &state).unwrap();
    read_markdown_file_impl(&b.to_string_lossy(), &state).unwrap();

    // Recent order is now [b, a]. Refreshing `a` must not bump `a` ahead of `b`.
    fs::write(&a, "# A v2\nUpdated externally").unwrap();
    let stamp = state.register_request(None, None);
    let refreshed =
        refresh_active_document_with_stamp(&a.to_string_lossy(), None, stamp, &state).unwrap();
    assert_eq!(refreshed.title, "A v2");
    assert!(refreshed.html.contains("Updated externally"));

    {
        let session = state.session.lock().unwrap();
        assert_eq!(session.store.state().recent_files[0].file_name, "b.md");
    }

    // Out-of-scope refresh must be rejected.
    let outside_stamp = state.register_request(None, None);
    assert!(refresh_active_document_with_stamp(
        &outside.to_string_lossy(),
        None,
        outside_stamp,
        &state
    )
    .is_err());

    // Creating a new markdown file in docs should appear after refresh_active_workspace.
    let c = docs.join("c.md");
    fs::write(&c, "# C").unwrap();
    let ws_stamp = state.register_request(None, None);
    let refreshed_res = refresh_active_workspace_with_stamp(ws_stamp, &state).unwrap();
    let ws = refreshed_res.workspace.expect("active workspace present");
    assert_eq!(ws.file_count, 3);
    assert!(contains_file(
        &ws,
        &normalize_display_path(&canonical_display_path(&c))
    ));
}

#[test]
fn list_and_export_all_annotations_aggregates_portable_and_app_data() {
    let temp = TempDir::new().unwrap();
    let docs = temp.path().join("docs");
    fs::create_dir_all(&docs).unwrap();
    let note_a = docs.join("alpha.md");
    let note_b = docs.join("beta.md");
    fs::write(&note_a, "# Alpha\n\nPortable highlight quote.\n").unwrap();
    fs::write(&note_b, "# Beta\n\nAppData highlight quote.\n").unwrap();

    let state = AppState::new(temp.path().join("state.json"));
    open_workspace_internal(&docs, Some(&note_a.to_string_lossy()), &state).unwrap();

    // Create a portable annotation in note_a and an app-data annotation in note_b.
    {
        let a_canon = canonical_display_path(&note_a);
        let b_canon = canonical_display_path(&note_b);
        let docs_canon = canonical_display_path(&docs);
        let anchor_a = AnnotationAnchor {
            section_id: None,
            exact: "Portable highlight quote.".to_string(),
            prefix: String::new(),
            suffix: String::new(),
            source_line: 3,
            section_index: None,
            heading_id: None,
            heading_title: Some("Alpha".to_string()),
        };
        let anchor_b = AnnotationAnchor {
            section_id: None,
            exact: "AppData highlight quote.".to_string(),
            prefix: String::new(),
            suffix: String::new(),
            source_line: 3,
            section_index: None,
            heading_id: None,
            heading_title: Some("Beta".to_string()),
        };
        state
            .annotations
            .create_with_root(
                &a_canon,
                Some(&docs_canon),
                anchor_a,
                HighlightColor::Yellow,
                "portable note".to_string(),
            )
            .unwrap();
        state
            .annotations
            .create_with_root(
                &b_canon,
                None,
                anchor_b,
                HighlightColor::Blue,
                "appdata note".to_string(),
            )
            .unwrap();
    }

    let all = list_all_annotations_impl(None, None, &state).unwrap();
    assert_eq!(all.total_documents, 2);
    assert_eq!(all.total_annotations, 2);

    let yellow_only =
        list_all_annotations_impl(Some(HighlightColor::Yellow), None, &state).unwrap();
    assert_eq!(yellow_only.total_documents, 1);
    assert_eq!(yellow_only.total_annotations, 1);
    assert_eq!(yellow_only.groups[0].storage_source, "portable");
    assert_eq!(yellow_only.groups[0].file_name, "alpha.md");
    assert!(
        yellow_only.groups[0]
            .doc_path
            .replace('\\', "/")
            .ends_with("/alpha.md"),
        "expected portable doc_path to end with /alpha.md, got {}",
        yellow_only.groups[0].doc_path
    );

    let by_query = list_all_annotations_impl(None, Some("appdata note"), &state).unwrap();
    assert_eq!(by_query.total_documents, 1);
    assert_eq!(by_query.groups[0].file_name, "beta.md");

    let md = export_all_annotations_markdown_impl(None, None, &state).unwrap();
    assert!(md.contains("# 全局批注汇总"));
    assert!(md.contains("Portable highlight quote."));
    assert!(md.contains("AppData highlight quote."));
    assert!(export_all_annotations_markdown_impl(None, Some("no-such-match"), &state).is_err());

    // Equal timestamps, same original ID, two independently edited note bodies.
    let mut other = state
        .annotations
        .list_with_root(&note_a, Some(&docs))
        .unwrap()[0]
        .clone();
    other.note = "Independent revision".into();
    state
        .annotations
        .merge_annotations_with_root(&note_a, None, &[other])
        .unwrap();
    let all = list_all_annotations_impl(None, None, &state).unwrap();
    assert_eq!(all.total_annotations, 3);
    assert_eq!(
        list_all_annotations_impl(None, Some("Independent revision"), &state)
            .unwrap()
            .total_annotations,
        1
    );

    // Restore a serialized backup into an entirely different, empty app folder.
    let recovery = temp.path().join("recovery");
    let target = recovery.join("docs");
    fs::create_dir_all(&target).unwrap();
    for name in ["alpha.md", "beta.md"] {
        fs::copy(docs.join(name), target.join(name)).unwrap();
    }
    let fresh = AppState::new(recovery.join("state.json"));
    open_workspace_internal(&target, None, &fresh).unwrap();
    let bytes = serde_json::to_vec(&build_sync_backup_bundle(&state).unwrap()).unwrap();
    let summary =
        apply_sync_backup_bundle(serde_json::from_slice(&bytes).unwrap(), &fresh).unwrap();
    assert_eq!(summary.restored_documents, 2);
    assert_eq!(summary.merged_annotations, 3);
    for original in all.groups {
        let recovered = fresh
            .annotations
            .list(&target.join(&original.file_name))
            .unwrap();
        assert_eq!(recovered.len(), original.annotations.len());
        for item in original.annotations {
            assert!(recovered.contains(&item));
        }
    }
}

#[test]
fn multi_root_shelf_persists_coexists_reuses_folder_and_closes_roots() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("shelf-state.json");
    let folder_a = temp.path().join("folder-a");
    let folder_b = temp.path().join("folder-b");
    fs::create_dir_all(&folder_a).unwrap();
    fs::create_dir_all(&folder_b).unwrap();
    let a1 = folder_a.join("a1.md");
    let a2 = folder_a.join("a2.md");
    let b1 = folder_b.join("b1.md");
    let single = temp.path().join("loose.md");
    fs::write(&a1, "# A1").unwrap();
    fs::write(&a2, "# A2").unwrap();
    fs::write(&b1, "# B1").unwrap();
    fs::write(&single, "# Loose").unwrap();

    let state = AppState::new(state_file.clone());
    open_workspace_internal(&folder_a, None, &state).unwrap();
    let res_b = open_workspace_internal(&folder_b, None, &state).unwrap();
    assert_eq!(res_b.workspaces.len(), 2);

    let res_s = open_workspace_internal(&single, None, &state).unwrap();
    assert_eq!(res_s.workspaces.len(), 3);

    // Opening a2.md inside already-opened folder_a reuses folder_a without adding a duplicate root.
    let res_a2 = open_workspace_internal(&a2, None, &state).unwrap();
    assert_eq!(res_a2.workspaces.len(), 3);
    assert_eq!(res_a2.workspace.display_name, "folder-a");
    assert_eq!(res_a2.document.as_ref().unwrap().title, "A2");

    // Reloading AppState restores all 3 roots and active document.
    let reloaded = AppState::new(state_file);
    let boot = bootstrap_session_with_samples(None, &reloaded).unwrap();
    assert_eq!(boot.workspaces.len(), 3);
    assert_eq!(boot.active_document.as_ref().unwrap().title, "A2");

    // Closing non-active root (`single`) leaves active doc untouched and keeps file on disk.
    let close_non_active = reloaded.register_request(None, None);
    let closed = close_workspace_root_with_stamp(
        &single.to_string_lossy(),
        boot.active_document
            .as_ref()
            .and_then(|d| d.path.as_deref()),
        close_non_active,
        &reloaded,
    )
    .unwrap();
    assert!(!closed.active_changed);
    assert_eq!(closed.workspaces.len(), 2);
    assert!(single.exists());

    // Closing active root (`folder-a`) falls back cleanly to `folder-b`.
    let close_active = reloaded.register_request(None, None);
    let closed2 = close_workspace_root_with_stamp(
        &folder_a.to_string_lossy(),
        boot.active_document
            .as_ref()
            .and_then(|d| d.path.as_deref()),
        close_active,
        &reloaded,
    )
    .unwrap();
    assert!(closed2.active_changed);
    assert_eq!(closed2.workspaces.len(), 1);
    assert_eq!(closed2.workspace.as_ref().unwrap().display_name, "folder-b");
    assert_eq!(closed2.document.as_ref().unwrap().title, "B1");
}

#[test]
fn book_metadata_and_batch_tags_enforce_scope_and_persist() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("metadata-tags-state.json");
    let docs = temp.path().join("docs");
    let outside = temp.path().join("outside");
    fs::create_dir_all(&docs).unwrap();
    fs::create_dir_all(&outside).unwrap();

    let a = docs.join("alpha.md");
    let b = docs.join("beta.md");
    let secret = outside.join("secret.md");
    fs::write(&a, "# Alpha").unwrap();
    fs::write(&b, "# Beta").unwrap();
    fs::write(&secret, "# Secret").unwrap();
    let a_canon = normalize_display_path(&canonical_display_path(&a));
    let b_canon = normalize_display_path(&canonical_display_path(&b));
    let secret_canon = normalize_display_path(&canonical_display_path(&secret));
    let a_key = path_compare_key_local(&a_canon);
    let b_key = path_compare_key_local(&b_canon);
    let secret_key = path_compare_key_local(&secret_canon);

    let state = AppState::new(state_file.clone());
    open_workspace_internal(&docs, Some(&a_canon), &state).unwrap();

    // Valid metadata write persists to disk.
    let metadata = set_book_metadata_impl(
        &a_canon,
        Some("Alpha Title".to_string()),
        Some("Alpha Author".to_string()),
        Some("Alpha Description".to_string()),
        &state,
    )
    .unwrap();
    let saved = metadata
        .get(&a_key)
        .expect("metadata should be returned for the scoped file");
    assert_eq!(saved.title.as_deref(), Some("Alpha Title"));
    assert_eq!(saved.author.as_deref(), Some("Alpha Author"));
    assert_eq!(saved.description.as_deref(), Some("Alpha Description"));
    assert!(fs::read_to_string(&state_file)
        .unwrap()
        .contains("Alpha Title"));

    // Out-of-scope metadata write is rejected and does not pollute existing data.
    assert!(set_book_metadata_impl(
        &secret_canon,
        Some("Stolen".to_string()),
        None,
        None,
        &state,
    )
    .is_err());
    let metadata_after_reject = state
        .session
        .lock()
        .unwrap()
        .store
        .state()
        .book_metadata
        .clone();
    assert_eq!(
        metadata_after_reject.get(&a_key).unwrap().title.as_deref(),
        Some("Alpha Title")
    );
    assert!(!metadata_after_reject.contains_key(&secret_key));

    // Clearing metadata clears title/author/description and persists the clear.
    let cleared = set_book_metadata_impl(&a_canon, None, None, None, &state).unwrap();
    assert!(!cleared.contains_key(&a_key));
    assert!(!fs::read_to_string(&state_file)
        .unwrap()
        .contains("Alpha Title"));

    // Two valid files receive tags in a single batch.
    let paths = vec![a_canon.clone(), b_canon.clone()];
    let keys = [&a_key, &b_key];
    let add_tags = vec!["rust".to_string(), "shelf".to_string()];
    let tags = batch_update_book_tags_impl(&paths, &add_tags, &[], &state).unwrap();
    for key in keys {
        let entry = tags
            .get(key)
            .expect("tags should be returned for each file");
        assert!(entry.iter().any(|tag| tag == "rust"));
        assert!(entry.iter().any(|tag| tag == "shelf"));
    }

    // One out-of-scope path rejects the whole batch with no partial tag writes.
    assert!(batch_update_book_tags_impl(
        &[a_canon.clone(), secret_canon.clone()],
        &["poisoned".to_string()],
        &[],
        &state,
    )
    .is_err());
    let tags_after_reject = state
        .session
        .lock()
        .unwrap()
        .store
        .state()
        .book_tags
        .clone();
    assert!(tags_after_reject
        .get(&a_key)
        .unwrap()
        .iter()
        .all(|tag| tag != "poisoned"));
    assert!(tags_after_reject
        .get(&b_key)
        .unwrap()
        .iter()
        .all(|tag| tag != "poisoned"));

    // Removing a tag updates both legal files and persists.
    let tags = batch_update_book_tags_impl(&paths, &[], &["rust".to_string()], &state).unwrap();
    for key in keys {
        let entry = tags
            .get(key)
            .expect("tags should be returned after removal");
        assert!(!entry.iter().any(|tag| tag == "rust"));
        assert!(entry.iter().any(|tag| tag == "shelf"));
    }
    assert!(fs::read_to_string(&state_file).unwrap().contains("shelf"));
}

#[test]
fn batch_remove_library_items_removes_only_single_file_shelf_roots() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("batch-remove-state.json");
    let single_a = temp.path().join("single-a.md");
    let single_b = temp.path().join("single-b.md");
    fs::write(&single_a, "# Single A").unwrap();
    fs::write(&single_b, "# Single B").unwrap();

    let state = AppState::new(state_file);
    open_workspace_internal(&single_a, None, &state).unwrap();
    open_workspace_internal(&single_b, None, &state).unwrap();
    let a_canon = normalize_display_path(&canonical_display_path(&single_a));
    let b_canon = normalize_display_path(&canonical_display_path(&single_b));
    read_markdown_file_impl(&a_canon, &state).unwrap();
    read_markdown_file_impl(&b_canon, &state).unwrap();
    assert_eq!(state.session.lock().unwrap().workspaces.len(), 2);

    let stamp = state.register_request(None, None);
    let res = batch_remove_library_items_with_stamp(
        &[a_canon.clone(), b_canon.clone()],
        None,
        stamp,
        &state,
    )
    .unwrap();

    // All SingleFile shelf roots are removed from workspaces/opened_targets.
    assert!(res.workspaces.is_empty());
    let session = state.session.lock().unwrap();
    assert!(session.workspaces.is_empty());
    assert!(session.store.state().opened_targets.is_empty());
    drop(session);

    // Isolation semantics: recent records and files on disk are preserved.
    assert!(res
        .recent_files
        .iter()
        .any(|r| r.file_name == "single-a.md"));
    assert!(res
        .recent_files
        .iter()
        .any(|r| r.file_name == "single-b.md"));
    assert!(single_a.exists());
    assert!(single_b.exists());
}

#[test]
fn rename_remove_recent_and_trash_enforce_scope_and_update_state() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("ops-state.json");
    let docs = temp.path().join("docs");
    let outside = temp.path().join("outside");
    fs::create_dir_all(&docs).unwrap();
    fs::create_dir_all(&outside).unwrap();

    let a = docs.join("alpha.md");
    let b = docs.join("beta.md");
    let secret = outside.join("secret.md");
    fs::write(&a, "# Alpha").unwrap();
    fs::write(&b, "# Beta").unwrap();
    fs::write(&secret, "# Secret").unwrap();

    let state = AppState::new(state_file);
    open_workspace_internal(&docs, Some(&a.to_string_lossy()), &state).unwrap();

    // Reject invalid filenames & out-of-scope renames.
    let s1 = state.register_request(None, None);
    assert!(
        rename_scoped_file_with_stamp(&a.to_string_lossy(), "../evil.md", None, s1, &state)
            .is_err()
    );
    let s2 = state.register_request(None, None);
    assert!(
        rename_scoped_file_with_stamp(&a.to_string_lossy(), "alpha.exe", None, s2, &state).is_err()
    );
    let s3 = state.register_request(None, None);
    assert!(
        rename_scoped_file_with_stamp(&a.to_string_lossy(), "CON.md", None, s3, &state).is_err()
    );
    let s4 = state.register_request(None, None);
    assert!(
        rename_scoped_file_with_stamp(&a.to_string_lossy(), "beta.md", None, s4, &state).is_err()
    );
    let s5 = state.register_request(None, None);
    assert!(rename_scoped_file_with_stamp(
        &secret.to_string_lossy(),
        "stolen.md",
        None,
        s5,
        &state
    )
    .is_err());

    let queued_before_rename = state.next_position_save_seq();
    // Rename active alpha.md -> gamma.md
    let a_canon = normalize_display_path(&canonical_display_path(&a));
    let s6 = state.register_request(None, None);
    let renamed =
        rename_scoped_file_with_stamp(&a_canon, "gamma.md", Some(&a_canon), s6, &state).unwrap();
    assert!(renamed.active_changed);
    let gamma = docs.join("gamma.md");
    assert!(gamma.exists());
    assert!(!a.exists());
    assert_eq!(
        renamed.document.as_ref().unwrap().file_name.as_deref(),
        Some("gamma.md")
    );
    assert_eq!(renamed.recent_files[0].file_name, "gamma.md");

    // Trash rejects out-of-scope file and folder path.
    let s7 = state.register_request(None, None);
    assert!(trash_scoped_file_with_deleter(
        &secret.to_string_lossy(),
        None,
        s7,
        &state,
        |_| Ok(())
    )
    .is_err());
    let s8 = state.register_request(None, None);
    assert!(
        trash_scoped_file_with_deleter(&docs.to_string_lossy(), None, s8, &state, |_| Ok(()))
            .is_err()
    );

    // Trash active gamma.md (using temp fs::remove_file deleter in unit test) falls back to beta.md.
    let gamma_canon = normalize_display_path(&canonical_display_path(&gamma));
    {
        let session = state.session.lock().unwrap();
        for path in [&a_canon, &gamma_canon] {
            assert!(session.last_position_save_seq[&position_seq_key(path)] > queued_before_rename);
        }
    }
    let queued_before_trash = state.next_position_save_seq();
    let s9 = state.register_request(None, None);
    let trashed =
        trash_scoped_file_with_deleter(&gamma_canon, Some(&gamma_canon), s9, &state, |p| {
            fs::remove_file(p).map_err(|e| e.to_string())
        })
        .unwrap();
    assert!(trashed.active_changed);
    assert!(
        state.session.lock().unwrap().last_position_save_seq[&position_seq_key(&gamma_canon)]
            > queued_before_trash
    );
    assert!(!gamma.exists());
    assert_eq!(
        trashed.document.as_ref().unwrap().file_name.as_deref(),
        Some("beta.md")
    );
    assert!(trashed
        .recent_files
        .iter()
        .all(|r| r.file_name != "gamma.md"));

    // Removing beta from recent list does not delete beta.md from disk.
    let b_canon = normalize_display_path(&canonical_display_path(&b));
    read_markdown_file_impl(&b_canon, &state).unwrap();
    let after_remove = remove_recent_file_impl(&b_canon, &state).unwrap();
    assert!(after_remove.iter().all(|r| r.file_name != "beta.md"));
    assert!(b.exists());
}

#[test]
fn remove_library_item_removes_single_file_workspace_root_while_preserving_recent_favorite_and_disk_file(
) {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("remove-item-state.json");
    let single_a = temp.path().join("single-a.md");
    let single_b = temp.path().join("single-b.md");
    fs::write(&single_a, "# Single A").unwrap();
    fs::write(&single_b, "# Single B").unwrap();

    let state = AppState::new(state_file);
    open_workspace_internal(&single_a, None, &state).unwrap();
    open_workspace_internal(&single_b, None, &state).unwrap();
    let a_canon = normalize_display_path(&canonical_display_path(&single_a));
    let b_canon = normalize_display_path(&canonical_display_path(&single_b));
    toggle_favorite_file_impl(&a_canon, Some("Single A"), &state).unwrap();

    let stamp = state.register_request(None, None);
    let res = remove_library_item_with_stamp(&a_canon, Some(&b_canon), stamp, &state).unwrap();
    assert!(!res.active_changed);
    assert_eq!(res.workspaces.len(), 1);
    assert!(paths_equal(
        Path::new(&res.workspaces[0].root_path),
        Path::new(&b_canon)
    ));
    // Isolation semantics: only the SingleFile shelf root is removed;
    // recent/favorite records are preserved.
    assert!(res
        .recent_files
        .iter()
        .any(|r| r.file_name == "single-a.md"));
    assert!(res
        .favorite_files
        .iter()
        .any(|f| f.file_name == "single-a.md"));
    assert!(single_a.exists());
}

#[test]
fn clear_recent_files_and_reset_reading_position_and_clear_library_records_work_cleanly() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("clear-ops-state.json");
    let docs = temp.path().join("docs");
    fs::create_dir_all(&docs).unwrap();
    let note = docs.join("note.md");
    fs::write(&note, "# Note").unwrap();
    let note_canon = normalize_display_path(&canonical_display_path(&note));

    let state = AppState::new(state_file);
    open_workspace_internal(&docs, Some(&note_canon), &state).unwrap();
    toggle_favorite_file_impl(&note_canon, Some("Note"), &state).unwrap();
    save_reading_position_with_seq(
        &note_canon,
        ReadingPosition {
            locator: None,
            section_total: None,
            scroll_top: 240.0,
            scroll_ratio: 0.5,
            active_heading_id: None,
            section_index: None,
            page_offset_ratio: None,
            updated_at: 42,
        },
        true,
        0,
        &state,
    )
    .unwrap();

    assert!(reset_reading_position_impl(&note_canon, &state).unwrap());
    assert!(!reset_reading_position_impl(&note_canon, &state).unwrap());

    let cleared_recent = clear_recent_files_impl(&state).unwrap();
    assert_eq!(cleared_recent.removed_count, 1);
    assert!(cleared_recent.recent_files.is_empty());

    // clear_recent_files must not remove the shelf workspace root; reading the
    // file again re-populates recent_files without touching the shelf.
    read_markdown_file_impl(&note_canon, &state).unwrap();

    let clear_stamp = state.register_request(None, None);
    let cleared_lib = clear_library_records_with_stamp(clear_stamp, &state).unwrap();
    assert!(cleared_lib.active_changed);
    assert!(cleared_lib.workspaces.is_empty());
    // Isolation semantics: clear_library_records only clears shelf roots and
    // preserves recent_files/favorite_files.
    assert!(cleared_lib
        .recent_files
        .iter()
        .any(|r| r.file_name == "note.md"));
    assert!(cleared_lib
        .favorite_files
        .iter()
        .any(|f| f.file_name == "note.md"));
    assert!(cleared_lib.document.is_none());
    assert!(note.exists());
}

#[test]
fn browse_mode_single_file_uses_ephemeral_workspace_without_polluting_shelf() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("browse-ephemeral-state.json");
    let file = temp.path().join("browse.md");
    fs::write(&file, "# Browse").unwrap();
    let file_str = normalize_display_path(&canonical_display_path(&file));

    let state = AppState::new(state_file);
    let stamp = state.register_request(None, None);
    let tok = state.authorize_targets(vec![PathBuf::from(file_str.clone())]);
    let opened =
        open_authorized_target_with_stamp(tok, stamp, Some(OpenTargetMode::Browse), &state)
            .unwrap();

    assert!(opened.workspaces.is_empty());
    assert!(state
        .session
        .lock()
        .unwrap()
        .store
        .state()
        .opened_targets
        .is_empty());
    assert!(opened
        .recent_files
        .iter()
        .any(|r| r.file_name == "browse.md"));
    assert!(state.get_ephemeral_workspace().is_some());
    assert!(validate_scoped_annotation_doc(&file_str, &state).is_ok());
    save_reading_position_with_seq(
        &file_str,
        ReadingPosition {
            locator: None,
            section_total: None,
            scroll_top: 120.0,
            scroll_ratio: 0.25,
            active_heading_id: None,
            section_index: None,
            page_offset_ratio: None,
            updated_at: 7,
        },
        true,
        0,
        &state,
    )
    .unwrap();
    assert!(reset_reading_position_impl(&file_str, &state).unwrap());
}

#[test]
fn import_during_reading_keeps_live_document_scope_and_startup_target() {
    let tmp = TempDir::new().unwrap();
    let a = tmp.path().join("a.md");
    fs::write(&a, "# A").unwrap();
    let other = tmp.path().join("other");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("b.md"), "# B").unwrap();
    let state = AppState::new(tmp.path().join("state.json"));
    open_workspace_internal(&a, None, &state).unwrap();
    let previous = state
        .session
        .lock()
        .unwrap()
        .store
        .state()
        .last_target
        .clone();
    let active = ensure_active_exportable_document(&state).unwrap();
    let token = state.authorize_targets(vec![other]);
    let stamp = state.register_request(None, None);
    let res = open_authorized_target_with_stamp(token, stamp, Some(OpenTargetMode::Import), &state)
        .unwrap();
    assert!(res.document.is_none());
    assert_eq!(ensure_active_exportable_document(&state).unwrap(), active);
    assert!(state.get_active_scope().unwrap().allows_document(&active));
    assert_eq!(
        state.session.lock().unwrap().store.state().last_target,
        previous
    );
}

#[test]
fn shelf_progress_is_global_and_reset_invalidates_late_position_saves() {
    let tmp = TempDir::new().unwrap();
    let state = AppState::new(tmp.path().join("state.json"));
    let file = tmp.path().join("a.txt");
    fs::write(&file, "hello").unwrap();
    open_workspace_internal(&file, None, &state).unwrap();
    let path = normalize_display_path(&canonical_display_path(&file));
    let pos = ReadingPosition {
        locator: None,
        scroll_top: 100.0,
        scroll_ratio: 0.2,
        active_heading_id: None,
        section_index: Some(7),
        section_total: Some(10),
        page_offset_ratio: None,
        updated_at: 10,
    };
    save_reading_position_with_seq(
        &path,
        pos.clone(),
        true,
        state.next_position_save_seq(),
        &state,
    )
    .unwrap();
    assert_eq!(
        collect_reading_progress_map(&state)[&path_compare_key_local(&path)],
        0.72
    );
    let reopened = AppState::new(tmp.path().join("state.json"));
    let recovered = reopened
        .session
        .lock()
        .unwrap()
        .store
        .get_position(&path)
        .unwrap();
    assert_eq!(recovered.section_total, Some(10));
    assert_eq!(recovered.scroll_ratio, 0.2);
    open_workspace_internal(&file, None, &reopened).unwrap();
    assert_eq!(
        collect_reading_progress_map(&reopened)[&path_compare_key_local(&path)],
        0.72
    );
    let pending = state.next_position_save_seq();
    assert!(reset_reading_position_impl(&path, &state).unwrap());
    save_reading_position_with_seq(&path, pos, false, pending, &state).unwrap();
    assert!(!collect_reading_progress_map(&state).contains_key(&path_compare_key_local(&path)));
}

#[test]
fn rejected_history_save_restores_file_name_and_position() {
    let tmp = TempDir::new().unwrap();
    let a = tmp.path().join("a.md");
    fs::write(&a, "# A").unwrap();
    let file = tmp.path().join("state.json");
    let state = AppState::new(file.clone());
    open_workspace_internal(&a, None, &state).unwrap();
    let p = a.to_string_lossy();
    save_reading_position_with_seq(
        &p,
        ReadingPosition {
            locator: None,
            scroll_top: 0.0,
            scroll_ratio: 0.6,
            active_heading_id: None,
            section_index: None,
            section_total: None,
            page_offset_ratio: None,
            updated_at: 10,
        },
        true,
        1,
        &state,
    )
    .unwrap();
    fs::rename(&file, tmp.path().join("saved-state.json")).unwrap();
    fs::create_dir(&file).unwrap();
    let res = rename_scoped_file_with_stamp(
        &p,
        "b.md",
        Some(&p),
        state.register_request(None, None),
        &state,
    );
    assert!(res.is_err());
    assert!(a.exists());
    assert!(!tmp.path().join("b.md").exists());
    assert_eq!(
        state
            .session
            .lock()
            .unwrap()
            .store
            .get_position(&p)
            .unwrap()
            .scroll_ratio,
        0.6
    );
}

#[test]
fn backup_rejects_unreadable_and_truncated_scans() {
    let tmp = TempDir::new().unwrap();
    let state = AppState::new(tmp.path().join("state.json"));
    let dir = tmp.path().join("annotations");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("0.json");
    fs::write(&path, "{").unwrap();
    assert!(build_sync_backup_bundle(&state).is_err());
    // Each valid file fits the per-document limit. Together they exceed 20 MiB.
    let padding = " ".repeat(3 * 1024 * 1024);
    for i in 0..7 {
        let json = serde_json::json!({"version":1,"docPath":format!("book{i}.md"),
            "annotations":[{"id":"ann", "anchor":{"exact":"quote","prefix":"","suffix":"","sourceLine":1},"createdAt":1,"updatedAt":1}]});
        fs::write(dir.join(format!("{i}.json")), format!("{json}{padding}")).unwrap();
    }
    assert!(build_sync_backup_bundle(&state)
        .unwrap_err()
        .contains("20 MiB"));
}

#[test]
fn import_mode_adds_to_shelf_without_polluting_recent_files() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("import-shelf-state.json");
    let file = temp.path().join("import.md");
    fs::write(&file, "# Import").unwrap();
    let file_str = normalize_display_path(&canonical_display_path(&file));

    let state = AppState::new(state_file);
    let stamp = state.register_request(None, None);
    let tok = state.authorize_targets(vec![PathBuf::from(file_str.clone())]);
    let opened =
        open_authorized_target_with_stamp(tok, stamp, Some(OpenTargetMode::Import), &state)
            .unwrap();

    assert!(opened.document.is_none());
    assert!(!opened.opened_file_explicitly);
    assert_eq!(opened.workspaces.len(), 1);
    assert!(opened.recent_files.is_empty());
    let workspace_root = normalize_display_path(&canonical_display_path(Path::new(
        &opened.workspaces[0].root_path,
    )));
    assert!(paths_equal(
        Path::new(&workspace_root),
        Path::new(&file_str)
    ));
}

#[test]
fn add_to_shelf_promotes_ephemeral_and_recent_file_without_touching_history() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("promote-state.json");
    let file = temp.path().join("promote.md");
    fs::write(&file, "# Promote").unwrap();
    let file_str = normalize_display_path(&canonical_display_path(&file));

    let state = AppState::new(state_file);
    let stamp = state.register_request(None, None);
    let tok = state.authorize_targets(vec![PathBuf::from(file_str.clone())]);
    let opened =
        open_authorized_target_with_stamp(tok, stamp, Some(OpenTargetMode::Browse), &state)
            .unwrap();
    assert!(opened.workspaces.is_empty());
    assert!(opened
        .recent_files
        .iter()
        .any(|r| r.file_name == "promote.md"));
    assert!(state.get_ephemeral_workspace().is_some());

    let stamp2 = state.register_request(None, None);
    let added = add_to_shelf_with_stamp(&file_str, stamp2, &state).unwrap();
    assert_eq!(added.workspaces.len(), 1);
    assert!(state.get_ephemeral_workspace().is_none());
    assert_eq!(added.recent_files.len(), 1);
    let promoted_root = normalize_display_path(&canonical_display_path(Path::new(
        &added.workspaces[0].root_path,
    )));
    assert!(paths_equal(Path::new(&promoted_root), Path::new(&file_str)));

    let stamp3 = state.register_request(None, None);
    let removed = remove_library_item_with_stamp(&file_str, None, stamp3, &state).unwrap();
    assert!(removed.workspaces.is_empty());
    assert_eq!(removed.recent_files.len(), 1);

    let stamp4 = state.register_request(None, None);
    let reopened = open_recent_file_with_stamp(&file_str, stamp4, &state).unwrap();
    assert!(reopened.workspaces.is_empty());
    assert!(state
        .session
        .lock()
        .unwrap()
        .store
        .state()
        .opened_targets
        .is_empty());
    assert_eq!(reopened.recent_files.len(), 1);
}

#[test]
fn blocks_renaming_or_trashing_non_documents_and_ignored_dirs_and_hardens_reserved_names() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("sec-ops.json");
    let docs = temp.path().join("docs");
    let git_dir = docs.join(".git");
    fs::create_dir_all(&git_dir).unwrap();
    let env_file = docs.join(".env");
    let git_note = git_dir.join("notes.md");
    let ok_note = docs.join("ok.md");
    fs::write(&env_file, "SECRET=123").unwrap();
    fs::write(&git_note, "# Internal").unwrap();
    fs::write(&ok_note, "# OK").unwrap();

    let state = AppState::new(state_file.clone());
    open_workspace_internal(&docs, None, &state).unwrap();

    // P0: cannot rename .env -> leak.txt or read it back!
    let s1 = state.register_request(None, None);
    assert!(rename_scoped_file_with_stamp(
        &env_file.to_string_lossy(),
        "leak.txt",
        Some(&env_file.to_string_lossy()),
        s1,
        &state
    )
    .is_err());
    assert!(env_file.exists());

    // P0: cannot trash .env or .git/notes.md!
    let s2 = state.register_request(None, None);
    assert!(trash_scoped_file_with_deleter(
        &env_file.to_string_lossy(),
        None,
        s2,
        &state,
        |_| panic!("must not delete .env")
    )
    .is_err());
    let s3 = state.register_request(None, None);
    assert!(trash_scoped_file_with_deleter(
        &git_note.to_string_lossy(),
        None,
        s3,
        &state,
        |_| panic!("must not delete .git/notes.md")
    )
    .is_err());

    // Windows reserved names with trailing space or 0 index rejected.
    assert!(validate_new_file_name("CON .md").is_err());
    assert!(validate_new_file_name("COM0.md").is_err());
    assert!(validate_new_file_name("LPT0.txt").is_err());

    // Multi-file open with [bad.exe, ok.md] commits ok.md cleanly without error divergence.
    let bad_exe = temp.path().join("bad.exe");
    fs::write(&bad_exe, b"MZ").unwrap();
    let tok = state.authorize_targets(vec![bad_exe, ok_note.clone()]);
    let s4 = state.register_request(None, None);
    let batch_res = open_authorized_target_with_stamp(tok, s4, None, &state).unwrap();
    assert_eq!(batch_res.document.as_ref().unwrap().title, "OK");

    // Close rollback: read-only state file must leave in-memory `session.workspaces` intact.
    let mut perms = fs::metadata(&state_file).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&state_file, perms).unwrap();
    let s5 = state.register_request(None, None);
    assert!(close_workspace_root_with_stamp(&docs.to_string_lossy(), None, s5, &state).is_err());
    let mut restore = fs::metadata(&state_file).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    restore.set_readonly(false);
    fs::set_permissions(&state_file, restore).unwrap();
    assert!(!state.get_workspaces().is_empty());
}

#[test]
fn renaming_single_file_markdown_away_never_leaks_mdasset_format_to_pdf() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("mdasset-leak.json");
    let pdf_dir = temp.path().join("pdf-dir");
    let md_dir = temp.path().join("md-dir");
    fs::create_dir_all(&pdf_dir).unwrap();
    fs::create_dir_all(&md_dir).unwrap();
    let pdf = pdf_dir.join("statement.pdf");
    let md = md_dir.join("note.md");
    fs::write(&pdf, b"%PDF-1.4\n%%EOF\n").unwrap();
    fs::write(&md, "# Note").unwrap();

    let state = AppState::new(state_file);
    open_workspace_internal(&pdf, None, &state).unwrap();
    open_workspace_internal(&md, None, &state).unwrap();
    assert!(state.get_active_mdasset_scope().is_some());

    // Rename note.md without passing active_path: `session.active` must stay on note2.md
    // and never leak `Some(Markdown)` onto statement.pdf.
    let s = state.register_request(None, None);
    rename_scoped_file_with_stamp(&md.to_string_lossy(), "note2.md", None, s, &state).unwrap();
    let active = state.get_active_workspace().unwrap();
    assert!(active.snapshot.root_path.ends_with("note2.md"));
    assert_eq!(
        state
            .get_active_document_path()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())),
        Some("note2.md".to_string())
    );

    // Removing note2.md falls back to statement.pdf with mdasset scope disabled.
    let note2 = md_dir.join("note2.md");
    let s2 = state.register_request(None, None);
    trash_scoped_file_with_deleter(
        &note2.to_string_lossy(),
        Some(&note2.to_string_lossy()),
        s2,
        &state,
        |p| fs::remove_file(p).map_err(|e| e.to_string()),
    )
    .unwrap();
    assert!(state.get_active_mdasset_scope().is_none());
}

#[test]
fn renaming_secondary_single_file_html_sets_asset_root_to_parent_dir() {
    let temp = TempDir::new().unwrap();
    let dir = temp.path().join("split-docs");
    fs::create_dir_all(&dir).unwrap();
    let main_md = dir.join("main.md");
    let sec_html = dir.join("side.html");
    fs::write(&main_md, "# Main").unwrap();
    fs::write(&sec_html, "<h1>Side</h1>").unwrap();

    let state = AppState::new(temp.path().join("state-sec-rename.json"));
    open_workspace_internal(&main_md, None, &state).unwrap();
    open_workspace_internal(&sec_html, None, &state).unwrap();
    read_secondary_document_impl(&sec_html.to_string_lossy(), None, &state).unwrap();

    let req_seq = state.register_request(None, None);
    rename_scoped_file_with_stamp(
        &sec_html.to_string_lossy(),
        "side-renamed.html",
        None,
        req_seq,
        &state,
    )
    .expect("rename secondary html");

    let renamed_path = reader_core::canonical_display_path(&dir.join("side-renamed.html"));
    let expected_parent = reader_core::canonical_display_path(&dir);
    let sec_scope = state
        .get_secondary_mdasset_scope()
        .expect("secondary html mdasset scope must stay enabled");
    assert!(reader_core::paths_equal(
        sec_scope.asset_root(),
        &expected_parent
    ));
    assert!(!reader_core::paths_equal(
        sec_scope.asset_root(),
        &renamed_path
    ));
}

#[test]
fn renaming_secondary_single_file_docx_preserves_bookasset_scope_and_blocks_mdasset() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    let temp = TempDir::new().unwrap();
    let dir = temp.path().join("split-docx");
    fs::create_dir_all(&dir).unwrap();
    let main_md = dir.join("main.md");
    let sec_docx = dir.join("side.docx");
    fs::write(&main_md, "# Main").unwrap();

    {
        let file = fs::File::create(&sec_docx).unwrap();
        let mut writer = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        writer.start_file("word/document.xml", opts).unwrap();
        writer
            .write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body><w:p><w:r><w:t>Hello</w:t></w:r></w:p></w:body>
</w:document>"#,
            )
            .unwrap();
        writer.finish().unwrap();
    }

    let state = AppState::new(temp.path().join("state-sec-docx-rename.json"));
    open_workspace_internal(&main_md, None, &state).unwrap();
    open_workspace_internal(&sec_docx, None, &state).unwrap();
    read_secondary_document_impl(&sec_docx.to_string_lossy(), None, &state).unwrap();

    let req_seq = state.register_request(None, None);
    rename_scoped_file_with_stamp(
        &sec_docx.to_string_lossy(),
        "side-renamed.docx",
        None,
        req_seq,
        &state,
    )
    .expect("rename secondary docx");

    let renamed_path = reader_core::canonical_display_path(&dir.join("side-renamed.docx"));
    let sec_scope = state
        .get_secondary_scope()
        .expect("secondary docx scope must stay preserved for bookasset");
    assert!(sec_scope.allows_document(Path::new(&renamed_path)));
    assert!(state.get_secondary_mdasset_scope().is_none());
}

#[test]
fn search_workspace_enforces_scope_filters_and_counts_pdfs() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("state.json");
    let dir_a = temp.path().join("folder-a");
    let dir_b = temp.path().join("folder-b");
    let outside = temp.path().join("outside");
    fs::create_dir_all(&dir_a).unwrap();
    fs::create_dir_all(&dir_b).unwrap();
    fs::create_dir_all(&outside).unwrap();

    fs::write(
        dir_a.join("guide.md"),
        "# Guide\nKeyword horizon appears here.\n",
    )
    .unwrap();
    fs::write(dir_a.join("notes.txt"), "Another horizon line.\n").unwrap();
    fs::write(dir_a.join("scan.pdf"), b"%PDF-1.4\n%%EOF\n").unwrap();
    fs::write(dir_b.join("memo.md"), "Folder B horizon match.\n").unwrap();
    fs::write(outside.join("secret.md"), "horizon must never leak.\n").unwrap();

    let state = AppState::new(state_file);
    open_workspace_internal(&dir_a, None, &state).unwrap();
    open_workspace_internal(&dir_b, None, &state).unwrap();

    let seq = state.next_search_seq();
    let all = search_workspace_impl(
        SearchOptions {
            query: "horizon".into(),
            ..Default::default()
        },
        seq,
        &state,
    )
    .unwrap();
    assert_eq!(all.total_hits, 3);
    assert_eq!(all.skipped_pdf_files, 1);
    assert!(all.groups.iter().all(|g| !g.path.contains("outside")));

    let only_a_md = search_workspace_impl(
        SearchOptions {
            query: "horizon".into(),
            format_filter: Some(DocumentFormat::Markdown),
            root_filter: Some(normalize_display_path(&dir_a)),
            ..Default::default()
        },
        seq,
        &state,
    )
    .unwrap();
    assert_eq!(only_a_md.total_hits, 1);
    assert_eq!(only_a_md.groups[0].file_name, "guide.md");
}

#[test]
fn annotation_commands_enforce_scope_crud_export_and_migrate_on_rename() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("state.json");
    let docs = temp.path().join("docs");
    let outside = temp.path().join("outside");
    fs::create_dir_all(&docs).unwrap();
    fs::create_dir_all(&outside).unwrap();

    let note = docs.join("book.md");
    let outside_note = outside.join("secret.md");
    fs::write(&note, "# Book\n\nNotable passage here.\n").unwrap();
    fs::write(&outside_note, "# Secret\nHidden.\n").unwrap();

    let state = AppState::new(state_file);
    open_workspace_internal(&docs, None, &state).unwrap();

    // Out-of-scope and UNC paths rejected.
    assert!(list_annotations_impl(&outside_note.to_string_lossy(), &state).is_err());
    assert!(list_annotations_impl(r"\\server\share\book.md", &state).is_err());

    let anchor = AnnotationAnchor {
        section_id: None,
        exact: "Notable passage".to_string(),
        prefix: String::new(),
        suffix: " here.".to_string(),
        source_line: 3,
        section_index: None,
        heading_id: Some("book".to_string()),
        heading_title: Some("Book".to_string()),
    };
    let created = create_annotation_impl(
        &note.to_string_lossy(),
        anchor,
        HighlightColor::Yellow,
        "My thought".to_string(),
        &state,
    )
    .unwrap();
    assert_eq!(
        list_annotations_impl(&note.to_string_lossy(), &state)
            .unwrap()
            .len(),
        1
    );

    let updated = update_annotation_impl(
        &note.to_string_lossy(),
        &created.id,
        Some(HighlightColor::Blue),
        Some("Updated note".to_string()),
        &state,
    )
    .unwrap();
    assert_eq!(updated.color, HighlightColor::Blue);
    assert_eq!(updated.note, "Updated note");

    let exported =
        export_annotations_markdown_impl(&note.to_string_lossy(), Some("My Book"), &state).unwrap();
    assert!(exported.contains("# 《My Book》批注笔记"));
    assert!(exported.contains("> Notable passage"));
    assert!(exported.contains("靛蓝"));
    assert!(exported.contains("Updated note"));

    // An unreadable sidecar must not strand the file at its new path.
    let sidecar = fs::read_dir(temp.path().join("annotations"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let original = fs::read(&sidecar).unwrap();
    fs::write(&sidecar, "{").unwrap();
    let failed = rename_scoped_file_with_stamp(
        &note.to_string_lossy(),
        "book-renamed.md",
        Some(&note.to_string_lossy()),
        state.register_request(None, None),
        &state,
    );
    assert!(failed.unwrap_err().contains("批注"));
    assert!(note.exists());
    assert!(!docs.join("book-renamed.md").exists());
    assert_eq!(fs::read(&sidecar).unwrap(), b"{");
    fs::write(sidecar, original).unwrap();

    // Renaming document migrates sidecar annotations seamlessly.
    let s = state.register_request(None, None);
    rename_scoped_file_with_stamp(
        &note.to_string_lossy(),
        "book-renamed.md",
        Some(&note.to_string_lossy()),
        s,
        &state,
    )
    .unwrap();
    let renamed = docs.join("book-renamed.md");
    let after_rename = list_annotations_impl(&renamed.to_string_lossy(), &state).unwrap();
    assert_eq!(after_rename.len(), 1);
    assert_eq!(after_rename[0].note, "Updated note");

    assert!(delete_annotation_impl(&renamed.to_string_lossy(), &created.id, &state).unwrap());
    assert!(list_annotations_impl(&renamed.to_string_lossy(), &state)
        .unwrap()
        .is_empty());

    // Empty export rejected consistently.
    assert!(export_annotations_markdown_impl(&renamed.to_string_lossy(), None, &state).is_err());
    // Reserved dotted stem sanitized.
    assert_eq!(sanitize_export_file_stem("CON.notes"), "annotations");

    // PDF annotations are now supported; non-document files are still rejected.
    let pdf = docs.join("paper.pdf");
    fs::write(&pdf, b"%PDF-1.4\n%%EOF\n").unwrap();
    let pdf_ann = create_annotation_impl(
        &pdf.to_string_lossy(),
        AnnotationAnchor {
            section_id: None,
            exact: "第 2 页".to_string(),
            prefix: String::new(),
            suffix: String::new(),
            source_line: 2,
            section_index: Some(1),
            heading_id: Some("pdf-page-2".to_string()),
            heading_title: Some("第 2 页".to_string()),
        },
        HighlightColor::Green,
        "PDF page note".to_string(),
        &state,
    )
    .unwrap();
    assert_eq!(
        list_annotations_impl(&pdf.to_string_lossy(), &state)
            .unwrap()
            .len(),
        1
    );
    assert!(delete_annotation_impl(&pdf.to_string_lossy(), &pdf_ann.id, &state).unwrap());

    let image = docs.join("photo.png");
    fs::write(&image, b"PNG").unwrap();
    assert!(list_annotations_impl(&image.to_string_lossy(), &state).is_err());

    // Trashing a document cleans up its sidecar annotations so recreating the path won't resurrect them.
    let disposable = docs.join("disposable.md");
    fs::write(&disposable, "# Bye\n\nTemporary quote.\n").unwrap();
    create_annotation_impl(
        &disposable.to_string_lossy(),
        AnnotationAnchor {
            section_id: None,
            exact: "Temporary quote.".to_string(),
            prefix: String::new(),
            suffix: String::new(),
            source_line: 3,
            section_index: None,
            heading_id: None,
            heading_title: None,
        },
        HighlightColor::Yellow,
        "should be deleted".to_string(),
        &state,
    )
    .unwrap();
    let ts = state.register_request(None, None);
    trash_scoped_file_with_deleter(&disposable.to_string_lossy(), None, ts, &state, |p| {
        fs::remove_file(p).map_err(|e| e.to_string())
    })
    .unwrap();
    fs::write(&disposable, "# Reborn\n").unwrap();
    assert!(list_annotations_impl(&disposable.to_string_lossy(), &state)
        .unwrap()
        .is_empty());

    // Nested explicitly opened folder inside an ignored dir allows annotations.
    let nested_docs = docs.join(".docs");
    fs::create_dir_all(&nested_docs).unwrap();
    let nested_note = nested_docs.join("hidden-ok.md");
    fs::write(&nested_note, "# Nested\n").unwrap();
    open_workspace_internal(&nested_docs, None, &state).unwrap();
    assert!(list_annotations_impl(&nested_note.to_string_lossy(), &state).is_ok());
}

#[test]
fn reader_preferences_and_pdf_export_authorization_guards() {
    let temp = TempDir::new().unwrap();
    let docs = temp.path().join("docs");
    fs::create_dir_all(&docs).unwrap();
    let note = docs.join("chapter.md");
    let pdf = docs.join("paper.pdf");
    fs::write(&note, "# Hello\n\nBody.\n").unwrap();
    fs::write(&pdf, b"%PDF-1.4\n%%EOF\n").unwrap();

    let state = AppState::new(temp.path().join("state.json"));
    let saved = set_reader_preferences_impl(
        ReaderPreferences {
            font_size: 19,
            line_height: 1.9,
            content_width: 900,
            paragraph_spacing: 3.5,
            font_family: reader_core::FontFamilyPreset::Serif,
            custom_font_family: "  LXGW; \"WenKai\"  ".to_string(),
            reading_layout: reader_core::ReadingLayout::Dual,
            ..ReaderPreferences::default()
        },
        &state,
    )
    .unwrap();
    assert!((saved.paragraph_spacing - 2.0).abs() < f64::EPSILON);
    assert_eq!(saved.font_family, reader_core::FontFamilyPreset::Serif);
    assert_eq!(saved.custom_font_family, "LXGW WenKai");
    assert_eq!(saved.reading_layout, reader_core::ReadingLayout::Dual);

    // No active document rejected.
    assert!(ensure_active_exportable_document(&state).is_err());

    // Markdown active document allowed.
    open_workspace_internal(&note, None, &state).unwrap();
    assert!(ensure_active_exportable_document(&state).is_ok());

    // PDF active document rejected.
    open_workspace_internal(&pdf, None, &state).unwrap();
    assert!(ensure_active_exportable_document(&state).is_err());

    // Authorized PDF export token is single-use and bound to source doc + session epoch.
    let out_pdf = docs.join("out.pdf");
    let epoch = state.current_session_epoch();
    let token = state.authorize_pdf_export(out_pdf.clone(), note.clone(), epoch);
    assert!(state.take_authorized_pdf_export(token + 999).is_none());
    let consumed = state
        .take_authorized_pdf_export(token)
        .expect("valid token");
    assert_eq!(consumed.dest_path, out_pdf);
    assert_eq!(consumed.source_doc_path, note);
    assert_eq!(consumed.session_epoch, epoch);
    assert!(state.take_authorized_pdf_export(token).is_none());

    // Session reload clears any pending PDF export token.
    let stale_token = state.authorize_pdf_export(out_pdf.clone(), note.clone(), epoch);
    let _ = state.begin_new_session();
    assert!(state.take_authorized_pdf_export(stale_token).is_none());

    // Concurrency guard allows only one active export at a time.
    let guard = state.try_begin_pdf_export().expect("first guard");
    assert!(state.is_pdf_export_in_progress());
    assert!(state.try_begin_pdf_export().is_none());
    drop(guard);
    assert!(!state.is_pdf_export_in_progress());
    assert!(state.try_begin_pdf_export().is_some());

    // Filename sanitization handles empty, reserved, double-.pdf, and illegal chars.
    assert_eq!(
        sanitize_pdf_export_file_name(Some("CON.draft"), None),
        "document.pdf"
    );
    assert_eq!(
        sanitize_pdf_export_file_name(Some("a/b:c*"), None),
        "a_b_c_.pdf"
    );
    assert_eq!(
        sanitize_pdf_export_file_name(Some("report.pdf"), None),
        "report.pdf"
    );
    assert_eq!(
        sanitize_pdf_export_file_name(None, Some(Path::new("D:/books/essay.md"))),
        "essay.pdf"
    );
    assert_eq!(
        sanitize_pdf_export_file_name(Some("   "), None),
        "document.pdf"
    );
    assert_eq!(
        sanitize_pdf_export_file_name(Some("欢迎使用"), None),
        "欢迎使用.pdf"
    );
    assert_eq!(
        sanitize_pdf_export_file_name(Some("笔记.PDF"), None),
        "笔记.pdf"
    );
    assert_eq!(
        sanitize_pdf_export_file_name(Some("CONIN$"), None),
        "document.pdf"
    );
}

#[test]
fn v0101_security_and_state_consistency_regressions() {
    // Trailing-dot internal hosts rejected by external URL validator.
    assert!(validate_external_url("http://mdasset.localhost./pic.png").is_err());
    assert!(validate_external_url("https://bookasset.localhost./a/b.png").is_err());
}

#[test]
fn validate_external_url_blocks_loopback_private_and_link_local_hosts() {
    let blocked = [
        "http://localhost/",
        "https://sub.localhost/a",
        "http://localhost.localdomain/",
        "http://printer.local/",
        "http://127.0.0.1:8080/",
        "http://0.0.0.0/",
        "http://10.0.0.1/",
        "http://172.16.0.1/",
        "http://192.168.1.1/",
        "http://169.254.169.254/latest/meta-data/",
        "http://100.64.0.1/",
        "http://2130706433/",
        "http://0x7f000001/",
        "http://[::1]/",
        "http://[::]/",
        "http://[::ffff:127.0.0.1]/",
        "http://[::ffff:169.254.169.254]/",
        "http://[fe80::1]/",
        "http://[fc00::1]/",
        "http://[ff02::1]/",
    ];
    for url in blocked {
        assert!(
            validate_external_url(url).is_err(),
            "expected URL to be blocked: {url}"
        );
    }

    assert!(validate_external_url("https://1.1.1.1/").is_ok());
    assert!(validate_external_url("https://[2606:4700:4700::1111]/").is_ok());
    assert!(validate_external_url("https://github.com/LORdDuk/reed").is_ok());
}

#[test]
fn rename_no_replace_refuses_to_overwrite_existing_file() {
    let temp = TempDir::new().unwrap();
    let src = temp.path().join("src.md");
    let dst = temp.path().join("dst.md");
    let fresh = temp.path().join("fresh.md");

    fs::write(&src, "source content").unwrap();
    fs::write(&dst, "existing content").unwrap();

    let err = rename_no_replace(&src, &dst).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read_to_string(&src).unwrap(), "source content");
    assert_eq!(fs::read_to_string(&dst).unwrap(), "existing content");

    rename_no_replace(&src, &fresh).unwrap();
    assert!(!src.exists());
    assert_eq!(fs::read_to_string(&fresh).unwrap(), "source content");
}

#[test]
fn v0101_rename_active_single_file_checks_backend_active_path() {
    let temp = TempDir::new().unwrap();
    let state = AppState::new(temp.path().join("state.json"));
    let dir = temp.path().join("single");
    fs::create_dir_all(&dir).unwrap();
    let md_file = dir.join("note.md");
    fs::write(&md_file, "# Hello").unwrap();
    open_workspace_internal(&md_file, None, &state).unwrap();
    assert!(state.get_active_mdasset_scope().is_some());

    let s_bad_pdf = state.register_request(None, None);
    assert!(rename_scoped_file_with_stamp(
        &md_file.to_string_lossy(),
        "note.pdf",
        None,
        s_bad_pdf,
        &state
    )
    .is_err());
    assert!(md_file.exists());
    assert!(state.get_active_mdasset_scope().is_some());

    let s_ren = state.register_request(None, None);
    let ren_res =
        rename_scoped_file_with_stamp(&md_file.to_string_lossy(), "note.txt", None, s_ren, &state)
            .unwrap();
    assert!(ren_res.renamed_path.is_some());
    assert!(state.get_active_mdasset_scope().is_none());

    // Outer folder does NOT hijack explicitly opened file inside an ignored dir.
    let repo = temp.path().join("repo");
    let hidden = repo.join(".docs");
    fs::create_dir_all(&hidden).unwrap();
    let root_md = repo.join("README.md");
    let hidden_md = hidden.join("guide.md");
    fs::write(&root_md, "# Root").unwrap();
    fs::write(&hidden_md, "# Hidden").unwrap();
    open_workspace_internal(&repo, None, &state).unwrap();
    let opened_hidden = open_workspace_internal(&hidden_md, None, &state).unwrap();
    assert_eq!(opened_hidden.workspace.kind, WorkspaceKind::SingleFile);

    // Explicitly opened nested hidden folder allows file mutation despite outer repo being present.
    open_workspace_internal(&hidden, None, &state).unwrap();
    assert!(validate_mutable_document_target(&hidden_md, &state, false).is_ok());

    // refresh_active_workspace rejects stale stamp after scan.
    let stale_stamp = RequestStamp {
        session_epoch: state.current_session_epoch(),
        seq: 0,
    };
    assert!(refresh_active_workspace_with_stamp(stale_stamp, &state).is_err());

    // read_document_section advances last_position_save_seq so older queued saves cannot revert section.
    let txt_file = repo.join("novel.txt");
    let filler = "这是用于填充分节阈值的正文段落文字。\n".repeat(4500);
    let content =
        format!("第一章 开始\n{filler}\n第二章 转折\n{filler}\n第三章 尾声\n最终结局段落。\n");
    fs::write(&txt_file, content).unwrap();
    open_workspace_internal(&txt_file, None, &state).unwrap();
    let old_seq = state.next_position_save_seq();
    let sec_stamp = state.register_request(None, None);
    let _ = read_document_section_with_stamp(&txt_file.to_string_lossy(), 1, sec_stamp, &state)
        .unwrap();
    save_reading_position_with_seq(
        &txt_file.to_string_lossy(),
        ReadingPosition {
            locator: None,
            section_total: None,
            scroll_top: 10.0,
            scroll_ratio: 0.1,
            active_heading_id: None,
            section_index: Some(0),
            page_offset_ratio: None,
            updated_at: 1,
        },
        true,
        old_seq,
        &state,
    )
    .unwrap();
    let saved_sec = saved_position_for_path(&state, &txt_file).and_then(|p| p.section_index);
    assert_eq!(saved_sec, Some(1));

    // Stale-stamp trash on active SingleFile clears session.active and active_scope (no dangling scope).
    let del_file = temp.path().join("ephemeral.md");
    fs::write(&del_file, "# Temp").unwrap();
    open_workspace_internal(&del_file, None, &state).unwrap();
    assert!(state.get_active_scope().is_some());
    let stale_trash_stamp = state.register_request(None, None);
    // Simulate concurrent newer request advancing latest_request_seq before trash acquires session lock.
    let _newer_stamp = state.register_request(None, None);
    // Remove manually via deleter inside stale-stamp trash call.
    let res = trash_scoped_file_with_deleter_confirmed(
        &del_file.to_string_lossy(),
        None,
        None,
        stale_trash_stamp,
        &state,
        |_| Ok(()),
    );
    // Rejected cleanly at entry while stale.
    assert!(res.is_err());

    // Now verify mid-flight staleness: advance latest_request_seq INSIDE the deleter (after entry check, before lock).
    let fresh_trash_stamp = state.register_request(None, None);
    let _ = trash_scoped_file_with_deleter_confirmed(
        &del_file.to_string_lossy(),
        None,
        None,
        fresh_trash_stamp,
        &state,
        |p| {
            let _ = state.register_request(None, None);
            fs::remove_file(p).map_err(|e| e.to_string())
        },
    )
    .unwrap();
    assert!(state.get_active_workspace().is_none());
    assert!(state.get_active_scope().is_none());
}

#[test]
fn v0110_favorites_external_editor_and_media_export_guards() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("state.json");
    let folder = temp.path().join("vault");
    let outside = temp.path().join("outside.md");
    let non_doc = folder.join("run.exe");
    fs::create_dir_all(&folder).unwrap();
    let doc = folder.join("note.md");
    fs::write(&doc, "---\ntitle: Note Title\n---\n\nBody").unwrap();
    fs::write(&outside, "# Outside").unwrap();
    fs::write(&non_doc, "MZ").unwrap();

    let state = AppState::new(state_file);
    open_workspace_internal(&folder, None, &state).expect("open vault");

    let added = toggle_favorite_file_impl(&doc.to_string_lossy(), Some("Note Title"), &state)
        .expect("add fav");
    assert!(added.is_favorite);
    assert_eq!(added.favorite_files.len(), 1);

    let opened = open_favorite_file_with_stamp(
        &doc.to_string_lossy(),
        state.register_request(None, None),
        &state,
    )
    .expect("open fav");
    assert_eq!(
        opened.document.as_ref().map(|d| d.title.as_str()),
        Some("Note Title")
    );

    assert!(toggle_favorite_file_impl(&outside.to_string_lossy(), None, &state).is_err());
    assert!(toggle_favorite_file_impl(&non_doc.to_string_lossy(), None, &state).is_err());

    let (validated_path, fmt) =
        validate_external_editor_target(&doc.to_string_lossy(), &state).expect("valid doc");
    assert_eq!(fmt, DocumentFormat::Markdown);
    assert!(paths_equal(&validated_path, &canonical_display_path(&doc)));
    assert!(validate_external_editor_target(&outside.to_string_lossy(), &state).is_err());
    assert!(validate_external_editor_target(&non_doc.to_string_lossy(), &state).is_err());
    assert!(validate_external_editor_target(r"\\server\share\a.md", &state).is_err());

    let (svg_bytes, svg_ext, _) =
        prepare_exported_media_bytes("svg", "<svg xmlns='http://www.w3.org/2000/svg'></svg>")
            .expect("valid svg");
    assert_eq!(svg_ext, "svg");
    assert!(!svg_bytes.is_empty());
    assert!(prepare_exported_media_bytes("svg", "not an image").is_err());

    let (png_bytes, png_ext, _) =
        prepare_exported_media_bytes("png", "iVBORw0KGgo=").expect("valid png sig");
    assert_eq!(png_ext, "png");
    assert_eq!(png_bytes.len(), 8);
    assert!(prepare_exported_media_bytes("png", "AAAA").is_err());
    assert!(prepare_exported_media_bytes("pdf", "hello").is_err());

    assert_eq!(
        sanitize_media_export_file_name(Some("my/bad:chart.svg"), "svg"),
        "my_bad_chart.svg"
    );

    // Unfavorite still succeeds even after the underlying file is deleted.
    fs::remove_file(&doc).unwrap();
    let removed =
        toggle_favorite_file_impl(&doc.to_string_lossy(), None, &state).expect("unpin deleted");
    assert!(!removed.is_favorite);
    assert!(removed.favorite_files.is_empty());
}

#[test]
fn v0120_split_view_portable_annotations_and_sync_backup() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("state.json");
    let vault = temp.path().join("vault");
    let outside = temp.path().join("outside");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&outside).unwrap();

    let doc_a = vault.join("a.md");
    let doc_b = vault.join("b.md");
    let doc_out = outside.join("out.md");
    fs::write(&doc_a, "# Doc A\n\n![img](./a.png)\n").unwrap();
    fs::write(&doc_b, "# Doc B\n\n![img](./b.png)\n").unwrap();
    fs::write(vault.join("b.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    fs::write(&doc_out, "# Outside\n").unwrap();

    let state = AppState::new(state_file);
    open_workspace_internal(&vault, None, &state).expect("open vault");

    // Secondary URL tagging isolates custom protocol hosts.
    let tagged = append_secondary_query_to_internal_src(
        r#"<img src="http://mdasset.localhost/a.png"><img src="https://bookasset.localhost/c.jpg"><img src="https://example.com/x.png">"#,
        None,
    );
    assert!(tagged.contains("http://mdasset.localhost/a.png?pane=secondary"));
    assert!(tagged.contains("https://bookasset.localhost/c.jpg?pane=secondary"));
    assert!(tagged.contains("https://example.com/x.png\""));

    // Secondary split doc enforces scope and updates isolated secondary_scope.
    assert!(read_secondary_document_impl(&doc_out.to_string_lossy(), None, &state).is_err());
    assert!(read_secondary_document_impl(r"\\server\share\a.md", None, &state).is_err());
    let mut sec = read_secondary_document_impl(&doc_b.to_string_lossy(), None, &state)
        .expect("open secondary doc b");
    assert!(sec.html.contains("?pane=secondary"));
    sec.resource_url = Some("http://pdfdoc.localhost/abc".to_string());
    tag_secondary_document_urls(&mut sec);
    assert_eq!(
        sec.resource_url.as_deref(),
        Some("http://pdfdoc.localhost/abc?pane=secondary")
    );
    assert!(state.get_secondary_scope().is_some());
    state.sync_secondary_scope(None);
    assert!(state.get_secondary_scope().is_none());

    // Switching annotation storage mode persists and writes into `.reed/annotations/`.
    assert_eq!(
        set_annotation_storage_impl(AnnotationStorageMode::WorkspacePortable, &state).unwrap(),
        AnnotationStorageMode::WorkspacePortable
    );
    let ann = create_annotation_impl(
        &doc_a.to_string_lossy(),
        AnnotationAnchor {
            section_id: None,
            exact: "Doc A quote".to_string(),
            prefix: String::new(),
            suffix: String::new(),
            source_line: 3,
            section_index: None,
            heading_id: None,
            heading_title: None,
        },
        HighlightColor::Yellow,
        "portable".to_string(),
        &state,
    )
    .unwrap();
    assert!(vault
        .join(PORTABLE_REED_DIR)
        .join(PORTABLE_ANNOTATIONS_SUBDIR)
        .is_dir());

    // Backup bundle intentionally excludes raw_html_policy and preserves local policy on import.
    let _ = set_raw_html_policy_impl(RawHtmlPolicy::Omit, &state).unwrap();
    let mut bundle = build_sync_backup_bundle(&state).expect("build backup");
    assert_eq!(bundle.version, BACKUP_SCHEMA_VERSION);
    assert_eq!(bundle.documents.len(), 1);
    let json = serde_json::to_string(&bundle).unwrap();
    assert!(!json.contains("rawHtmlPolicy"));
    assert!(!json.contains("raw_html_policy"));

    // Import into a fresh state targeting the same vault with relative hint matching.
    let state2 = AppState::new(temp.path().join("state2.json"));
    open_workspace_internal(&vault, None, &state2).expect("open vault 2");
    let _ = set_raw_html_policy_impl(RawHtmlPolicy::Omit, &state2).unwrap();
    bundle.theme = ThemeMode::Sepia;
    bundle.documents[0].doc_path = "C:\\other-pc\\vault\\a.md".to_string();
    bundle.documents[0].relative_hint = "a.md".to_string();
    bundle.documents.push(PortableDocumentBackup {
        doc_path: "C:\\other-pc\\missing.md".to_string(),
        relative_hint: "missing.md".to_string(),
        file_name: "missing.md".to_string(),
        content_sha256: None,
        annotations: vec![ann.clone()],
    });

    let summary = apply_sync_backup_bundle(bundle, &state2).expect("apply backup");
    assert_eq!(summary.theme, ThemeMode::Sepia);
    assert_eq!(summary.restored_documents, 1);
    assert_eq!(summary.unmatched_documents, 1);
    assert_eq!(
        list_annotations_impl(&doc_a.to_string_lossy(), &state2).unwrap(),
        vec![ann]
    );
    let session2 = state2.session.lock().unwrap();
    assert_eq!(session2.store.state().raw_html_policy, RawHtmlPolicy::Omit);
}

#[test]
fn v100_audit_regressions_secondary_scope_backup_and_media_name() {
    // Reserved Windows names and leading dots in media exports must sanitize cleanly.
    assert_eq!(
        sanitize_media_export_file_name(Some("CON.notes"), "svg"),
        "mermaid-diagram.svg"
    );
    assert_eq!(
        sanitize_media_export_file_name(Some(".env"), "png"),
        "env.png"
    );
    assert_eq!(
        sanitize_media_export_file_name(Some("..."), "svg"),
        "mermaid-diagram.svg"
    );

    // Secondary URL tagger must strip pre-existing query strings before appending ?pane=secondary.
    let mut fake_doc = RenderedDocument {
        path: None,
        file_name: None,
        title: "sec".to_string(),
        format: DocumentFormat::Markdown,
        encoding: None,
        dialect: reader_core::MarkdownDialect::default().info(),
        html: r#"<img src="http://mdasset.localhost/a.png?evil=1#frag">"#.to_string(),
        toc: Vec::new(),
        stats: reader_core::DocumentStats {
            lines: 0,
            words: 0,
            chars: 0,
            cjk_chars: 0,
            latin_words: 0,
            reading_minutes: 0,
        },
        section: None,
        resource_url: Some("http://pdfdoc.localhost/x.pdf?evil=1".to_string()),
        file_size_bytes: None,
        front_matter: None,
    };
    tag_secondary_document_urls(&mut fake_doc);
    assert!(fake_doc
        .html
        .contains("http://mdasset.localhost/a.png?pane=secondary#frag"));
    assert!(!fake_doc.html.contains("evil=1"));
    assert_eq!(
        fake_doc.resource_url.as_deref(),
        Some("http://pdfdoc.localhost/x.pdf?pane=secondary")
    );

    // Nested open folders deduplicate in file index so backup restore does not drop matching doc.
    let temp = TempDir::new().unwrap();
    let outer = temp.path().join("outer");
    let sub = outer.join("sub");
    fs::create_dir_all(&sub).unwrap();
    let doc = sub.join("doc.md");
    fs::write(&doc, "# Doc").unwrap();
    let state = AppState::new(temp.path().join("state.json"));
    open_workspace_internal(&outer, None, &state).unwrap();
    open_workspace_internal(&sub, None, &state).unwrap();
    let index = collect_workspace_file_index(&state);
    assert_eq!(index.len(), 1);
}

#[test]
fn bootstrap_includes_reading_progress_map() {
    let temp = TempDir::new().unwrap();
    let doc = temp.path().join("note.md");
    fs::write(&doc, "# Hello\n\nBody").unwrap();
    let state = AppState::new(temp.path().join("state.json"));
    let opened = open_workspace_internal(&doc, None, &state).unwrap();
    let doc_path = opened.document.unwrap().path.unwrap();
    {
        let mut session = state.session.lock().unwrap();
        session
            .store
            .update_and_save(|s| {
                s.save_position(
                    &doc_path,
                    ReadingPosition {
                        locator: None,
                        section_total: None,
                        scroll_top: 120.0,
                        scroll_ratio: 0.42,
                        active_heading_id: None,
                        section_index: None,
                        page_offset_ratio: None,
                        updated_at: 100,
                    },
                );
            })
            .unwrap();
    }
    let payload = bootstrap_session_with_samples(None, &state).unwrap();
    let ratio = payload
        .reading_progress
        .get(&path_compare_key_local(&doc_path))
        .copied()
        .expect("reading_progress should include doc");
    assert!((ratio - 0.42).abs() < 1e-6);
}

#[test]
fn cancelled_cover_waiter_keeps_its_slot_until_the_decoder_exits() {
    use std::time::Duration;
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    tauri::async_runtime::block_on(async {
        let (started, running) = tokio::sync::oneshot::channel();
        let (finish, release) = std::sync::mpsc::channel();
        let waiter = tokio::spawn(run_cover_job(&SLOTS, move || {
            started.send(()).unwrap();
            release.recv_timeout(Duration::from_secs(10)).unwrap();
            Ok(())
        }));
        running.await.unwrap();
        waiter.abort();
        assert!(waiter.await.unwrap_err().is_cancelled());
        assert_eq!(SLOTS.available_permits(), 0);
        finish.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(10), run_cover_job(&SLOTS, || Ok(())))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(SLOTS.available_permits(), 1);
    });
}

#[test]
fn get_book_cover_enforces_scope_and_returns_data_url_for_epub_and_mobi() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    let png_bytes: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R',
    ];
    let temp = TempDir::new().unwrap();
    let vault = temp.path().join("vault");
    let outside = temp.path().join("outside");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&outside).unwrap();

    let make_epub = |dest: &Path| {
        let file = fs::File::create(dest).unwrap();
        let mut zip = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        zip.start_file("META-INF/container.xml", opts).unwrap();
        zip.write_all(br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#).unwrap();
        zip.start_file("content.opf", opts).unwrap();
        zip.write_all(br#"<?xml version="1.0"?><package version="3.0"><metadata/><manifest><item id="c" href="cover.png" media-type="image/png" properties="cover-image"/><item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="ch1"/></spine></package>"#).unwrap();
        zip.start_file("cover.png", opts).unwrap();
        zip.write_all(png_bytes).unwrap();
        zip.start_file("ch1.xhtml", opts).unwrap();
        zip.write_all(b"<html><body><p>Chapter 1</p></body></html>")
            .unwrap();
        zip.finish().unwrap();
    };

    let make_mobi = |dest: &Path| {
        let html = b"<html><body><p>Hello</p></body></html>";
        let mut exth = Vec::new();
        let mut body = Vec::new();
        // EXTH 201 cover_offset = 0
        body.extend_from_slice(&201u32.to_be_bytes());
        body.extend_from_slice(&12u32.to_be_bytes());
        body.extend_from_slice(&0u32.to_be_bytes());
        exth.extend_from_slice(b"EXTH");
        exth.extend_from_slice(&((12 + body.len()) as u32).to_be_bytes());
        exth.extend_from_slice(&1u32.to_be_bytes());
        exth.extend_from_slice(&body);

        let mut rec0 = vec![0u8; 248];
        rec0[0..2].copy_from_slice(&1u16.to_be_bytes()); // uncompressed
        rec0[4..8].copy_from_slice(&(html.len() as u32).to_be_bytes());
        rec0[8..10].copy_from_slice(&1u16.to_be_bytes()); // 1 text record
        rec0[16..20].copy_from_slice(b"MOBI");
        rec0[20..24].copy_from_slice(&232u32.to_be_bytes());
        rec0[24..28].copy_from_slice(&2u32.to_be_bytes());
        rec0[28..32].copy_from_slice(&65001u32.to_be_bytes());
        rec0[36..40].copy_from_slice(&6u32.to_be_bytes());
        rec0[108..112].copy_from_slice(&2u32.to_be_bytes()); // first image record index = 2
        rec0[128..132].copy_from_slice(&0x40u32.to_be_bytes()); // exth flag
        rec0.extend_from_slice(&exth);

        let recs: Vec<&[u8]> = vec![&rec0, html, png_bytes];
        let mut pdb = vec![0u8; 78 + recs.len() * 8];
        pdb[0..4].copy_from_slice(b"Book");
        pdb[60..68].copy_from_slice(b"BOOKMOBI");
        pdb[76..78].copy_from_slice(&(recs.len() as u16).to_be_bytes());
        let mut offset = pdb.len() as u32;
        for (i, r) in recs.iter().enumerate() {
            let p = 78 + i * 8;
            pdb[p..p + 4].copy_from_slice(&offset.to_be_bytes());
            offset += r.len() as u32;
        }
        for r in recs {
            pdb.extend_from_slice(r);
        }
        fs::write(dest, pdb).unwrap();
    };

    let in_epub = vault.join("book.epub");
    let in_mobi = vault.join("book.mobi");
    let out_epub = outside.join("secret.epub");
    make_epub(&in_epub);
    make_mobi(&in_mobi);
    make_epub(&out_epub);

    let state = AppState::new(temp.path().join("state.json"));
    open_workspace_internal(&vault, None, &state).unwrap();

    let epub_resp = get_book_cover_impl(&normalize_display_path(&in_epub), &state).unwrap();
    assert!(epub_resp
        .data_url
        .as_deref()
        .unwrap()
        .starts_with("data:image/png;base64,"));

    let mobi_resp = get_book_cover_impl(&normalize_display_path(&in_mobi), &state).unwrap();
    assert!(mobi_resp
        .data_url
        .as_deref()
        .unwrap()
        .starts_with("data:image/png;base64,"));

    let err_out = get_book_cover_impl(&normalize_display_path(&out_epub), &state).unwrap_err();
    let err_missing =
        get_book_cover_impl(&normalize_display_path(&vault.join("missing.epub")), &state)
            .unwrap_err();
    let err_dir = get_book_cover_impl(&normalize_display_path(&vault), &state).unwrap_err();
    assert_eq!(err_out, OPAQUE_COVER_ERR);
    assert_eq!(err_missing, OPAQUE_COVER_ERR);
    assert_eq!(err_dir, OPAQUE_COVER_ERR);

    // Hidden/ignored directory inside open folder workspace must also be rejected.
    let git_dir = vault.join(".git");
    fs::create_dir_all(&git_dir).unwrap();
    let hidden_epub = git_dir.join("hidden.epub");
    make_epub(&hidden_epub);
    assert_eq!(
        get_book_cover_impl(&normalize_display_path(&hidden_epub), &state).unwrap_err(),
        OPAQUE_COVER_ERR
    );

    // Explicit file inside an already-opened folder must set opened_file_explicitly = true.
    let tok = state.authorize_targets(vec![in_epub.clone()]);
    let stamp = state.register_request(None, None);
    let opened = open_authorized_target_with_stamp(tok, stamp, None, &state).unwrap();
    assert_eq!(opened.workspace.kind, WorkspaceKind::Folder);
    assert!(opened.opened_file_explicitly);
}

#[test]
fn bootstrap_retains_offline_shelf_items_but_prunes_invalid_targets_and_missing_recents() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let existing_dir = root.join("alive");
    let missing_dir = root.join("gone");
    let replaced_with_dir = root.join("was_file.md");
    fs::create_dir_all(&existing_dir).unwrap();
    fs::create_dir_all(&replaced_with_dir).unwrap();
    let alive_doc = existing_dir.join("keep.md");
    fs::write(&alive_doc, "# Keep").unwrap();
    let gone_doc = missing_dir.join("deleted.md");
    let state_file = root.join("state.json");

    {
        let state = AppState::new(state_file.clone());
        let mut session = state.session.lock().unwrap();
        let alive_str = normalize_display_path(&alive_doc);
        let alive_dir_str = normalize_display_path(&existing_dir);
        let gone_str = normalize_display_path(&gone_doc);
        let gone_dir_str = normalize_display_path(&missing_dir);
        let replaced_str = normalize_display_path(&replaced_with_dir);
        session
            .store
            .update_and_save(|s| {
                s.opened_targets = vec![
                    WorkspaceTarget {
                        kind: WorkspaceKind::Folder,
                        path: gone_dir_str.clone(),
                    },
                    WorkspaceTarget {
                        kind: WorkspaceKind::SingleFile,
                        path: replaced_str,
                    },
                    WorkspaceTarget {
                        kind: WorkspaceKind::Folder,
                        path: alive_dir_str.clone(),
                    },
                ];
                s.last_target = Some(WorkspaceTarget {
                    kind: WorkspaceKind::Folder,
                    path: gone_dir_str.clone(),
                });
                s.last_active_file = Some(gone_str.clone());
                s.recent_files = vec![
                    RecentEntry {
                        path: gone_str,
                        title: "Deleted".to_string(),
                        file_name: "deleted.md".to_string(),
                        last_opened_at: 200,
                        workspace_kind: Some(WorkspaceKind::Folder),
                        workspace_root: Some(gone_dir_str),
                    },
                    RecentEntry {
                        path: alive_str,
                        title: "Keep".to_string(),
                        file_name: "keep.md".to_string(),
                        last_opened_at: 100,
                        workspace_kind: Some(WorkspaceKind::Folder),
                        workspace_root: Some(alive_dir_str),
                    },
                ];
            })
            .unwrap();
    }

    let reloaded = AppState::new(state_file.clone());
    let boot = bootstrap_session_with_samples(None, &reloaded).unwrap();
    assert_eq!(boot.workspaces.len(), 1);
    assert_eq!(boot.workspaces[0].display_name, "alive");
    assert_eq!(boot.unavailable_targets.len(), 1);
    assert_eq!(boot.unavailable_targets[0].kind, WorkspaceKind::Folder);
    assert_eq!(boot.recent_files.len(), 1);
    assert_eq!(boot.recent_files[0].file_name, "keep.md");

    let persisted = AppState::new(state_file);
    let session = persisted.session.lock().unwrap();
    assert_eq!(session.store.state().opened_targets.len(), 2);
    assert_eq!(session.store.state().recent_files.len(), 1);
    assert_eq!(
        session
            .store
            .state()
            .last_target
            .as_ref()
            .map(|t| t.path.as_str()),
        session
            .store
            .state()
            .opened_targets
            .iter()
            .find(|t| t.path == boot.workspaces[0].root_path)
            .map(|t| t.path.as_str())
    );
    assert!(session.store.state().last_active_file.is_none());
}

#[test]
fn prune_missing_recent_files_removes_deleted_entries_and_preserves_valid_ones() {
    let temp = TempDir::new().unwrap();
    let alive_doc = temp.path().join("alive.md");
    let gone_doc = temp.path().join("gone.md");
    fs::write(&alive_doc, "# Alive").unwrap();
    // Persisted recent paths are canonical (see `normalize_persisted_path`); on CI runners
    // TEMP may itself contain a junction/8.3 alias, so keep the realistic canonical form.
    let alive_str = normalize_display_path(&canonical_display_path(&alive_doc));
    let gone_str = normalize_display_path(&gone_doc);

    let state_file = temp.path().join("prune-state.json");
    let state = AppState::new(state_file.clone());
    {
        let mut session = state.session.lock().unwrap();
        session
            .store
            .update_and_save(|s| {
                s.recent_files = vec![
                    RecentEntry {
                        path: alive_str.clone(),
                        title: "Alive".to_string(),
                        file_name: "alive.md".to_string(),
                        last_opened_at: 200,
                        workspace_kind: Some(WorkspaceKind::SingleFile),
                        workspace_root: Some(alive_str.clone()),
                    },
                    RecentEntry {
                        path: gone_str,
                        title: "Gone".to_string(),
                        file_name: "gone.md".to_string(),
                        last_opened_at: 100,
                        workspace_kind: Some(WorkspaceKind::SingleFile),
                        workspace_root: None,
                    },
                ];
            })
            .unwrap();
    }

    let res = prune_missing_recent_files_impl(&state).unwrap();
    assert_eq!(res.removed_count, 1);
    assert_eq!(res.recent_files.len(), 1);
    assert_eq!(res.recent_files[0].file_name, "alive.md");

    let res_again = prune_missing_recent_files_impl(&state).unwrap();
    assert_eq!(res_again.removed_count, 0);
    assert_eq!(res_again.recent_files.len(), 1);
}

#[test]
fn ignored_hidden_dir_is_blocked_for_folder_workspace_but_allowed_when_opened_explicitly() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("state.json");
    let repo = temp.path().join("repo");
    let hidden = repo.join(".hidden");
    fs::create_dir_all(&hidden).unwrap();
    let pub_doc = repo.join("index.md");
    let secret_doc = hidden.join("secret.txt");
    fs::write(&pub_doc, "# Index\n\n[secret](./.hidden/secret.txt)\n").unwrap();
    fs::write(&secret_doc, "TOP_SECRET_VALUE").unwrap();

    let state = AppState::new(state_file);
    open_workspace_internal(&repo, None, &state).expect("open folder");

    let canon_secret = canonical_display_path(&secret_doc);
    assert!(state.find_workspace_for_document(&canon_secret).is_none());

    let stamp = state.session.lock().unwrap().last_committed;
    assert!(read_markdown_file_with_stamp(&secret_doc.to_string_lossy(), stamp, &state).is_err());
    assert!(read_secondary_document_impl(&secret_doc.to_string_lossy(), None, &state).is_err());
    assert!(toggle_favorite_file_impl(&secret_doc.to_string_lossy(), None, &state).is_err());

    let rel = open_relative_markdown_with_stamp(
        &pub_doc.to_string_lossy(),
        "./.hidden/secret.txt",
        stamp,
        &state,
    )
    .expect("relative link requires confirmation");
    assert!(matches!(
        rel,
        RelativeOpenResponse::RequiresConfirmation { .. }
    ));

    // Explicitly opening the hidden file as SingleFile binds to SingleFile, not parent Folder.
    open_workspace_internal(&secret_doc, None, &state).expect("open hidden single file");
    let bound = state
        .find_workspace_for_document(&canon_secret)
        .expect("explicit single file should bind");
    assert_eq!(bound.snapshot.kind, WorkspaceKind::SingleFile);
    let stamp2 = state.session.lock().unwrap().last_committed;
    let ok = read_markdown_file_with_stamp(&secret_doc.to_string_lossy(), stamp2, &state)
        .expect("explicit hidden single file readable");
    assert!(ok.document.html.contains("TOP_SECRET_VALUE"));
}

#[test]
fn batch2_single_file_escalation_secondary_gen_and_opaque_scope_errors() {
    let temp = TempDir::new().unwrap();
    let state_file = temp.path().join("batch2.json");
    let single_dir = temp.path().join("single");
    let outside = temp.path().join("outside");
    fs::create_dir_all(&single_dir).unwrap();
    fs::create_dir_all(&outside).unwrap();

    let txt = single_dir.join("note.txt");
    fs::write(&txt, "<p>plain</p>").unwrap();
    let out_existing = outside.join("exists.md");
    let out_missing = outside.join("missing.md");
    fs::write(&out_existing, "# secret").unwrap();

    let state = AppState::new(state_file);
    open_workspace_internal(&txt, None, &state).unwrap();

    // Single-file .txt -> .html / .md must be rejected so mdasset:// cannot escalate.
    let s1 = state.register_request(None, None);
    assert!(
        rename_scoped_file_with_stamp(&txt.to_string_lossy(), "note.html", None, s1, &state)
            .is_err()
    );
    let s2 = state.register_request(None, None);
    assert!(
        rename_scoped_file_with_stamp(&txt.to_string_lossy(), "note.md", None, s2, &state).is_err()
    );
    assert!(txt.exists());

    // Atomic secondary scope generation check prevents resurrection after clear.
    let gen = state.next_secondary_generation();
    state.clear_secondary_scope();
    let committed = state.commit_secondary_scope_if_gen(
        gen,
        ActiveScopeSnapshot {
            scope: WorkspaceScope::from_single_file(&txt).unwrap(),
            active_format: Some(DocumentFormat::PlainText),
        },
    );
    assert!(committed.is_none());
    assert!(state.get_secondary_scope().is_none());

    // Out-of-scope errors are identical for existing vs nonexistent files (no existence oracle).
    let err_existing =
        validate_scoped_annotation_doc(&out_existing.to_string_lossy(), &state).unwrap_err();
    let err_missing =
        validate_scoped_annotation_doc(&out_missing.to_string_lossy(), &state).unwrap_err();
    assert_eq!(err_existing, err_missing);
}

#[test]
fn v140_bookmarks_tags_reading_time_and_docx_cover_enforce_scope() {
    let temp = TempDir::new().unwrap();
    let vault = temp.path().join("vault");
    let outside = temp.path().join("outside");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&outside).unwrap();

    let doc = vault.join("note.md");
    fs::write(&doc, "# Note\n\nBody.").unwrap();
    let out_doc = outside.join("secret.md");
    fs::write(&out_doc, "# Secret").unwrap();

    let docx_path = vault.join("illustrated.docx");
    {
        use std::io::Write as _;
        let file = fs::File::create(&docx_path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("word/document.xml", opts).unwrap();
        zip.write_all(
                br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body/></w:document>"#,
            )
            .unwrap();
        zip.start_file("word/media/cover.png", opts).unwrap();
        zip.write_all(b"\x89PNG\r\n\x1a\nDOCXCOVER").unwrap();
        zip.finish().unwrap();
    }

    let state = AppState::new(temp.path().join("v140-state.json"));
    open_workspace_internal(&vault, None, &state).unwrap();
    let doc_str = normalize_display_path(&doc);
    let out_str = normalize_display_path(&out_doc);

    // Bookmarks CRUD & scope enforcement
    let added = add_bookmark_impl(
        &doc_str,
        NewBookmarkInput {
            label: "第一章要点".to_string(),
            scroll_top: 240.0,
            scroll_ratio: 0.45,
            section_index: Some(0),
            heading_id: Some("sec-1".to_string()),
            page_number: None,
            page_offset_ratio: None,
        },
        &state,
    )
    .unwrap();
    assert_eq!(added.len(), 1);
    assert_eq!(list_bookmarks_impl(&doc_str, &state).unwrap().len(), 1);
    assert_eq!(
        list_bookmarks_impl(&out_str, &state).unwrap_err(),
        OPAQUE_SCOPE_ERR
    );
    let after_del = delete_bookmark_impl(&doc_str, &added[0].id, &state).unwrap();
    assert!(after_del.is_empty());

    // Tags CRUD & scope enforcement
    let tags_map = set_book_tags_impl(
        &doc_str,
        vec!["技术".to_string(), " Rust ".to_string()],
        &state,
    )
    .unwrap();
    assert_eq!(tags_map.len(), 1);
    assert_eq!(
        set_book_tags_impl(&out_str, vec!["x".to_string()], &state).unwrap_err(),
        OPAQUE_SCOPE_ERR
    );

    // Reading stats clamping + deleted in-scope tolerance + out-of-scope rejection
    let stats = record_reading_time_impl(&doc_str, "2026-12-22", 600, &state).unwrap();
    assert_eq!(stats.total_seconds, reader_core::MAX_READING_DELTA_SECONDS);
    assert_eq!(
        record_reading_time_impl(&out_str, "2026-12-22", 15, &state).unwrap_err(),
        OPAQUE_SCOPE_ERR
    );
    fs::remove_file(&doc).unwrap();
    let stats_after_del = record_reading_time_impl(&doc_str, "2026-12-22", 20, &state).unwrap();
    assert_eq!(
        stats_after_del.total_seconds,
        reader_core::MAX_READING_DELTA_SECONDS
    );

    // DOCX cover extraction via get_book_cover_impl
    let cover_resp = get_book_cover_impl(&normalize_display_path(&docx_path), &state).unwrap();
    assert!(cover_resp
        .data_url
        .as_deref()
        .is_some_and(|u| u.starts_with("data:image/png;base64,")));

    // Font registry name parsing
    assert_eq!(
        parse_windows_font_registry_name("Microsoft YaHei & Microsoft YaHei UI (TrueType)"),
        vec!["Microsoft YaHei", "Microsoft YaHei UI"]
    );
    assert_eq!(
        parse_windows_font_registry_name("Noto Serif SC SemiBold Italic (OpenType)"),
        vec!["Noto Serif SC"]
    );
    assert!(parse_windows_font_registry_name("@Microsoft YaHei (TrueType)").is_empty());
    assert!(parse_windows_font_registry_name("Wingdings (TrueType)").is_empty());
    assert!(parse_windows_font_registry_name("Segoe Fluent Icons (TrueType)").is_empty());
}

#[cfg(windows)]
#[test]
fn expand_windows_short_path_handles_deleted_leaf_when_short_names_available() {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::Storage::FileSystem::GetShortPathNameW;
    use windows_core::PCWSTR;

    let temp = TempDir::new().unwrap();
    let long_dir = temp.path().join("very-long-directory-name-for-8dot3");
    fs::create_dir_all(&long_dir).unwrap();
    let doc = long_dir.join("note.md");
    fs::write(&doc, "# Deleted").unwrap();

    let wide_in: Vec<u16> = doc
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide_in` is null-terminated UTF-16; passing `None` queries the required size.
    let needed = unsafe { GetShortPathNameW(PCWSTR(wide_in.as_ptr()), None) };
    if needed == 0 || needed > 32_768 {
        return;
    }
    let mut buf = vec![0u16; needed as usize];
    // SAFETY: `buf` has `needed` writable UTF-16 elements.
    let written = unsafe { GetShortPathNameW(PCWSTR(wide_in.as_ptr()), Some(&mut buf)) };
    if written == 0 || written as usize > buf.len() {
        return;
    }
    buf.truncate(written as usize);
    let short_doc = PathBuf::from(OsString::from_wide(&buf));
    let has_tilde = short_doc.components().any(|c| match c {
        std::path::Component::Normal(part) => part.to_string_lossy().contains('~'),
        _ => false,
    });
    if !has_tilde {
        // Volume has 8.3 short name generation disabled; skip assertion gracefully.
        return;
    }

    let expected_long = query_windows_long_path(&short_doc).unwrap();
    fs::remove_file(&doc).unwrap();
    let expanded = expand_windows_short_path(&short_doc).unwrap();
    assert!(paths_equal(&expanded, &expected_long));
}

#[test]
fn preview_wikilink_resolves_alias_heading_and_block_without_mutating_recent() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let source = root.join("index.md");
    let target = root.join("guide.md");
    fs::write(&source, "# Index\nSee [[指南#^b1]].\n").unwrap();
    fs::write(
            &target,
            "---\ntitle: 使用指南\naliases:\n  - 指南\n---\n\n# 使用指南\n\n## 核心章节\n\n关键内容摘要。 ^b1\n",
        )
        .unwrap();

    let state = AppState::new(root.join("state.json"));
    open_workspace_internal(&root, Some(&normalize_display_path(&source)), &state).unwrap();
    let recent_before = state
        .session
        .lock()
        .unwrap()
        .store
        .state()
        .recent_files
        .len();

    let preview =
        preview_wikilink_impl(&normalize_display_path(&source), "指南#^b1", &state).unwrap();
    assert!(paths_equal(
        Path::new(&preview.target_path),
        &canonical_display_path(&target)
    ));
    assert_eq!(preview.title, "使用指南");
    assert_eq!(preview.file_name, "guide.md");
    assert_eq!(preview.block_id.as_deref(), Some("b1"));
    assert_eq!(preview.format, "markdown");
    assert!(preview.excerpt.contains("关键内容摘要。"));

    let recent_after = state
        .session
        .lock()
        .unwrap()
        .store
        .state()
        .recent_files
        .len();
    assert_eq!(recent_before, recent_after);
}

#[test]
fn v150_wikilink_backlinks_extract_and_dictionary_commands() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let note_a = root.join("alpha.md");
    let note_b = root.join("beta.md");
    let dict_file = root.join("mini.tsv");
    let pdf_file = root.join("sample.pdf");
    let out_pdf = root.join("extracted.pdf");
    fs::write(&note_a, "# Alpha\nJump to [[beta#Intro|Beta Intro]].\n").unwrap();
    fs::write(&note_b, "# Beta\n## Intro\nHello.\n").unwrap();
    fs::write(&dict_file, "reed\t/riːd/\t芦苇；留白阅读器\n").unwrap();
    fs::write(&pdf_file, b"%PDF-1.4\n%%EOF\n").unwrap();

    let state = AppState::new(root.join("state.json"));
    open_workspace_internal(&root, Some(&normalize_display_path(&note_a)), &state).unwrap();

    // Wikilink resolution
    let stamp = state.register_request(None, None);
    let res = open_wikilink_with_stamp(
        &normalize_display_path(&note_a),
        "beta#Intro",
        stamp,
        &state,
    )
    .unwrap();
    match res {
        RelativeOpenResponse::Opened {
            document, fragment, ..
        } => {
            assert_eq!(document.title, "Beta");
            assert_eq!(fragment.as_deref(), Some("Intro"));
        }
        _ => panic!("expected Opened response for wikilink"),
    }

    // Backlinks lookup
    let bl = list_backlinks_impl(&normalize_display_path(&note_b), &state).unwrap();
    assert_eq!(bl.items.len(), 1);
    assert_eq!(bl.items[0].source_title, "Alpha");

    // Dictionary unconfigured -> configured -> lookup -> clear
    let unconf = lookup_dictionary_impl("reed", &state).unwrap();
    assert!(!unconf.configured);
    let loaded = set_dictionary_file_impl(&dict_file, &state).unwrap();
    assert_eq!(loaded.entry_count, 1);
    let hit = lookup_dictionary_impl("reed", &state).unwrap();
    assert!(hit.configured);
    assert_eq!(hit.entries.len(), 1);
    assert_eq!(hit.entries[0].definition, "芦苇；留白阅读器");
    clear_dictionary_impl(&state).unwrap();
    let after_clear = lookup_dictionary_impl("reed", &state).unwrap();
    assert!(!after_clear.configured);

    // Extracted PDF pages authorization + stale token rejection
    let open_pdf = read_markdown_file_impl(&normalize_display_path(&pdf_file), &state).unwrap();
    assert_eq!(open_pdf.document.format, DocumentFormat::Pdf);
    let epoch = state.current_session_epoch();
    let tok = state.authorize_pdf_export(out_pdf.clone(), pdf_file.clone(), epoch);
    let mini_jpeg: Vec<u8> = vec![
        0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00, 0x01, 0x00, 0x02, 0x03, 0x01, 0x11, 0x00,
        0x02, 0x11, 0x00, 0x03, 0x11, 0x00, 0xFF, 0xD9,
    ];
    let payload = vec![PdfExtractPagePayload {
        width_pt: 595.28,
        height_pt: 841.89,
        jpeg_base64: encode_base64_standard(&mini_jpeg),
    }];
    let saved = export_extracted_pdf_pages_impl(tok, payload.clone(), &state).unwrap();
    assert!(paths_equal(Path::new(&saved), &out_pdf));
    assert!(fs::read(&out_pdf).unwrap().starts_with(b"%PDF-1.4\n"));
    // Consumed token must fail on replay
    assert!(export_extracted_pdf_pages_impl(tok, payload, &state).is_err());
}

#[test]
fn pdf_extract_rejects_source_overwrite_and_keeps_source_intact() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let note = root.join("note.md");
    let pdf_file = root.join("source.pdf");
    let original = b"%PDF-1.4\n1 0 obj\n<<>>\nendobj\n%%EOF\n".to_vec();
    fs::write(&note, "# Note").unwrap();
    fs::write(&pdf_file, &original).unwrap();

    let state = AppState::new(root.join("state.json"));
    open_workspace_internal(&root, Some(&normalize_display_path(&note)), &state).unwrap();
    let open_pdf = read_markdown_file_impl(&normalize_display_path(&pdf_file), &state).unwrap();
    assert_eq!(open_pdf.document.format, DocumentFormat::Pdf);

    let epoch = state.current_session_epoch();
    let mini_jpeg: Vec<u8> = vec![
        0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00, 0x01, 0x00, 0x02, 0x03, 0x01, 0x11, 0x00,
        0x02, 0x11, 0x00, 0x03, 0x11, 0x00, 0xFF, 0xD9,
    ];
    let make_payload = || {
        vec![PdfExtractPagePayload {
            width_pt: 595.28,
            height_pt: 841.89,
            jpeg_base64: encode_base64_standard(&mini_jpeg),
        }]
    };

    // Even if authorization somehow points the destination at the source PDF,
    // export refuses to overwrite it and leaves the bytes untouched.
    let tok = state.authorize_pdf_export(pdf_file.clone(), pdf_file.clone(), epoch);
    let err = export_extracted_pdf_pages_impl(tok, make_payload(), &state).unwrap_err();
    assert!(
        err.contains("不允许覆盖源 PDF 文档"),
        "unexpected error: {err}"
    );
    assert_eq!(fs::read(&pdf_file).unwrap(), original);
    // The rejected export consumed the single-use token.
    assert!(export_extracted_pdf_pages_impl(tok, make_payload(), &state).is_err());
    assert_eq!(fs::read(&pdf_file).unwrap(), original);
}

#[test]
fn pdf_extract_rejects_oversized_and_whitespace_base64_before_decoding() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let note = root.join("note.md");
    let pdf_file = root.join("sample.pdf");
    let out_pdf = root.join("out.pdf");
    fs::write(&note, "# Note").unwrap();
    fs::write(&pdf_file, b"%PDF-1.4\n%%EOF\n").unwrap();

    let state = AppState::new(root.join("state.json"));
    open_workspace_internal(&root, Some(&normalize_display_path(&note)), &state).unwrap();
    let open_pdf = read_markdown_file_impl(&normalize_display_path(&pdf_file), &state).unwrap();
    assert_eq!(open_pdf.document.format, DocumentFormat::Pdf);
    let epoch = state.current_session_epoch();

    // Each page is under the per-page cap, but the combined Base64 payload exceeds the
    // 64 MiB decoded budget and must be rejected before any page is decoded.
    let per_page_b64_len = 1_800_000usize;
    let oversized: Vec<PdfExtractPagePayload> = (0..MAX_PDF_EXTRACT_PAGES)
        .map(|_| PdfExtractPagePayload {
            width_pt: 595.28,
            height_pt: 841.89,
            jpeg_base64: "A".repeat(per_page_b64_len),
        })
        .collect();
    assert!(
        oversized.iter().map(|p| p.jpeg_base64.len()).sum::<usize>()
            > MAX_PDF_EXTRACT_TOTAL_BYTES.div_ceil(3) * 4
    );
    let tok = state.authorize_pdf_export(out_pdf.clone(), pdf_file.clone(), epoch);
    let err = export_extracted_pdf_pages_impl(tok, oversized, &state).unwrap_err();
    assert!(err.contains("64 MiB"), "unexpected error: {err}");
    assert!(!out_pdf.exists());

    // Whitespace is skipped by the shared Base64 decoder, so it is rejected up front.
    let spaced = vec![PdfExtractPagePayload {
        width_pt: 100.0,
        height_pt: 100.0,
        jpeg_base64: "A A A A".to_string(),
    }];
    let tok = state.authorize_pdf_export(out_pdf.clone(), pdf_file.clone(), epoch);
    let err = export_extracted_pdf_pages_impl(tok, spaced, &state).unwrap_err();
    assert!(err.contains("空白"), "unexpected error: {err}");
    assert!(!out_pdf.exists());
}

#[test]
fn backlinks_jobs_cancel_superseded_scans_and_reject_stale_epoch() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let note_a = root.join("alpha.md");
    let note_b = root.join("beta.md");
    fs::write(&note_a, "# Alpha\nJump to [[beta|Beta]].\n").unwrap();
    fs::write(&note_b, "# Beta\nHello.\n").unwrap();
    let state = AppState::new(root.join("state.json"));
    open_workspace_internal(&root, Some(&normalize_display_path(&note_a)), &state).unwrap();
    let target = normalize_display_path(&note_b);
    let (canonical, ws_pairs) = prepare_backlinks_inputs(&target, &state).unwrap();
    let epoch = state.current_session_epoch();

    // A newer request supersedes the older job id.
    let job_old = state.begin_backlinks_job();
    assert!(state.is_backlinks_job_current(job_old));
    let job_new = state.begin_backlinks_job();
    assert_ne!(job_old, job_new);
    assert!(!state.is_backlinks_job_current(job_old));
    assert!(state.is_backlinks_job_current(job_new));
    assert!(!state.is_backlinks_job_current(0));

    // The superseded job stops cooperatively (Ok(None)) and is surfaced as STALE.
    let err = run_backlinks_job(&canonical, &ws_pairs, job_old, epoch, &state).unwrap_err();
    assert_eq!(err, STALE_REQUEST_ERR);

    // The current job returns the real backlink result.
    let ok = run_backlinks_job(&canonical, &ws_pairs, job_new, epoch, &state).unwrap();
    assert_eq!(ok.items.len(), 1);
    assert_eq!(ok.items[0].source_title, "Alpha");

    // An epoch change also cancels the job closure.
    let err = run_backlinks_job(
        &canonical,
        &ws_pairs,
        job_new,
        epoch.wrapping_add(1),
        &state,
    )
    .unwrap_err();
    assert_eq!(err, STALE_REQUEST_ERR);

    // Two concurrent tasks: once the newer task begins its scan, the older in-flight
    // task observes cancellation and reports STALE instead of returning results.
    let job_a = state.begin_backlinks_job();
    let (start_tx, start_rx) = std::sync::mpsc::channel::<()>();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<Result<BacklinksResponse, String>>();
    let canonical_for_old = canonical.clone();
    let ws_for_old = ws_pairs.clone();
    let state_ref = &state;
    std::thread::scope(|scope| {
        scope.spawn(move || {
            start_rx.recv().unwrap();
            let res = run_backlinks_job(&canonical_for_old, &ws_for_old, job_a, epoch, state_ref);
            done_tx.send(res).unwrap();
        });
        let job_b = state.begin_backlinks_job();
        start_tx.send(()).unwrap();
        assert!(state.is_backlinks_job_current(job_b));
        let res = run_backlinks_job(&canonical, &ws_pairs, job_b, epoch, &state).unwrap();
        assert_eq!(res.items.len(), 1);
        assert_eq!(done_rx.recv().unwrap().unwrap_err(), STALE_REQUEST_ERR);
    });

    // A new session cancels all in-flight jobs.
    state.begin_new_session();
    assert!(!state.is_backlinks_job_current(job_new));
    assert!(!state.is_backlinks_job_current(job_a));

    // Session-provided epoch mismatch is rejected before scanning.
    assert_eq!(
        list_backlinks_expected_epoch(Some(epoch), &state).unwrap_err(),
        STALE_REQUEST_ERR
    );
    assert_eq!(
        list_backlinks_expected_epoch(None, &state).unwrap(),
        state.current_session_epoch()
    );
}

#[test]
fn dictionary_set_and_clear_preserve_cache_on_failure_and_reload_on_change() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let state_file = root.join("state.json");
    let dict_a = root.join("a.tsv");
    let dict_b = root.join("b.tsv");
    fs::write(&dict_a, "reed\t/riːd/\t芦苇\n").unwrap();
    fs::write(&dict_b, "serendipity\t/\t意外发现\n").unwrap();

    let state = AppState::new(state_file);
    let info_a = set_dictionary_file_impl(&dict_a, &state).unwrap();
    assert_eq!(info_a.entry_count, 1);
    let key_a = reader_core::dictionary::dictionary_cache_key(&dict_a).unwrap();
    assert!(state.get_cached_dictionary(&key_a).is_some());
    assert_eq!(
        lookup_dictionary_impl("reed", &state)
            .unwrap()
            .entries
            .len(),
        1
    );

    // Setting a non-existent dictionary fails and must leave the old cache + state intact.
    assert!(set_dictionary_file_impl(&root.join("missing.tsv"), &state).is_err());
    assert!(state.get_cached_dictionary(&key_a).is_some());
    let still_a = lookup_dictionary_impl("reed", &state).unwrap();
    assert!(still_a.configured);
    assert_eq!(still_a.entries.len(), 1);

    // Switching to B replaces the cache only after B loaded + persisted.
    let info_b = set_dictionary_file_impl(&dict_b, &state).unwrap();
    assert_eq!(info_b.entry_count, 1);
    let key_b = reader_core::dictionary::dictionary_cache_key(&dict_b).unwrap();
    assert!(state.get_cached_dictionary(&key_b).is_some());
    assert!(state.get_cached_dictionary(&key_a).is_none());
    assert_eq!(
        lookup_dictionary_impl("serendipity", &state)
            .unwrap()
            .entries
            .len(),
        1
    );

    // In-place content change is observed on the next lookup (fingerprint mismatch reload).
    fs::write(&dict_b, "serendipity\t/\t意外发现\nephemeral\t/\t短暂\n").unwrap();
    let changed = lookup_dictionary_impl("ephemeral", &state).unwrap();
    assert!(changed.configured);
    assert_eq!(changed.entries.len(), 1);
    let key_b2 = reader_core::dictionary::dictionary_cache_key(&dict_b).unwrap();
    assert_ne!(key_b, key_b2);
    assert!(state.get_cached_dictionary(&key_b2).is_some());
    assert!(state.get_cached_dictionary(&key_b).is_none());

    // Removing the configured dictionary fails lookup and drops the loaded handle.
    fs::remove_file(&dict_b).unwrap();
    assert!(lookup_dictionary_impl("serendipity", &state).is_err());
    assert!(state.get_cached_dictionary(&key_b2).is_none());

    // A successful clear empties persisted state and cache.
    clear_dictionary_impl(&state).unwrap();
    assert!(!lookup_dictionary_impl("reed", &state).unwrap().configured);
}

#[test]
fn dictionary_persistence_failure_keeps_old_cache_and_state_consistent() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let blocked = root.join("blocked-state");
    fs::write(&blocked, b"not a directory").unwrap();
    // Parent of the state file is a regular file, so every persisted state save fails.
    let state = AppState::new(blocked.join("state.json"));
    let dict_a = root.join("a.tsv");
    let dict_b = root.join("b.tsv");
    fs::write(&dict_a, "reed\t/riːd/\t芦苇\n").unwrap();
    fs::write(&dict_b, "serendipity\t/\t意外发现\n").unwrap();

    // Seed the in-memory configured path (matching what set would persist) and warm cache A.
    let canonical_a = load_local_dictionary(&dict_a).unwrap().info().path.clone();
    state
        .session
        .lock()
        .unwrap()
        .store
        .set_dictionary_path(Some(canonical_a));
    let key_a = reader_core::dictionary::dictionary_cache_key(&dict_a).unwrap();
    assert_eq!(
        lookup_dictionary_impl("reed", &state)
            .unwrap()
            .entries
            .len(),
        1
    );
    assert!(state.get_cached_dictionary(&key_a).is_some());

    // set: persistence fails -> Err, new dictionary is not cached and A stays active.
    assert!(set_dictionary_file_impl(&dict_b, &state).is_err());
    let key_b = reader_core::dictionary::dictionary_cache_key(&dict_b).unwrap();
    assert!(state.get_cached_dictionary(&key_b).is_none());
    assert!(state.get_cached_dictionary(&key_a).is_some());
    let still_a = lookup_dictionary_impl("reed", &state).unwrap();
    assert!(still_a.configured);
    assert_eq!(still_a.entries.len(), 1);

    // clear: persistence fails -> Err, cache and configured state remain intact.
    assert!(clear_dictionary_impl(&state).is_err());
    assert!(state.get_cached_dictionary(&key_a).is_some());
    let still_configured = lookup_dictionary_impl("reed", &state).unwrap();
    assert!(still_configured.configured);
    assert_eq!(still_configured.entries.len(), 1);
}

#[test]
fn bootstrap_defers_dictionary_loading_until_get_dictionary_info() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let note = root.join("note.md");
    let dict_file = root.join("mini.tsv");
    let state_file = root.join("state.json");
    fs::write(&note, "# Note\n").unwrap();
    fs::write(&dict_file, "reed\t/riːd/\t芦苇\n").unwrap();

    {
        let state = AppState::new(state_file.clone());
        open_workspace_internal(&root, Some(&normalize_display_path(&note)), &state).unwrap();
        set_dictionary_file_impl(&dict_file, &state).unwrap();
        // Drop the warm cache so only the persisted path carries over.
        state.clear_dictionary_cache();
    }

    let state = AppState::new(state_file);
    let key = reader_core::dictionary::dictionary_cache_key(&dict_file).unwrap();
    assert!(state.get_cached_dictionary(&key).is_none());
    // Bootstrap must not load the full dictionary or populate the cache.
    let boot = bootstrap_session_with_samples(None, &state).unwrap();
    assert!(boot.dictionary_info.is_none());
    assert!(boot.active_document.is_some());
    assert!(state.get_cached_dictionary(&key).is_none());

    // The on-demand resolver (used by async `get_dictionary_info`) returns the info
    // and only now fills the cache.
    let info = resolve_bootstrap_dictionary_info(&state).expect("dictionary resolves on demand");
    assert_eq!(info.entry_count, 1);
    assert!(state.get_cached_dictionary(&key).is_some());
    assert_eq!(
        resolve_bootstrap_dictionary_info(&state)
            .unwrap()
            .entry_count,
        1
    );

    // A missing/broken dictionary never blocks bootstrap and resolves to None.
    fs::remove_file(&dict_file).unwrap();
    state.clear_dictionary_cache();
    let boot_after_removal = bootstrap_session_with_samples(None, &state).unwrap();
    assert!(boot_after_removal.dictionary_info.is_none());
    assert!(resolve_bootstrap_dictionary_info(&state).is_none());
}

#[test]
fn refresh_active_workspace_rejects_ancestor_junction_root_swap() {
    let temp = TempDir::new().unwrap();
    let docs = temp.path().join("docs");
    fs::create_dir_all(&docs).unwrap();
    fs::write(docs.join("note.md"), "# Original\n").unwrap();
    let state = AppState::new(temp.path().join("state.json"));
    open_workspace_internal(&docs, None, &state).unwrap();
    assert_eq!(state.get_workspaces().len(), 1);

    let replacement = temp.path().join("replacement");
    fs::create_dir_all(&replacement).unwrap();
    fs::write(replacement.join("note.md"), "# Replacement\n").unwrap();
    fs::rename(&docs, temp.path().join("docs-moved")).unwrap();
    if !create_test_directory_link(&docs, &replacement) {
        return;
    }

    let stamp = state.register_request(None, None);
    let refreshed = refresh_active_workspace_with_stamp(stamp, &state).unwrap();

    assert!(refreshed.workspaces.is_empty());
    assert!(refreshed.workspace.is_none());
    assert!(state.get_workspaces().is_empty());
    assert!(state.get_active_workspace().is_none());
    assert!(state.get_active_mdasset_scope().is_none());
    assert!(state.get_active_document_path().is_none());

    remove_test_directory_link(&docs);
}

#[test]
fn recent_and_favorite_opens_reject_ancestor_junction_swap() {
    let temp = TempDir::new().unwrap();
    let docs = temp.path().join("docs");
    fs::create_dir_all(&docs).unwrap();
    let note = docs.join("note.md");
    fs::write(&note, "# Original\n").unwrap();
    let state = AppState::new(temp.path().join("state.json"));
    open_workspace_internal(&docs, None, &state).unwrap();
    toggle_favorite_file_impl(&note.to_string_lossy(), None, &state).unwrap();
    assert_eq!(
        state
            .session
            .lock()
            .unwrap()
            .store
            .state()
            .favorite_files
            .len(),
        1
    );
    assert_eq!(
        state
            .session
            .lock()
            .unwrap()
            .store
            .state()
            .recent_files
            .len(),
        1
    );

    let replacement = temp.path().join("replacement");
    fs::create_dir_all(&replacement).unwrap();
    fs::write(replacement.join("note.md"), "# Replacement\n").unwrap();
    fs::rename(&docs, temp.path().join("docs-moved")).unwrap();
    if !create_test_directory_link(&docs, &replacement) {
        return;
    }

    let note_str = note.to_string_lossy().to_string();
    let recent_stamp = state.register_request(None, None);
    assert!(open_recent_file_with_stamp(&note_str, recent_stamp, &state).is_err());
    let favorite_stamp = state.register_request(None, None);
    assert!(open_favorite_file_with_stamp(&note_str, favorite_stamp, &state).is_err());

    remove_test_directory_link(&docs);
}

#[test]
fn bootstrap_rejects_ancestor_junction_targets() {
    let temp = TempDir::new().unwrap();
    let docs = temp.path().join("docs");
    fs::create_dir_all(&docs).unwrap();
    let note = docs.join("note.md");
    fs::write(&note, "# Original\n").unwrap();
    let state = AppState::new(temp.path().join("state.json"));
    open_workspace_internal(&docs, None, &state).unwrap();
    toggle_favorite_file_impl(&note.to_string_lossy(), None, &state).unwrap();

    let replacement = temp.path().join("replacement");
    fs::create_dir_all(&replacement).unwrap();
    fs::write(replacement.join("note.md"), "# Replacement\n").unwrap();
    fs::rename(&docs, temp.path().join("docs-moved")).unwrap();
    if !create_test_directory_link(&docs, &replacement) {
        return;
    }

    let boot = bootstrap_session_with_samples(None, &state).unwrap();
    assert!(boot.workspaces.is_empty());
    assert!(boot.workspace.is_none());
    assert!(boot.active_document.is_none());
    assert!(boot.recent_files.is_empty());
    assert!(boot.favorite_files.is_empty());

    remove_test_directory_link(&docs);
}

#[test]
fn authorized_navigation_is_blocked_during_pdf_export_without_consuming_token() {
    let temp = TempDir::new().unwrap();
    let first = temp.path().join("first.md");
    let second = temp.path().join("second.md");
    fs::write(&first, "# First\n").unwrap();
    fs::write(&second, "# Second\n").unwrap();

    let state = AppState::new(temp.path().join("state.json"));
    open_workspace_internal(&first, None, &state).unwrap();
    let original_active = state.get_active_document_path();
    let token = state.authorize_target(second.clone());
    let stamp = state.register_request(None, None);
    let guard = state.try_begin_pdf_export().expect("export guard");

    assert!(open_authorized_target_with_stamp(token, stamp, None, &state).is_err());
    assert_eq!(state.get_active_document_path(), original_active);
    assert_eq!(
        state.get_active_document_path(),
        Some(canonical_display_path(&first))
    );

    drop(guard);
    let opened = open_authorized_target_with_stamp(token, stamp, None, &state).unwrap();
    assert_eq!(
        opened.document.and_then(|doc| doc.path),
        Some(normalize_display_path(&canonical_display_path(&second)))
    );
}

#[test]
fn recovery_suspension_rejects_file_mutations_before_touching_the_document() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let doc = root.join("source.md");
    fs::write(&doc, "# Source").unwrap();
    let state = AppState::new(root.join("state.json"));
    open_workspace_internal(&doc, None, &state).unwrap();
    let path = normalize_display_path(&doc);
    state
        .session
        .lock()
        .unwrap()
        .store
        .suspend_writes("pending recovery");
    let result = rename_scoped_file_with_stamp(
        &path,
        "renamed.md",
        None,
        state.register_request(None, None),
        &state,
    );
    assert_eq!(result.unwrap_err(), "pending recovery");
    let result = trash_scoped_file_with_deleter(
        &path,
        None,
        state.register_request(None, None),
        &state,
        |_| panic!("must refuse before deleting"),
    );
    assert_eq!(result.unwrap_err(), "pending recovery");
    assert_eq!(fs::read_to_string(&doc).unwrap(), "# Source");
    assert!(!root.join("renamed.md").exists());
}
