//! Independent adversarial regression tests written by QA (not by the fix authors).
//!
//! Every test here goes through the public crate API so it proves the fixes hold at the real
//! entry points (`parse_*_file`, `load_local_dictionary`, `find_backlinks`,
//! `read_document_in_scope_with_limit`, `build_pdf_from_jpeg_pages`, `parse_plain_text_bytes`,
//! `WorkspaceSearchEngine`) and not only inside unit-test-only helpers.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use reader_core::{
    build_pdf_from_jpeg_pages, canonical_display_path, find_backlinks, load_local_dictionary,
    open_target, parse_docx_file, parse_jpeg_dimensions, parse_plain_text_bytes, parse_pptx_file,
    parse_xlsx_file, read_document_in_scope_with_limit, CoreError, DocumentFormat, PdfRasterPage,
    SearchOptions, WorkspaceScope, WorkspaceSearchEngine,
};
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let file = fs::File::create(path).unwrap();
    let mut writer = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, bytes) in entries {
        writer.start_file(*name, options).unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap();
}

fn make_workspace(dir: &Path) -> Vec<(WorkspaceScope, reader_core::WorkspaceSnapshot)> {
    let snap = open_target(dir).expect("open workspace");
    let scope = WorkspaceScope::from_snapshot(&snap).expect("scope");
    vec![(scope, snap)]
}

fn search_in_workspace(
    dir: &Path,
    query: &str,
    max_hits_per_file: usize,
) -> reader_core::WorkspaceSearchResponse {
    let ws = make_workspace(dir);
    let options = SearchOptions {
        query: query.to_string(),
        limit: 100,
        max_hits_per_file,
        ..SearchOptions::default()
    };
    WorkspaceSearchEngine::new()
        .search_workspaces(&ws, &options, || false)
        .expect("workspace search succeeds")
}

#[test]
fn search_counts_dense_single_line_matches_without_retaining_all_spans() {
    let temp = TempDir::new().unwrap();
    let text = "x".repeat(2_000_000);
    fs::write(temp.path().join("dense.md"), text).unwrap();

    let response = search_in_workspace(temp.path(), "x", 1);
    assert_eq!(response.groups.len(), 1);
    assert_eq!(response.groups[0].total_matches, 2_000_000);
    assert_eq!(response.groups[0].hits.len(), 1);
}

#[test]
fn search_cache_invalidates_same_size_same_mtime_file_replacement() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("cache.md");
    fs::write(&path, "# Cache\nold_cache_token\n").unwrap();
    let workspace = make_workspace(temp.path());
    let engine = WorkspaceSearchEngine::new();
    let options = SearchOptions {
        query: "old_cache_token".to_string(),
        ..SearchOptions::default()
    };
    assert_eq!(
        engine
            .search_workspaces(&workspace, &options, || false)
            .unwrap()
            .groups[0]
            .total_matches,
        1
    );

    let original_modified = fs::metadata(&path).unwrap().modified().unwrap();
    let replacement = temp.path().join("replacement.tmp");
    fs::write(&replacement, "# Cache\nnew_cache_token\n").unwrap();
    fs::remove_file(&path).unwrap();
    fs::rename(&replacement, &path).unwrap();
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_times(fs::FileTimes::new().set_modified(original_modified))
        .unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().modified().unwrap(),
        original_modified
    );

    assert!(engine
        .search_workspaces(&workspace, &options, || false)
        .unwrap()
        .groups
        .is_empty());
    let fresh = SearchOptions {
        query: "new_cache_token".to_string(),
        ..options
    };
    assert_eq!(
        engine
            .search_workspaces(&workspace, &fresh, || false)
            .unwrap()
            .groups[0]
            .total_matches,
        1
    );
}

// ---------------------------------------------------------------------------
// DOCX: #1 (UTF-8 field code panic), #27 (nested fields / ins / sdt / controls)
// ---------------------------------------------------------------------------

const CJK_AND_NESTED_DOCX: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:r><w:fldChar w:fldCharType="begin"/></w:r>
      <w:r><w:instrText xml:space="preserve"> REF 标题标题标题 </w:instrText></w:r>
      <w:r><w:fldChar w:fldCharType="separate"/></w:r>
      <w:r><w:t>中文域显示文本</w:t></w:r>
      <w:r><w:fldChar w:fldCharType="end"/></w:r>
    </w:p>
    <w:p>
      <w:r><w:fldChar w:fldCharType="begin"/></w:r>
      <w:r><w:instrText xml:space="preserve"> HYPERLINK "https://example.com/nested" </w:instrText></w:r>
      <w:r><w:fldChar w:fldCharType="begin"/></w:r>
      <w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r>
      <w:r><w:t>PAGELEAK</w:t></w:r>
      <w:r><w:fldChar w:fldCharType="separate"/></w:r>
      <w:r><w:t>1</w:t></w:r>
      <w:r><w:fldChar w:fldCharType="end"/></w:r>
      <w:r><w:fldChar w:fldCharType="separate"/></w:r>
      <w:r><w:t>NestedDisplay</w:t></w:r>
      <w:r><w:fldChar w:fldCharType="end"/></w:r>
    </w:p>
    <w:p>
      <w:r><w:fldChar w:fldCharType="begin"/></w:r>
      <w:r><w:instrText xml:space="preserve"> HYPERLINK "https://example.com/ins" </w:instrText></w:r>
      <w:r><w:fldChar w:fldCharType="separate"/></w:r>
      <w:ins><w:r><w:t>InsDisplay</w:t></w:r></w:ins>
      <w:sdt><w:sdtContent><w:r><w:t>SdtDisplay</w:t></w:r></w:sdtContent></w:sdt>
      <w:r><w:fldChar w:fldCharType="end"/></w:r>
    </w:p>
    <w:p>
      <w:r><w:fldChar w:fldCharType="begin"/></w:r>
      <w:r><w:instrText xml:space="preserve">&#9; HYPERLINK "https://example.com/tab" </w:instrText></w:r>
      <w:r><w:fldChar w:fldCharType="separate"/></w:r>
      <w:r><w:t>TabDisplay</w:t></w:r>
      <w:r><w:fldChar w:fldCharType="end"/></w:r>
    </w:p>
    <w:p>
      <w:r><w:fldChar w:fldCharType="begin"/></w:r>
      <w:r><w:instrText xml:space="preserve"> HYPERLINK "https://example.com/simple" </w:instrText></w:r>
      <w:r><w:fldChar w:fldCharType="separate"/></w:r>
      <w:r><w:t>SimpleDisplay</w:t></w:r>
      <w:r><w:fldChar w:fldCharType="end"/></w:r>
    </w:p>
  </w:body>
</w:document>"#;

