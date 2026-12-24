//! Regression test for audit finding R-03.
//!
//! `extract_html_body_inner` used to rescan the whole remaining chapter for a closing
//! `</head>` at every repeated, unclosed `<head>` tag. A tiny EPUB chapter containing
//! tens of thousands of `<head>` tags therefore took seconds (quadratic work). The
//! scan must stay linear: once no closing head exists, later `<head>` tags must not
//! trigger another full-suffix search.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use reader_core::parse_epub_file;
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn write_head_flood_epub(path: &Path, chapter: &str) {
    let file = fs::File::create(path).unwrap();
    let mut zip = ZipWriter::new(file);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    zip.start_file("META-INF/container.xml", deflated).unwrap();
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#,
    )
    .unwrap();

    zip.start_file("OEBPS/content.opf", deflated).unwrap();
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>Head Flood</dc:title>
  </metadata>
  <manifest>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine><itemref idref="ch1"/></spine>
</package>"#,
    )
    .unwrap();

    zip.start_file("OEBPS/ch1.xhtml", deflated).unwrap();
    zip.write_all(chapter.as_bytes()).unwrap();
    zip.finish().unwrap();
}

#[test]
fn repeated_unclosed_head_tags_do_not_make_epub_body_extraction_quadratic() {
    let temp = TempDir::new().unwrap();
    let epub_path = temp.path().join("head-flood.epub");
    // Mirrors the audit reproducer: no closing </head>, repeated <head> tags.
    // (20k repeats is enough to make the old quadratic scan take seconds in a debug build.)
    let chapter = format!("<html>{}<body></body></html>", "<head>".repeat(20_000));
    write_head_flood_epub(&epub_path, &chapter);

    let started = Instant::now();
    let doc = parse_epub_file(&epub_path, Some(0), Some(temp.path())).expect("parse head flood");
    let elapsed = started.elapsed();

    assert!(!doc.html.contains("<head"));
    // Linear scan is a few milliseconds; the old quadratic scan took seconds here.
    assert!(
        elapsed < Duration::from_secs(1),
        "repeated unclosed <head> tags took {elapsed:?} (quadratic head scan?)"
    );
}
