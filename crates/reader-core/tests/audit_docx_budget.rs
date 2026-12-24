//! Regression test for audit finding R-02.
//!
//! `read_footnotes` used to deep-clone the full `DocxStyles` and `DocxRelationships`
//! maps for every footnote, even one never referenced from the document. A tiny DOCX
//! with thousands of footnotes and thousands of styles therefore did O(footnotes x
//! styles) work (tens of seconds). Sharing those read-only maps must keep the work
//! roughly linear in the input size, both in time and in allocated bytes.

use std::alloc::{GlobalAlloc, Layout, System};
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use reader_core::parse_docx_file;
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

struct CountingAllocator;

static ALLOCATED_BYTES: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATED_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCATED_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if new_size > layout.size() {
            ALLOCATED_BYTES.fetch_add(new_size - layout.size(), Ordering::Relaxed);
        }
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_ALLOCATOR: CountingAllocator = CountingAllocator;

fn write_zip_entries(path: &Path, entries: &[(&str, &[u8])]) {
    let file = fs::File::create(path).unwrap();
    let mut writer = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, bytes) in entries {
        writer.start_file(*name, options).unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap();
}

fn build_footnote_flood_docx(
    style_count: usize,
    footnote_count: usize,
    relationship_count: usize,
) -> Vec<(&'static str, Vec<u8>)> {
    let document = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:r><w:t>body text</w:t></w:r><w:r><w:footnoteReference w:id="0"/></w:r></w:p>
  </w:body>
</w:document>"#;

    let mut styles = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
    );
    styles.push_str(
        r#"<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style>"#,
    );
    for i in 0..style_count {
        let _ = write!(
            styles,
            r#"<w:style w:type="paragraph" w:styleId="filler{i}"><w:name w:val="filler {i}"/></w:style>"#
        );
    }
    styles.push_str("</w:styles>");

    let mut footnotes = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
    );
    footnotes.push_str(
        r#"<w:footnote w:id="0"><w:p><w:r><w:t>Flood footnote text</w:t></w:r></w:p></w:footnote>"#,
    );
    for i in 1..footnote_count {
        let _ = write!(footnotes, r#"<w:footnote w:id="{i}"><w:p/></w:footnote>"#);
    }
    footnotes.push_str("</w:footnotes>");

    let mut rels = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for i in 0..relationship_count {
        let _ = write!(
            rels,
            r#"<Relationship Id="r{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/{i}" TargetMode="External"/>"#
        );
    }
    rels.push_str("</Relationships>");

    vec![
        ("word/document.xml", document.as_bytes().to_vec()),
        ("word/styles.xml", styles.into_bytes()),
        ("word/footnotes.xml", footnotes.into_bytes()),
        ("word/_rels/footnotes.xml.rels", rels.into_bytes()),
    ]
}

#[test]
fn docx_footnotes_do_not_deep_clone_styles_and_relationships_per_footnote() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("footnote-flood.docx");
    let entries = build_footnote_flood_docx(2_000, 2_000, 2_000);
    let refs: Vec<(&str, &[u8])> = entries.iter().map(|(k, v)| (*k, v.as_slice())).collect();
    write_zip_entries(&path, &refs);

    let before = ALLOCATED_BYTES.load(Ordering::Relaxed);
    let started = Instant::now();
    let doc = parse_docx_file(&path, None, Some(temp.path())).expect("parse footnote flood");
    let elapsed = started.elapsed();
    let allocated = ALLOCATED_BYTES
        .load(Ordering::Relaxed)
        .saturating_sub(before);

    assert!(doc.html.contains("Flood footnote text"));

    // Before the fix (deep clone per footnote) this fixture allocated hundreds of MiB
    // and took multiple seconds. After sharing the maps it is one small allocation
    // budget and a few milliseconds.
    assert!(
        allocated < 64 * 1024 * 1024,
        "parsing a 2000-footnote DOCX allocated {allocated} bytes (per-footnote map clones?)"
    );
    assert!(
        elapsed < Duration::from_secs(2),
        "parsing a 2000-footnote DOCX took {elapsed:?} (per-footnote map clones?)"
    );
}