#[test]
fn docx_cjk_field_does_not_panic_and_complex_fields_render_links_in_order() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("fields.docx");
    write_zip(
        &path,
        &[("word/document.xml", CJK_AND_NESTED_DOCX.as_bytes())],
    );

    let doc = parse_docx_file(&path, None, Some(temp.path()))
        .expect("DOCX with CJK field instruction code must parse without panicking");
    let html = &doc.html;

    // #1: the non-ASCII field instruction must render its display result as plain text.
    assert!(html.contains("中文域显示文本"), "html: {html}");
    assert!(
        !html.contains("REF 标题"),
        "instruction must not leak: {html}"
    );

    // #27: nested field instruction text must not leak into the document body; the nested
    // display result stays inside the outer field's hyperlink.
    assert!(
        !html.contains("PAGELEAK"),
        "nested instruction leaked: {html}"
    );
    assert!(
        html.contains("<a href=\"https://example.com/nested\">NestedDisplay</a>"),
        "nested display should stay inside outer hyperlink: {html}"
    );

    // #27: tracked insertion and content control inside the display phase keep document order
    // and remain part of the field hyperlink.
    assert!(
        html.contains("<a href=\"https://example.com/ins\">InsDisplaySdtDisplay</a>"),
        "ins/sdt inside display phase: {html}"
    );

    // #27: leading TAB control character before HYPERLINK must not disable link extraction.
    assert!(
        html.contains("<a href=\"https://example.com/tab\">TabDisplay</a>"),
        "tab-prefixed HYPERLINK: {html}"
    );
    assert!(
        html.contains("<a href=\"https://example.com/simple\">SimpleDisplay</a>"),
        "plain field hyperlink: {html}"
    );

    // Both the render path and the search-indexing path must survive the CJK field code.
    let resp = search_in_workspace(temp.path(), "NestedDisplay", 20);
    assert!(
        resp.total_hits >= 1 && resp.groups.iter().any(|g| g.format == DocumentFormat::Docx),
        "search over DOCX with complex fields: {resp:?}"
    );
}

// ---------------------------------------------------------------------------
// XLSX: #2 (#4) hyperlink range / row overflow, #3 shared-string amplification,
//       #6 r:id, #29 synthetic header sourcepos + horizontal merge col_count
// ---------------------------------------------------------------------------

fn xlsx_workbook(sheets: &[(&str, &str)]) -> (String, String) {
    let mut sheet_entries = String::new();
    let mut rel_entries = String::new();
    for (i, (name, _)) in sheets.iter().enumerate() {
        let n = i + 1;
        sheet_entries.push_str(&format!(
            r#"<sheet name="{name}" sheetId="{n}" id="{n}" r:id="rId{n}"/>"#
        ));
        rel_entries.push_str(&format!(
            r#"<Relationship Id="rId{n}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{n}.xml"/>"#
        ));
    }
    (
        format!(
            r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>{sheet_entries}</sheets></workbook>"#
        ),
        format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rel_entries}</Relationships>"#
        ),
    )
}

#[test]
fn xlsx_hostile_hyperlink_range_and_row_number_return_quickly_without_overflow() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("hostile.xlsx");
    let workbook = br#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Hostile" sheetId="1" id="256" r:id="rId1"/></sheets></workbook>"#;
    let wb_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#;
    // `ZZ` is column 702 (> MAX_XLSX_COLUMNS=256) and the row bound is u64::MAX. The old
    // nested loop spun forever because the inner loop was empty. `row r=u64::MAX` used to
    // overflow `prev_row_num + 1` on the following unnumbered row.
    let sheet = br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
        <sheetData>
            <row r="1"><c r="A1" t="str"><v>LinkCellSafe</v></c></row>
            <row r="18446744073709551615"><c r="A18446744073709551615" t="str"><v>FarRowLeak</v></c></row>
            <row><c r="A2" t="str"><v>AfterOverflow</v></c></row>
        </sheetData>
        <hyperlinks>
            <hyperlink ref="ZZ1:ZZ18446744073709551615" r:id="h1"/>
            <hyperlink ref="A1:A18446744073709551615" r:id="h1"/>
        </hyperlinks>
    </worksheet>"#;
    let sheet_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="h1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/qa-link" TargetMode="External"/></Relationships>"#;
    write_zip(
        &path,
        &[
            ("xl/workbook.xml", workbook),
            ("xl/_rels/workbook.xml.rels", wb_rels),
            ("xl/worksheets/sheet1.xml", sheet),
            ("xl/worksheets/_rels/sheet1.xml.rels", sheet_rels),
        ],
    );

    let started = Instant::now();
    let doc = parse_xlsx_file(&path, None).expect("hostile workbook still parses");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "hostile hyperlink range took {:?}",
        started.elapsed()
    );
    assert!(doc.html.contains("LinkCellSafe"), "html: {}", doc.html);
    assert!(doc.html.contains("href=\"https://example.com/qa-link\""));
    assert!(
        !doc.html.contains("FarRowLeak"),
        "row beyond Excel limit must be dropped"
    );

    // Search path uses the same bounds and must also return quickly.
    let started = Instant::now();
    let resp = search_in_workspace(temp.path(), "LinkCellSafe", 10);
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(resp.total_hits >= 1, "resp: {resp:?}");
}

