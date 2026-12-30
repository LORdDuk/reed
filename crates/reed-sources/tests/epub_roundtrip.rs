use reed_sources::{
    epub_builder::EpubBuilder, CancellationToken, Cover, SourceError, MAX_PAGE_BYTES,
};
use std::{
    fs,
    io::{Cursor, Read},
};
use zip::{CompressionMethod, ZipArchive};

#[test]
fn epub3_is_offline_and_round_trips_through_the_existing_reader() {
    let token = CancellationToken::new();
    let mut book = EpubBuilder::new("urn:reed:sample", "留白 & <选集>", Some("作者甲")).unwrap();
    book.add_chapter(
        "第一章 & 上",
        r#"<p onclick="alert(0)">晴日&nbsp;读书<br>下行。</p>
        <script>discarded()</script><style>body {color:red;}</style>
        <img src="https://unused.test/image"><a href="https://unused.test/">保留文字</a>
        <iframe>deleted</iframe><p>结尾 &amp; 字符<hr></p>"#,
        &token,
    )
    .unwrap();
    book.add_chapter("第二章 <下>", "<p>第二章正文 <b>书页</b></p>", &token)
        .unwrap();
    let gif =
        b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
    let cover = Cover::from_bytes(gif.to_vec()).unwrap();
    let bytes = book.finish(Some(&cover), &token).unwrap();

    let mut zip = ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut mime = String::new();
    {
        let mut first = zip.by_index(0).unwrap();
        assert_eq!(first.name(), "mimetype");
        assert_eq!(first.compression(), CompressionMethod::Stored);
        first.read_to_string(&mut mime).unwrap();
    }
    assert_eq!(mime, "application/epub+zip");
    for name in [
        "META-INF/container.xml",
        "EPUB/book.opf",
        "EPUB/nav.xhtml",
        "EPUB/ch1.xhtml",
        "EPUB/ch2.xhtml",
    ] {
        let mut xml = String::new();
        zip.by_name(name).unwrap().read_to_string(&mut xml).unwrap();
        roxmltree::Document::parse(&xml).unwrap();
        for blocked in [
            "<script",
            "onclick",
            "discarded",
            "<iframe",
            "deleted",
            "<img",
            "unused.test",
        ] {
            assert!(!xml.contains(blocked));
        }
        if name.ends_with(".opf") {
            assert!(xml.contains("version=\"3.0\""));
            assert!(xml.contains("dcterms:modified"));
        }
    }
    let temp = tempfile::tempdir().unwrap();
    let root = reader_core::canonical_display_path(temp.path());
    let path = root.join("generated.epub");
    fs::write(&path, &bytes).unwrap();
    let first = reader_core::parse_epub_file(&path, Some(0), Some(&root)).unwrap();
    assert_eq!(first.title, "留白 & <选集>");
    assert_eq!(first.section.unwrap().total, 2);
    assert_eq!(first.toc.len(), 2);
    assert_eq!(first.toc[0].title, "第一章 & 上");
    assert_eq!(first.toc[1].section_index, Some(1));
    assert!(first.html.contains("晴日") && first.html.contains("保留文字"));
    let last = reader_core::parse_epub_file(&path, Some(1), Some(&root)).unwrap();
    assert!(last.html.contains("第二章正文"));
    let art = reader_core::extract_epub_cover_image(&path, 512 * 1024)
        .unwrap()
        .unwrap();
    assert_eq!(art.mime_type, "image/gif");
    assert_eq!(art.bytes, gif);
}

#[test]
fn invalid_metadata_oversized_pages_and_cancelled_builds_are_rejected() {
    let token = CancellationToken::new();
    assert!(EpubBuilder::new("test", "bad\0title", None).is_err());
    let mut book = EpubBuilder::new("test", "title", None).unwrap();
    assert_eq!(
        book.add_chapter("Test", &"x".repeat(MAX_PAGE_BYTES + 1), &token),
        Err(SourceError::TooLarge)
    );
    assert_eq!(
        book.add_chapter("Test", "<script>bad()</script>", &token),
        Err(SourceError::InvalidBook)
    );
    assert_eq!(book.finish(None, &token), Err(SourceError::InvalidBook));
    let mut book = EpubBuilder::new("test", "title", None).unwrap();
    book.add_chapter("Test", "<p>ok</p>", &token).unwrap();
    token.cancel();
    assert_eq!(
        book.add_chapter("Test 2", "text", &token),
        Err(SourceError::Cancelled)
    );
    assert_eq!(book.finish(None, &token), Err(SourceError::Cancelled));
}

#[test]
fn long_book_reads_past_search_budget_and_reports_coverage_even_on_cache_hit() {
    let token = CancellationToken::new();
    let mut builder = EpubBuilder::new("long", "长篇", None).unwrap();
    for i in 1..=3000 {
        let title = format!("chapter{i}");
        let text = if i > 200 { "late-text" } else { "early-text" };
        builder.add_chapter(&title, text, &token).unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let path = reader_core::canonical_display_path(dir.path()).join("long.epub");
    fs::write(&path, builder.finish(None, &token).unwrap()).unwrap();
    for index in [200, 2999] {
        let doc = reader_core::parse_epub_file(&path, Some(index), None).unwrap();
        assert!(doc.html.contains("late-text"));
        assert_eq!(doc.section.unwrap().index, index);
    }
    let snapshot = reader_core::open_target(&path).unwrap();
    let roots = vec![(
        reader_core::WorkspaceScope::from_snapshot(&snapshot).unwrap(),
        snapshot,
    )];
    let engine = reader_core::WorkspaceSearchEngine::new();
    for _ in 0..2 {
        let result = engine
            .search_workspaces(
                &roots,
                &reader_core::SearchOptions {
                    query: "late-text".into(),
                    ..Default::default()
                },
                || false,
            )
            .unwrap();
        assert_eq!(result.total_hits, 0);
        let (_, complete, total) = &result.coverage.partial_epubs[0];
        assert_eq!((*complete, *total), (200, 3000));
    }
}