#[test]
fn xlsx_shared_string_amplification_is_capped_per_cell_and_globally() {
    let temp = TempDir::new().unwrap();
    let (wb, wb_rels) = xlsx_workbook(&[("Amp", "sheet1.xml")]);

    // (a) Per-cell cap: a 200 KB shared string referenced 16 times must not materialise 3.2 MB.
    let huge = "A".repeat(200_000);
    let shared = format!(
        r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><si><t>{huge}</t></si></sst>"#
    );
    let mut rows = String::new();
    for r in 1..=8 {
        rows.push_str(&format!(
            r#"<row r="{r}"><c r="A{r}" t="s"><v>0</v></c><c r="B{r}" t="s"><v>0</v></c></row>"#
        ));
    }
    let sheet = format!(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{rows}</sheetData></worksheet>"#
    );
    let path = temp.path().join("amp.xlsx");
    write_zip(
        &path,
        &[
            ("xl/workbook.xml", wb.as_bytes()),
            ("xl/_rels/workbook.xml.rels", wb_rels.as_bytes()),
            ("xl/sharedStrings.xml", shared.as_bytes()),
            ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
        ],
    );
    let started = Instant::now();
    let doc = parse_xlsx_file(&path, None).expect("amplified workbook parses");
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(
        doc.html.len() < 2 * 1024 * 1024,
        "html len {} (expected per-cell 32 KiB cap to keep it small)",
        doc.html.len()
    );
    assert!(doc.html.contains(&"A".repeat(32 * 1024)));
    assert!(!doc.html.contains(&"A".repeat(32 * 1024 + 1)));

    // (b) Global cap: 1200 cells x 40 KB shared string would be 48 MB logically; the 32 MiB
    // total-text budget must stop it and still terminate quickly.
    let temp2 = TempDir::new().unwrap();
    let (wb2, wb_rels2) = xlsx_workbook(&[("Amp2", "sheet1.xml")]);
    let shared2 = format!(
        r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><si><t>{}</t></si></sst>"#,
        "B".repeat(40_000)
    );
    let mut rows2 = String::new();
    for r in 1..=30 {
        rows2.push_str(&format!(r#"<row r="{r}">"#));
        for c in 0..40 {
            let mut n = c;
            let mut label = String::new();
            loop {
                label.insert(0, (b'A' + (n % 26) as u8) as char);
                if n < 26 {
                    break;
                }
                n = n / 26 - 1;
            }
            rows2.push_str(&format!(r#"<c r="{label}{r}" t="s"><v>0</v></c>"#));
        }
        rows2.push_str("</row>");
    }
    let sheet2 = format!(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{rows2}</sheetData></worksheet>"#
    );
    let path2 = temp2.path().join("amp-global.xlsx");
    write_zip(
        &path2,
        &[
            ("xl/workbook.xml", wb2.as_bytes()),
            ("xl/_rels/workbook.xml.rels", wb_rels2.as_bytes()),
            ("xl/sharedStrings.xml", shared2.as_bytes()),
            ("xl/worksheets/sheet1.xml", sheet2.as_bytes()),
        ],
    );
    let started = Instant::now();
    let doc2 = parse_xlsx_file(&path2, None).expect("globally amplified workbook parses");
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "took {:?}",
        started.elapsed()
    );
    assert!(
        doc2.stats.chars <= 32 * 1024 * 1024,
        "rendered chars {} exceed global text budget",
        doc2.stats.chars
    );
    assert!(
        doc2.html.contains("文本内容超过安全上限已截断"),
        "global truncation notice expected"
    );
    assert!(doc2.html.len() < 40 * 1024 * 1024);
}

#[test]
fn xlsx_synthetic_header_sourcepos_and_horizontal_merge_align_with_search() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("headers.xlsx");
    let workbook = br#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>
        <sheet name="Merged" sheetId="1" id="256" r:id="rId1"/>
        <sheet name="Promoted" sheetId="2" id="257" r:id="rId2"/>
    </sheets></workbook>"#;
    let wb_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
        <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
        <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>
    </Relationships>"#;
    // Sheet 1: horizontal-only merge A1:C1 (no vertical span -> synthetic column header).
    let sheet1 = br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
        <row r="1"><c r="A1" t="str"><v>MergedHead</v></c></row>
        <row r="2"><c r="A2" t="str"><v>row2a</v></c><c r="B2" t="str"><v>row2b</v></c></row>
    </sheetData><mergeCells><mergeCell ref="A1:C1"/></mergeCells></worksheet>"#;
    // Sheet 2: two plain rows -> first row promoted to a real header on search line 1.
    let sheet2 = br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
        <row r="1"><c r="A1" t="str"><v>H1</v></c><c r="B1" t="str"><v>H2</v></c></row>
        <row r="2"><c r="A2" t="str"><v>PromotedMarkerZ</v></c><c r="B2" t="str"><v>D2</v></c></row>
    </sheetData></worksheet>"#;
    write_zip(
        &path,
        &[
            ("xl/workbook.xml", workbook),
            ("xl/_rels/workbook.xml.rels", wb_rels),
            ("xl/worksheets/sheet1.xml", sheet1),
            ("xl/worksheets/sheet2.xml", sheet2),
        ],
    );

    let doc0 = parse_xlsx_file(&path, Some(0)).expect("merged sheet parses");
    assert!(
        doc0.html.contains("colspan=\"3\" data-col-span=\"3\""),
        "horizontal merge must count toward col_count: {}",
        doc0.html
    );
    assert!(
        doc0.html.contains("<thead><tr data-sourcepos=\"0:1-0:1\">"),
        "synthetic column header must not share sourcepos 1:1 with the first data row: {}",
        doc0.html
    );
    assert!(doc0
        .html
        .contains("<tr data-sourcepos=\"1:1-1:1\" data-row-index=\"0\">"));

    // Search hit for the first data row on the merged sheet reports line 1; the rendered row
    // that owns line 1 is the data row, not the synthetic header.
    let resp = search_in_workspace(temp.path(), "PromotedMarkerZ", 10);
    let hit = resp
        .groups
        .iter()
        .flat_map(|g| g.hits.iter())
        .find(|h| h.section_index == Some(1) && h.format == DocumentFormat::Xlsx)
        .unwrap_or_else(|| panic!("promoted sheet hit missing: {resp:?}"));
    assert_eq!(
        hit.line, 2,
        "promoted header occupies line 1, data row is line 2"
    );
    let doc1 = parse_xlsx_file(&path, Some(1)).expect("promoted sheet parses");
    assert!(doc1.html.contains("<thead><tr data-sourcepos=\"1:1-1:1\">"));
    assert!(
        doc1.html
            .contains("<tr data-sourcepos=\"2:1-2:1\" data-row-index=\"0\">"),
        "search line 2 must match rendered data row: {}",
        doc1.html
    );
    assert!(!doc1.html.contains("<thead><tr data-sourcepos=\"0:1-0:1\">"));
}

// ---------------------------------------------------------------------------
// PPTX: #6 slide order via r:id, #24 search line vs rendered sourcepos,
//       #29 rowSpan table, #37 AlternateContent + AVIF
// ---------------------------------------------------------------------------

fn pptx_slide(title: &str, extra_body: &str) -> String {
    format!(
        r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree>
        <p:sp><p:nvSpPr><p:cNvPr id="1" name="Title"/><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>{title}</a:t></a:r></a:p></p:txBody></p:sp>
        {extra_body}
        </p:spTree></p:cSld></p:sld>"#
    )
}

fn pptx_body_sp(text: &str) -> String {
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="Body"/><p:nvPr><p:ph type="body"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>"#
    )
}

#[test]
fn pptx_slide_order_and_search_lines_match_rendered_sourcepos() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("deck.pptx");

    // 22 slides -> two paginated sections (20 + 2). The first presentation entry points at
    // slide2.xml while its numeric id (256) is lower than the second entry (257) pointing at
    // slide1.xml: numeric-id ordering would swap them.
    let mut pres = String::from(
        r#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst>"#,
    );
    let mut rels = String::from(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    // Presentation position 1 -> rId2 -> slides/slide2.xml ("SlideTitle01" lives there).
    pres.push_str(r#"<p:sldId id="256" r:id="rId2"/>"#);
    pres.push_str(r#"<p:sldId id="257" r:id="rId1"/>"#);
    for i in 3..=22 {
        pres.push_str(&format!(r#"<p:sldId id="{}" r:id="rId{i}"/>"#, 255 + i));
    }
    rels.push_str(r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>"#);
    rels.push_str(r#"<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide2.xml"/>"#);
    for i in 1..=22 {
        // File i holds the content for presentation position `pos`: file 2 -> pos 1, file 1 -> pos 2.
        let pos = if i == 1 {
            2
        } else if i == 2 {
            1
        } else {
            i
        };
        let slide = pptx_slide(
            &format!("SlideTitle{pos:02}"),
            &pptx_body_sp(&format!("BodyLine{pos:02}")),
        );
        entries.push((format!("ppt/slides/slide{i}.xml"), slide.into_bytes()));
        if i >= 3 {
            rels.push_str(&format!(
                r#"<Relationship Id="rId{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide{i}.xml"/>"#
            ));
        }
    }
    pres.push_str("</p:sldIdLst></p:presentation>");
    rels.push_str("</Relationships>");
    entries.push(("ppt/presentation.xml".to_string(), pres.into_bytes()));
    entries.push((
        "ppt/_rels/presentation.xml.rels".to_string(),
        rels.into_bytes(),
    ));
    let refs: Vec<(&str, &[u8])> = entries
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    write_zip(&path, &refs);

    let doc0 = parse_pptx_file(&path, Some(0), None).expect("section 0 parses");
    let doc1 = parse_pptx_file(&path, Some(1), None).expect("section 1 parses");

    // #6: presentation order wins over numeric ids and file names.
    assert_eq!(doc0.toc[0].title, "1. SlideTitle01");
    assert_eq!(doc0.toc[1].title, "2. SlideTitle02");
    let first = doc0
        .html
        .find("SlideTitle01")
        .expect("SlideTitle01 rendered");
    let second = doc0
        .html
        .find("SlideTitle02")
        .expect("SlideTitle02 rendered");
    assert!(
        first < second,
        "slide order wrong: {}",
        &doc0.html[..doc0.html.len().min(2000)]
    );
    // Section 0 only renders slides 1-20; section 1 only renders slides 21-22.
    assert!(
        doc0.html.contains("SlideTitle20"),
        "slide 20 belongs to section 0"
    );
    assert!(
        !doc0.html.contains("SlideTitle21"),
        "slide 21 must not render in section 0"
    );
    assert!(
        !doc1.html.contains("SlideTitle01"),
        "slide 1 must not render in section 1"
    );
    assert!(
        doc1.html.contains("SLIDE 21 / 22"),
        "section 1 starts at slide 21"
    );
    assert!(doc1.html.contains("data-sourcepos=\"1:1-1:1\""));
    assert!(doc1.html.contains("data-sourcepos=\"2:1-2:1\""));

    // #24: every search hit line (within its section) must equal the rendered data-sourcepos
    // line of the same slide.
    let resp = search_in_workspace(temp.path(), "BodyLine", 50);
    let hits: Vec<_> = resp
        .groups
        .iter()
        .flat_map(|g| g.hits.iter())
        .filter(|h| h.format == DocumentFormat::Pptx)
        .collect();
    assert_eq!(hits.len(), 22, "expected one hit per slide: {resp:?}");
    for i in 1..=22usize {
        let expected_line = (i - 1) % 20 + 1;
        let expected_section = (i - 1) / 20;
        let marker = format!("BodyLine{i:02}");
        let hit = hits
            .iter()
            .find(|h| h.snippet_match == marker || h.snippet.contains(&marker))
            .unwrap_or_else(|| panic!("hit for {marker} missing: {resp:?}"));
        assert_eq!(
            hit.section_index,
            Some(expected_section),
            "section for {marker}: {hit:?}"
        );
        assert_eq!(hit.line, expected_line, "search line for {marker}: {hit:?}");

        let html = if expected_section == 0 {
            &doc0.html
        } else {
            &doc1.html
        };
        let slide_marker = format!("id=\"pptx-slide-{i}\"");
        let pos = html
            .find(&slide_marker)
            .unwrap_or_else(|| panic!("slide {i} missing from rendered html"));
        let tag_end = html[pos..].find('>').unwrap();
        let tag = &html[pos..pos + tag_end];
        assert!(
            tag.contains(&format!(
                "data-sourcepos=\"{expected_line}:1-{expected_line}:1\""
            )),
            "rendered slide {i} tag {tag} does not match search line {expected_line}"
        );
    }
}

#[test]
fn pptx_first_row_rowspan_table_stays_in_one_tbody() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("rowspan.pptx");
    let pres = br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst></p:presentation>"#;
    let pres_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#;
    let slide = r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree>
        <p:graphicFrame><a:graphic><a:graphicData><a:tbl>
            <a:tblPr firstRow="1"/>
            <a:tr>
                <a:tc rowSpan="2"><a:txBody><a:p><a:r><a:t>GroupLeft</a:t></a:r></a:p></a:txBody></a:tc>
                <a:tc><a:txBody><a:p><a:r><a:t>HeadB</a:t></a:r></a:p></a:txBody></a:tc>
            </a:tr>
            <a:tr>
                <a:tc><a:txBody><a:p><a:r><a:t>Row2B</a:t></a:r></a:p></a:txBody></a:tc>
            </a:tr>
            <a:tr>
                <a:tc><a:txBody><a:p><a:r><a:t>Row3A</a:t></a:r></a:p></a:txBody></a:tc>
                <a:tc><a:txBody><a:p><a:r><a:t>Row3B</a:t></a:r></a:p></a:txBody></a:tc>
            </a:tr>
        </a:tbl></a:graphicData></a:graphic></p:graphicFrame>
    </p:spTree></p:cSld></p:sld>"#;
    write_zip(
        &path,
        &[
            ("ppt/presentation.xml", pres),
            ("ppt/_rels/presentation.xml.rels", pres_rels),
            ("ppt/slides/slide1.xml", slide.as_bytes()),
        ],
    );
    let doc = parse_pptx_file(&path, None, None).expect("rowspan table parses");
    assert!(
        !doc.html.contains("<thead>"),
        "rowspan>1 in the first row must not cross thead/tbody: {}",
        doc.html
    );
    assert!(doc.html.contains("<td rowspan=\"2\">GroupLeft</td>"));
    assert!(doc.html.contains("<td>HeadB</td>"));
    assert!(doc.html.contains("<td>Row2B</td>"));
    assert!(doc.html.contains("<td>Row3A</td>"));
}

#[test]
fn pptx_alternate_content_is_not_duplicated_and_avif_cover_checks_ftyp() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("alt.pptx");
    let pres = br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst></p:presentation>"#;
    let pres_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#;
    let slide = r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><p:cSld><p:spTree>
        <mc:AlternateContent>
            <mc:Choice Requires="p14">
                <p:graphicFrame><a:graphic><a:graphicData><dgm:relIds r:dm="d1"/></a:graphicData></a:graphic></p:graphicFrame>
            </mc:Choice>
            <mc:Fallback>
                <p:sp><p:nvSpPr><p:cNvPr id="9" name="FallbackShape"/><p:nvPr/></p:nvSpPr><p:txBody><a:p><a:r><a:t>FallbackOnlyText</a:t></a:r></a:p></p:txBody></p:sp>
            </mc:Fallback>
        </mc:AlternateContent>
        <mc:AlternateContent>
            <mc:Choice Requires="p14">
                <p:pic><p:nvPicPr><p:cNvPr id="10" name="AltPic" descr="ChoiceAltText"/></p:nvPicPr><p:blipFill><a:blip r:embed="img1"/></p:blipFill></p:pic>
            </mc:Choice>
            <mc:Fallback>
                <p:sp><p:nvSpPr><p:cNvPr id="11" name="FallbackPic"/><p:nvPr/></p:nvSpPr><p:txBody><a:p><a:r><a:t>FallbackPicText</a:t></a:r></a:p></p:txBody></p:sp>
            </mc:Fallback>
        </mc:AlternateContent>
    </p:spTree></p:cSld></p:sld>"#;
    let slide_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
        <Relationship Id="d1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/diagramData" Target="../diagrams/data1.xml"/>
        <Relationship Id="img1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/pic.png"/>
    </Relationships>"#;
    let diagram = br#"<dgm:dataModel xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:p><a:r><a:t>SmartArtOnceQa</a:t></a:r></a:p></dgm:dataModel>"#;
    write_zip(
        &path,
        &[
            ("ppt/presentation.xml", pres),
            ("ppt/_rels/presentation.xml.rels", pres_rels),
            ("ppt/slides/slide1.xml", slide.as_bytes()),
            ("ppt/slides/_rels/slide1.xml.rels", slide_rels),
            ("ppt/diagrams/data1.xml", diagram),
            ("ppt/media/pic.png", b"\x89PNG\r\n\x1a\nQA"),
        ],
    );
    let doc = parse_pptx_file(&path, None, Some(temp.path())).expect("alt deck parses");
    assert_eq!(
        doc.html.matches("SmartArtOnceQa").count(),
        1,
        "SmartArt duplicated"
    );
    assert!(
        !doc.html.contains("FallbackOnlyText"),
        "fallback rendered twice"
    );
    assert!(
        !doc.html.contains("FallbackPicText"),
        "fallback picture rendered twice"
    );
    assert!(
        doc.html.contains("ChoiceAltText"),
        "choice alt text missing"
    );

    let resp = search_in_workspace(temp.path(), "SmartArtOnceQa", 20);
    let hit = resp
        .groups
        .iter()
        .flat_map(|g| g.hits.iter())
        .find(|h| h.format == DocumentFormat::Pptx)
        .unwrap_or_else(|| panic!("SmartArt search text missing: {resp:?}"));
    let _ = hit;
    let resp_fallback = search_in_workspace(temp.path(), "FallbackOnlyText", 20);
    assert_eq!(
        resp_fallback.total_hits, 0,
        "Fallback text must not be indexed when Choice rendered"
    );

    // #37: fake AVIF cover (wrong ftyp) is rejected; a real ftyp avif box is accepted.
    let fake = temp.path().join("fake-cover.pptx");
    write_zip(
        &fake,
        &[("ppt/media/cover.avif", b"not-an-avif-image-payload-at-all")],
    );
    let fake = reader_core::canonical_display_path(&fake);
    assert!(
        reader_core::extract_pptx_cover_image(&fake, 4096)
            .unwrap()
            .is_none(),
        "fake AVIF cover must be rejected"
    );
    let mut avif = Vec::new();
    avif.extend_from_slice(&24u32.to_be_bytes());
    avif.extend_from_slice(b"ftyp");
    avif.extend_from_slice(b"avif");
    avif.extend_from_slice(&0u32.to_be_bytes());
    avif.extend_from_slice(b"mif1avif");
    let real = temp.path().join("real-cover.pptx");
    write_zip(&real, &[("ppt/media/cover.avif", avif.as_slice())]);
    let real = reader_core::canonical_display_path(&real);
    let cover = reader_core::extract_pptx_cover_image(&real, 4096)
        .unwrap()
        .expect("valid AVIF cover accepted");
    assert_eq!(cover.mime_type, "image/avif");
}

// ---------------------------------------------------------------------------
// Dictionary: #5 UTF-8 inflection panic, #28 HTML stripping, #12 core cache key
// ---------------------------------------------------------------------------

#[test]
fn dictionary_multibyte_queries_never_panic_and_inflections_still_work() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("mixed.tsv");
    fs::write(
        &path,
        "盛\tshèng\n感\tgǎn\nrun\tv. 跑\nbox\tn. 盒子\ncities\tcity plural\n",
    )
    .unwrap();
    let dict = load_local_dictionary(&path).expect("TSV dictionary loads");

    // These used to slice `&base[..base.len()-1]` in the middle of a CJK/emoji code point.
    for query in [
        "盛ed", "盛ing", "盛s", "感es", "感ed", "😀ing", "a盛ed", "盛er", "盛est", "盛ied", "盛ies",
    ] {
        let res = dict.lookup(query);
        assert_eq!(res.query, query, "query echo for {query}");
    }
    assert!(dict.lookup("盛ed").entries.is_empty());
    // Genuine English inflections still resolve.
    assert_eq!(dict.lookup("running").entries.len(), 1, "running -> run");
    assert_eq!(dict.lookup("run").entries.len(), 1);
    // "boxes" is not a dictionary key; the -es rule must find "box".
    assert_eq!(dict.lookup("boxes").entries.len(), 1, "boxes -> box");
    assert_eq!(dict.lookup("boxes").entries[0].word, "box");
    assert_eq!(
        dict.lookup("cities").entries.len(),
        1,
        "literal entry still found"
    );
}

fn write_stardict(dir: &Path, stem: &str, word: &str, definition: &str) -> PathBuf {
    let entry = definition.as_bytes();
    let mut idx = Vec::new();
    idx.extend_from_slice(word.as_bytes());
    idx.push(0);
    idx.extend_from_slice(&0u32.to_be_bytes());
    idx.extend_from_slice(&(entry.len() as u32).to_be_bytes());
    let ifo = format!(
        "StarDict's dict ifo file\nversion=2.4.2\nwordcount=1\nidxfilesize={}\nbookname=QA Mini\nsametypesequence=h\n",
        idx.len()
    );
    let ifo_path = dir.join(format!("{stem}.ifo"));
    fs::write(&ifo_path, ifo).unwrap();
    fs::write(dir.join(format!("{stem}.idx")), &idx).unwrap();
    fs::write(dir.join(format!("{stem}.dict")), entry).unwrap();
    ifo_path
}

#[test]
fn dictionary_stardict_companion_cache_key_html_stripping_and_query_revalidation() {
    let temp = TempDir::new().unwrap();
    let ifo = write_stardict(
        temp.path(),
        "mini",
        "clean",
        "<script>alert('leak-me')</script><style>.qa{color:red}</style><b>safe &amp; sound</b> tail <",
    );

    // #12 core: cache key covers .ifo + .idx + .dict, with validated stamps.
    let key = reader_core::dictionary::dictionary_cache_key(&ifo).expect("cache key");
    assert_eq!(
        key.sources.len(),
        3,
        "ifo + idx + dict stamps: {:?}",
        key.sources
    );
    let names: Vec<String> = key
        .sources
        .iter()
        .map(|s| {
            s.canonical_path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(names, vec!["mini.ifo", "mini.idx", "mini.dict"]);
    for stamp in &key.sources {
        assert_eq!(
            stamp.size_bytes,
            fs::metadata(&stamp.canonical_path).unwrap().len()
        );
    }

    // #28: script/style bodies are stripped and the unterminated `<` is preserved.
    let dict = load_local_dictionary(&ifo).expect("StarDict loads");
    dict.revalidate_sources().expect("fresh sources validate");
    let hit = dict.lookup("clean");
    assert_eq!(hit.entries.len(), 1, "entries: {:?}", hit.entries);
    let def = &hit.entries[0].definition;
    assert!(def.contains("safe & sound"), "definition: {def:?}");
    assert!(
        def.contains("tail <"),
        "unterminated markup must be kept: {def:?}"
    );
    assert!(!def.contains("leak-me"), "script body leaked: {def:?}");
    assert!(!def.contains("color:red"), "style body leaked: {def:?}");

    // #12 core: modifying a companion invalidates the key, makes revalidation fail, and the
    // next StarDict lookup refuses to serve bytes from the changed payload.
    let dict_path = temp.path().join("mini.dict");
    let original_dict = fs::read(&dict_path).unwrap();
    fs::write(&dict_path, b"<b>clean</b> but changed and longer").unwrap();
    let key_after = reader_core::dictionary::dictionary_cache_key(&ifo).unwrap();
    assert_ne!(key, key_after, "changing .dict must change the cache key");
    assert!(
        dict.revalidate_sources().is_err(),
        "stale handle must fail revalidation"
    );
    assert!(
        dict.lookup("clean").entries.is_empty(),
        "query-time path must not serve bytes from a changed .dict without revalidating"
    );

    // idx change alone also invalidates.
    fs::write(&dict_path, &original_dict).unwrap();
    let dict2 = load_local_dictionary(&ifo).unwrap();
    dict2.revalidate_sources().unwrap();
    let idx_path = temp.path().join("mini.idx");
    let original_idx = fs::read(&idx_path).unwrap();
    let mut tampered_idx = original_idx.clone();
    tampered_idx.extend_from_slice(b"zzzz\0\0\0\0\0\0\0\0");
    fs::write(&idx_path, &tampered_idx).unwrap();
    assert!(
        dict2.revalidate_sources().is_err(),
        "idx change must be detected"
    );
    fs::write(&idx_path, &original_idx).unwrap();
}

// ---------------------------------------------------------------------------
// Plaintext: #8 quadratic URL punctuation, #26 LOG level / URL false positives
// ---------------------------------------------------------------------------

#[test]
fn plaintext_long_bracket_url_is_linear_and_keeps_link() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("long.txt");
    let mut line = String::from("see https://example.com/");
    line.push_str(&")".repeat(200_000));
    line.push_str(" tail-marker\n");
    let doc_bytes = line.into_bytes();

    let started = Instant::now();
    let doc = parse_plain_text_bytes(&doc_bytes, Some(&path), None);
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(10),
        "200KB trailing brackets took {elapsed:?}"
    );
    assert!(
        doc.html
            .contains("<a href=\"https://example.com/\">https://example.com/</a>"),
        "base link should survive trailing brackets"
    );
    assert!(doc.html.contains("tail-marker"));

    // Other pathological shapes: nested opens and many balanced-looking trailing brackets.
    let mut nested = String::from("(https://example.com/a(b)c)");
    nested.push_str(&"]".repeat(50_000));
    nested.push_str(" end-marker\n");
    let started = Instant::now();
    let doc2 = parse_plain_text_bytes(nested.as_bytes(), Some(&path), None);
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(doc2
        .html
        .contains("<a href=\"https://example.com/a(b)c\">https://example.com/a(b)c</a>"));

    // URLs above the 4096 byte cap must not be linkified.
    let overlong = format!("https://example.com/{}\n", "a".repeat(5000));
    let doc3 = parse_plain_text_bytes(overlong.as_bytes(), Some(&path), None);
    assert!(
        !doc3.html.contains("<a href="),
        "overlong URL must stay plain text"
    );
}

#[test]
fn log_level_detection_ignores_io_prefix_and_url_path_tokens_while_keeping_links() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("qa.log");
    let log = concat!(
        "2026-12-23 I/O error while reading [ERROR] disk\n",
        "2026-12-23 I/O [WARN] slow storage\n",
        "I/O: retry scheduled\n",
        "W/O any issues at all\n",
        "GET https://example.com/error/500 ok\n",
        "GET /api/error/500 done\n",
        "open C:\\logs\\warn\\app.log ok\n",
        "2026-12-23 [ERROR] GET https://example.com/error/500 failed\n",
        "2026-12-23 [INFO] fetch https://example.com/info/warn/debug ok\n",
        "12-23 08:00:00.123 E/AndroidRuntime(1234): crash\n",
        "I/ActivityManager: start proc\n",
    );
    let doc = parse_plain_text_bytes(log.as_bytes(), Some(&path), None);
    let html = &doc.html;

    // #26: the I/O line with a real [ERROR] token must be an error, not info.
    assert!(
        html.contains("data-log-level=\"error\" data-sourcepos=\"1:1-1:1\""),
        "line 1 should be error: {html}"
    );
    assert!(!html.contains("data-log-level=\"info\" data-sourcepos=\"1:1-1:1\""));
    assert!(
        html.contains("data-log-level=\"warn\" data-sourcepos=\"2:1-2:1\""),
        "line 2 warn"
    );
    // Plain prose I/O: / W/O are not severities.
    assert!(!html.contains("data-log-level=\"info\" data-sourcepos=\"3:1-3:1\""));
    assert!(!html.contains("data-log-level=\"warn\" data-sourcepos=\"3:1-3:1\""));
    assert!(!html.contains("data-log-level=\"warn\" data-sourcepos=\"4:1-4:1\""));
    // Tokens inside URLs / path segments must not classify the line.
    assert!(
        !html.contains("data-log-level=\"info\" data-sourcepos=\"5:1-5:1\""),
        "URL /error/ line"
    );
    assert!(!html.contains("data-log-level=\"error\" data-sourcepos=\"5:1-5:1\""));
    assert!(
        !html.contains("data-log-level=\"error\" data-sourcepos=\"6:1-6:1\""),
        "path /error/ line"
    );
    assert!(
        !html.contains("data-log-level=\"warn\" data-sourcepos=\"7:1-7:1\""),
        "Windows path line"
    );
    // Real uppercase tokens still classify; URLs containing severity words stay intact.
    assert!(html.contains("data-log-level=\"error\" data-sourcepos=\"8:1-8:1\""));
    assert!(html.contains("data-log-level=\"info\" data-sourcepos=\"9:1-9:1\""));
    assert!(html.contains("data-log-level=\"error\" data-sourcepos=\"10:1-10:1\""));
    assert!(html.contains("data-log-level=\"info\" data-sourcepos=\"11:1-11:1\""));

    for url in [
        "https://example.com/error/500",
        "https://example.com/info/warn/debug",
    ] {
        assert!(
            html.contains(&format!("<a href=\"{url}\">{url}</a>")),
            "URL {url} must stay a complete link: {html}"
        );
    }
    // Line 5 has only the URL; line 8's URL appears after the badge.
    assert!(html.contains(
        "data-log-level=\"error\" data-sourcepos=\"8:1-8:1\"><span class=\"reed-log-ln\" aria-hidden=\"true\">8</span><span class=\"reed-log-text\">2026-12-23 [<span class=\"reed-log-badge is-error\">ERROR</span>] GET <a href=\"https://example.com/error/500\">https://example.com/error/500</a> failed</span>"
    ), "line 8 html: {html}");
}

// ---------------------------------------------------------------------------
// PDF: #36 SOF validation + colour space mapping
// ---------------------------------------------------------------------------

fn build_test_jpeg(
    sof_marker: u8,
    width: u16,
    height: u16,
    components: u8,
    adobe_transform: Option<u8>,
) -> Vec<u8> {
    let mut jpeg = vec![0xFF, 0xD8];
    if let Some(transform) = adobe_transform {
        let mut payload = b"Adobe".to_vec();
        payload.extend_from_slice(&[0x00, 0x64, 0x00, 0x00, 0x00, 0x00, transform]);
        let seg_len = (payload.len() + 2) as u16;
        jpeg.extend_from_slice(&[0xFF, 0xEE]);
        jpeg.extend_from_slice(&seg_len.to_be_bytes());
        jpeg.extend_from_slice(&payload);
    }
    let mut sof = vec![0x08];
    sof.extend_from_slice(&height.to_be_bytes());
    sof.extend_from_slice(&width.to_be_bytes());
    sof.push(components);
    for c in 0..components {
        sof.extend_from_slice(&[c + 1, 0x11, 0x00]);
    }
    let seg_len = (sof.len() + 2) as u16;
    jpeg.extend_from_slice(&[0xFF, sof_marker]);
    jpeg.extend_from_slice(&seg_len.to_be_bytes());
    jpeg.extend_from_slice(&sof);
    jpeg.extend_from_slice(&[0xFF, 0xD9]);
    jpeg
}

fn pdf_page(jpeg: Vec<u8>) -> PdfRasterPage {
    PdfRasterPage {
        width_pt: 120.0,
        height_pt: 80.0,
        jpeg_bytes: jpeg,
    }
}

#[test]
fn pdf_jpeg_sof_validation_and_device_colour_spaces() {
    // Non-DCT SOF markers are rejected by both the public dimension probe and the PDF builder.
    for marker in [0xC3u8, 0xC5, 0xC6, 0xC7, 0xC9, 0xCA, 0xCB, 0xCD, 0xCE, 0xCF] {
        let bad = build_test_jpeg(marker, 2, 2, 3, None);
        assert!(
            parse_jpeg_dimensions(&bad).is_err(),
            "SOF 0xFF{marker:02X} must be rejected"
        );
        assert!(
            build_pdf_from_jpeg_pages(&[pdf_page(bad)]).is_err(),
            "SOF 0xFF{marker:02X} must not reach the PDF"
        );
    }
    // Unsupported component counts are rejected (Nf must be 1, 3, or 4).
    for nf in [0u8, 2, 5] {
        let bad = build_test_jpeg(0xC0, 2, 2, nf, None);
        assert!(
            parse_jpeg_dimensions(&bad).is_err(),
            "Nf={nf} must be rejected"
        );
        assert!(build_pdf_from_jpeg_pages(&[pdf_page(bad)]).is_err());
    }
    // A truncated SOF segment (length does not cover 8 + 3*Nf) is rejected.
    let mut truncated = build_test_jpeg(0xC0, 2, 2, 3, None);
    truncated[4] = 0;
    truncated[5] = 8;
    truncated.drain(6 + 8..6 + 17);
    assert!(parse_jpeg_dimensions(&truncated).is_err());
    assert!(build_pdf_from_jpeg_pages(&[pdf_page(truncated)]).is_err());

    // Grayscale SOF0 -> /DeviceGray, no /Decode.
    let gray = build_test_jpeg(0xC0, 4, 2, 1, None);
    assert_eq!(parse_jpeg_dimensions(&gray).unwrap(), (4, 2));
    let pdf = build_pdf_from_jpeg_pages(&[pdf_page(gray)]).unwrap();
    assert!(pdf.starts_with(b"%PDF-1.4\n"));
    let text = String::from_utf8_lossy(&pdf);
    assert!(
        text.contains("/ColorSpace /DeviceGray /BitsPerComponent 8"),
        "pdf: {text}"
    );
    assert!(!text.contains("/DeviceRGB"));
    assert!(!text.contains("/Decode"));

    // RGB SOF1 + SOF2 -> /DeviceRGB, no /Decode.
    for marker in [0xC1u8, 0xC2] {
        let rgb = build_test_jpeg(marker, 3, 2, 3, None);
        assert_eq!(parse_jpeg_dimensions(&rgb).unwrap(), (3, 2));
        let pdf = build_pdf_from_jpeg_pages(&[pdf_page(rgb)]).unwrap();
        let text = String::from_utf8_lossy(&pdf);
        assert!(
            text.contains("/ColorSpace /DeviceRGB /BitsPerComponent 8"),
            "pdf: {text}"
        );
        assert!(!text.contains("/Decode"));
        assert!(!text.contains("/DeviceCMYK"));
    }

    // Adobe CMYK (APP14 transform 0) -> /DeviceCMYK + inversion Decode array.
    let cmyk = build_test_jpeg(0xC0, 2, 2, 4, Some(0));
    let pdf = build_pdf_from_jpeg_pages(&[pdf_page(cmyk)]).unwrap();
    let text = String::from_utf8_lossy(&pdf);
    assert!(
        text.contains("/ColorSpace /DeviceCMYK /Decode [1 0 1 0 1 0 1 0] /BitsPerComponent 8"),
        "pdf: {text}"
    );
    assert!(!text.contains("/DeviceRGB"));
    assert!(!text.contains("/DeviceGray"));

    // Non-Adobe CMYK -> /DeviceCMYK without forced inversion.
    let raw_cmyk = build_test_jpeg(0xC1, 2, 2, 4, None);
    let pdf = build_pdf_from_jpeg_pages(&[pdf_page(raw_cmyk)]).unwrap();
    let text = String::from_utf8_lossy(&pdf);
    assert!(
        text.contains("/ColorSpace /DeviceCMYK /BitsPerComponent 8"),
        "pdf: {text}"
    );
    assert!(!text.contains("/Decode"));

    // Multiple pages keep per-page colour spaces (mixed grayscale + RGB + CMYK).
    let mixed = build_pdf_from_jpeg_pages(&[
        pdf_page(build_test_jpeg(0xC0, 2, 2, 1, None)),
        pdf_page(build_test_jpeg(0xC0, 2, 2, 3, None)),
        pdf_page(build_test_jpeg(0xC0, 2, 2, 4, Some(2))),
    ])
    .unwrap();
    let text = String::from_utf8_lossy(&mixed);
    assert!(text.contains("/ColorSpace /DeviceGray"));
    assert!(text.contains("/ColorSpace /DeviceRGB"));
    assert!(text.contains("/ColorSpace /DeviceCMYK /Decode [1 0 1 0 1 0 1 0]"));
    let pages = text.matches("/Type /Page ").count();
    assert_eq!(pages, 3, "three page objects expected: {text}");
}

// ---------------------------------------------------------------------------
// Backlinks: #9 linear scan, #21 cancellation/target checks, #23 BOM/inline ticks/case
// ---------------------------------------------------------------------------

#[test]
fn backlinks_pathological_single_lines_are_linear() {
    let temp = TempDir::new().unwrap();
    fs::write(temp.path().join("target.md"), "# Target\n").unwrap();
    let mut evil = String::new();
    evil.push_str(&"[a".repeat(100_000));
    evil.push('\n');
    evil.push_str(&"[a]".repeat(50_000));
    evil.push('\n');
    evil.push_str(&"[[b".repeat(40_000));
    evil.push('\n');
    evil.push_str(&"[x](<".repeat(40_000));
    evil.push('\n');
    evil.push_str("[[target]]\n");
    fs::write(temp.path().join("evil.md"), evil).unwrap();

    let started = Instant::now();
    let ws = make_workspace(temp.path());
    let resp = find_backlinks(&temp.path().join("target.md"), &ws).expect("scan finishes");
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(10),
        "backlink scan took {elapsed:?}"
    );
    assert_eq!(resp.items.len(), 1, "items: {:?}", resp.items);
    assert_eq!(resp.items[0].line, 5);
    assert_eq!(resp.items[0].source_file_name, "evil.md");
}

#[test]
fn backlinks_bom_inline_ticks_and_mixed_case_links() {
    let temp = TempDir::new().unwrap();
    fs::create_dir_all(temp.path().join("docs/notes/Deep/Sub")).unwrap();
    fs::create_dir_all(temp.path().join("docs/other")).unwrap();
    let target = temp.path().join("docs/notes/Deep/Sub/TargetNote.md");
    fs::write(&target, "# Mixed Target\n").unwrap();

    // #23: BOM before frontmatter/heading.
    fs::write(
        temp.path().join("docs/notes/bom.md"),
        "\u{feff}---\ntitle: Meta\nlink: [[TargetNote]]\n---\n# BOM Heading\n[[TargetNote]]\n",
    )
    .unwrap();
    // #23: inline triple-backtick spans are not fence openers.
    fs::write(
        temp.path().join("docs/notes/ticks.md"),
        concat!(
            "# Inline Tick\n",
            "```[[TargetNote]]``` still inline code\n",
            "```code``` and [[TargetNote]] after span\n",
            "```rust\n",
            "[[TargetNote]] inside fenced block is ignored\n",
            "```\n",
            "[[TargetNote]] after fence closes\n",
        ),
    )
    .unwrap();
    // #23: mixed-case relative wikilink + relative markdown link to the same file.
    fs::write(
        temp.path().join("docs/notes/WikiSrc.md"),
        "# Wiki Src\n[[deep/sub/targetnote]]\n",
    )
    .unwrap();
    fs::write(
        temp.path().join("docs/other/RelSrc.md"),
        "# Rel Src\n[x](../notes/DEEP/Sub/targetnote.MD)\n",
    )
    .unwrap();

    let ws = make_workspace(temp.path());
    let resp = find_backlinks(&target, &ws).expect("scan succeeds");
    let by_name = |name: &str| -> Vec<_> {
        resp.items
            .iter()
            .filter(|i| i.source_file_name == name)
            .collect()
    };
    let wiki_lower = by_name("WikiSrc.md");
    assert_eq!(
        wiki_lower.len(),
        1,
        "mixed-case wikilink backlink: {:?}",
        resp.items
    );
    assert_eq!(wiki_lower[0].line, 2);
    assert_eq!(wiki_lower[0].source_title, "Wiki Src");
    let rel = by_name("RelSrc.md");
    assert_eq!(
        rel.len(),
        1,
        "mixed-case relative backlink: {:?}",
        resp.items
    );
    assert_eq!(rel[0].line, 2);
    assert_eq!(rel[0].source_title, "Rel Src");
    // BOM: the frontmatter-looking `link: [[target]]` on line 3 is inside frontmatter and must
    // be skipped; only line 6 counts, and the title comes from the BOM-prefixed heading.
    let bom = by_name("bom.md");
    assert_eq!(bom.len(), 1, "BOM file backlinks: {:?}", resp.items);
    assert_eq!(bom[0].line, 6);
    assert_eq!(bom[0].source_title, "BOM Heading");
    // Inline ticks: lines 2 and 5 are code; only lines 3 and 7 count.
    let ticks = by_name("ticks.md");
    let lines: Vec<usize> = ticks.iter().map(|i| i.line).collect();
    assert_eq!(
        lines,
        vec![3, 7],
        "inline tick/fence handling: {:?}",
        resp.items
    );
    assert_eq!(ticks[0].source_title, "Inline Tick");
}

#[test]
fn backlinks_cancellable_and_target_validation() {
    let temp = TempDir::new().unwrap();
    fs::write(temp.path().join("target.md"), "# Target\n").unwrap();
    for i in 0..3 {
        let mut body = format!("# Source {i}\n");
        for j in 0..50 {
            body.push_str(&format!("line {j} [[target]]\n"));
        }
        fs::write(temp.path().join(format!("src-{i}.md")), body).unwrap();
    }
    let ws = make_workspace(temp.path());
    let target = temp.path().join("target.md");

    // #21: cancellation at entry returns Ok(None) and does not expose partial results.
    let cancelled = reader_core::backlinks::find_backlinks_cancellable(&target, &ws, &|| true)
        .expect("cancellation is not an error");
    assert!(cancelled.is_none());

    // Cancellation triggered during the scan also returns Ok(None).
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let mid = reader_core::backlinks::find_backlinks_cancellable(&target, &ws, &|| {
        calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= 3
    })
    .expect("cancellation is not an error");
    assert!(
        mid.is_none(),
        "mid-scan cancellation must not return partial hits"
    );
    assert!(calls.load(std::sync::atomic::Ordering::SeqCst) > 3);

    // Normal scan returns the hits.
    let full = find_backlinks(&target, &ws).unwrap();
    assert_eq!(
        full.items.len(),
        3 * reader_core::MAX_BACKLINKS_PER_FILE.min(50)
    );

    // Directory / missing / UNC targets fail closed.
    let dir_err = find_backlinks(temp.path(), &ws).unwrap_err();
    assert!(
        matches!(dir_err, CoreError::OutOfScope(_)),
        "directory target: {dir_err:?}"
    );
    let missing = find_backlinks(&temp.path().join("missing.md"), &ws).unwrap_err();
    assert!(
        matches!(missing, CoreError::NotFound(_)),
        "missing target: {missing:?}"
    );
    let unc = find_backlinks(Path::new(r"\\server\share\target.md"), &ws).unwrap_err();
    assert!(
        matches!(unc, CoreError::OutOfScope(_)),
        "UNC target: {unc:?}"
    );
}

// ---------------------------------------------------------------------------
// Workspace: #25 explicit max_bytes for container formats (#10 covered by unit tests
// because is_internal_protocol_url is pub(crate); we still exercise the public rewrite)
// ---------------------------------------------------------------------------

#[test]
fn workspace_explicit_max_bytes_applies_to_container_formats() {
    let temp = TempDir::new().unwrap();
    let root = temp.path().join("ws");
    fs::create_dir_all(&root).unwrap();
    let docx = root.join("mini.docx");
    let body = r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>QA DOCX Body</w:t></w:r></w:p></w:body></w:document>"#;
    write_zip(&docx, &[("word/document.xml", body.as_bytes())]);

    // Also a minimal XLSX and PPTX to prove every container path is gated up front.
    let (wb, wb_rels) = xlsx_workbook(&[("S", "sheet1.xml")]);
    let xlsx = root.join("mini.xlsx");
    write_zip(
        &xlsx,
        &[
            ("xl/workbook.xml", wb.as_bytes()),
            ("xl/_rels/workbook.xml.rels", wb_rels.as_bytes()),
            (
                "xl/worksheets/sheet1.xml",
                br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="str"><v>QA XLSX Body</v></c></row></sheetData></worksheet>"#,
            ),
        ],
    );
    let pres = br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst></p:presentation>"#;
    let pres_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#;
    let pptx = root.join("mini.pptx");
    write_zip(
        &pptx,
        &[
            ("ppt/presentation.xml", pres),
            ("ppt/_rels/presentation.xml.rels", pres_rels),
            (
                "ppt/slides/slide1.xml",
                pptx_slide("QA PPTX Title", "").as_bytes(),
            ),
        ],
    );

    let snap = open_target(&root).unwrap();
    let scope = WorkspaceScope::Folder {
        root: canonical_display_path(&root),
    };
    let dialect = reader_core::MarkdownDialect::default();
    let _ = snap;

    for (file, format, marker) in [
        (&docx, DocumentFormat::Docx, "QA DOCX Body"),
        (&xlsx, DocumentFormat::Xlsx, "QA XLSX Body"),
        (&pptx, DocumentFormat::Pptx, "QA PPTX Title"),
    ] {
        let size = fs::metadata(file).unwrap().len();
        let ok = read_document_in_scope_with_limit(file, &scope, &dialect, size)
            .unwrap_or_else(|e| panic!("{file:?} within limit must parse: {e:?}"));
        assert_eq!(ok.format, format);
        assert!(ok.html.contains(marker), "marker {marker} missing");

        let err = read_document_in_scope_with_limit(file, &scope, &dialect, size - 1)
            .expect_err("container larger than explicit max_bytes must be rejected before parsing");
        match err {
            CoreError::FileTooLarge {
                size_bytes,
                limit_bytes,
                ..
            } => {
                assert_eq!(size_bytes, size, "file {file:?}");
                assert_eq!(limit_bytes, size - 1, "file {file:?}");
            }
            other => panic!("expected FileTooLarge for {file:?}, got {other:?}"),
        }
    }

    // Containers smaller than the limit must still parse (no over-eager rejection).
    let small = root.join("tiny.txt");
    fs::write(&small, b"tiny plain text").unwrap();
    let tiny_ok = read_document_in_scope_with_limit(&small, &scope, &dialect, 64).unwrap();
    assert_eq!(tiny_ok.format, DocumentFormat::PlainText);
    let tiny_err = read_document_in_scope_with_limit(&small, &scope, &dialect, 4).unwrap_err();
    assert!(matches!(
        tiny_err,
        CoreError::FileTooLarge { limit_bytes: 4, .. }
    ));
}
