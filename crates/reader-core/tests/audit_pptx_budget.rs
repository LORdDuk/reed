//! Regression test for audit finding R-01.
//!
//! SmartArt diagram text is cached per diagram path and re-emitted for every slide that
//! references the same diagram. The cache used to bypass every budget: a small PPTX with one
//! large `ppt/diagrams/data1.xml` referenced by every slide could multiply the same rendered
//! `(items_html, items_plain)` into hundreds of MiB of output. Every reuse must be charged to
//! a hard total rendered-output budget instead.

use std::fs;
use std::io::Write;
use std::path::Path;

use reader_core::pptx::MAX_PPTX_TOTAL_OUTPUT_BYTES;
use reader_core::{
    open_target, parse_pptx_file, CoreError, SearchOptions, WorkspaceScope, WorkspaceSearchEngine,
};
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const DIAGRAM_TOKEN: &str = "AuditDiagramToken";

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

/// Build a deck where every slide references the same `ppt/diagrams/data1.xml`, whose text is
/// `diagram_text_bytes` long. The ZIP stays tiny (the diagram is stored once) while the
/// rendered output once grew with the slide count.
fn build_diagram_amplification_deck(path: &Path, slide_count: usize, diagram_text_bytes: usize) {
    let mut presentation = String::from(
        r#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst>"#,
    );
    let mut presentation_rels = String::from(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    let mut entries: Vec<(String, Vec<u8>)> = Vec::with_capacity(slide_count * 2 + 3);

    for i in 1..=slide_count {
        presentation.push_str(&format!("<p:sldId id=\"{}\" r:id=\"rId{i}\"/>", 255 + i));
        presentation_rels.push_str(&format!(
            r#"<Relationship Id="rId{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide{i}.xml"/>"#
        ));
        let slide = r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram"><p:cSld><p:spTree><p:graphicFrame><a:graphic><a:graphicData><dgm:relIds r:dm="d1"/></a:graphicData></a:graphic></p:graphicFrame></p:spTree></p:cSld></p:sld>"#;
        entries.push((
            format!("ppt/slides/slide{i}.xml"),
            slide.as_bytes().to_vec(),
        ));
        let slide_rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="d1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/diagramData" Target="../diagrams/data1.xml"/></Relationships>"#;
        entries.push((
            format!("ppt/slides/_rels/slide{i}.xml.rels"),
            slide_rels.as_bytes().to_vec(),
        ));
    }
    presentation.push_str("</p:sldIdLst></p:presentation>");
    presentation_rels.push_str("</Relationships>");
    entries.push((
        "ppt/presentation.xml".to_string(),
        presentation.into_bytes(),
    ));
    entries.push((
        "ppt/_rels/presentation.xml.rels".to_string(),
        presentation_rels.into_bytes(),
    ));

    let mut text = String::with_capacity(diagram_text_bytes + DIAGRAM_TOKEN.len());
    while text.len() < diagram_text_bytes {
        text.push_str(DIAGRAM_TOKEN);
        text.push(' ');
    }
    text.truncate(diagram_text_bytes);
    let diagram = format!(
        r#"<dgm:dataModel xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:p><a:r><a:t>{text}</a:t></a:r></a:p></dgm:dataModel>"#
    );
    entries.push(("ppt/diagrams/data1.xml".to_string(), diagram.into_bytes()));

    let refs: Vec<(&str, &[u8])> = entries
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    write_zip(path, &refs);
}

#[test]
fn same_diagram_referenced_by_500_slides_is_bounded_during_workspace_search() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("diagram-amplification.pptx");
    build_diagram_amplification_deck(&path, 500, 48 * 1024);

    // A single section (20 slides) is still legitimate output and must render.
    let doc = parse_pptx_file(&path, Some(0), None).expect("one normal section still parses");
    assert!(doc.html.contains(DIAGRAM_TOKEN));
    assert!(doc.html.len() <= MAX_PPTX_TOTAL_OUTPUT_BYTES);

    // Workspace search covers all 500 slides in one pass. Without the output budget the
    // shared diagram text was re-emitted 500 times (~50 MB here; the audit reproducer was
    // hundreds of MB). The pass must be rejected before that amplification can accumulate.
    let snapshot = open_target(temp.path()).expect("open workspace");
    let scope = WorkspaceScope::from_snapshot(&snapshot).expect("scope");
    let options = SearchOptions {
        query: DIAGRAM_TOKEN.to_string(),
        limit: 100,
        ..SearchOptions::default()
    };
    let response = WorkspaceSearchEngine::new()
        .search_workspaces(&[(scope, snapshot)], &options, || false)
        .expect("search handles the capped deck");
    assert!(
        response.groups.is_empty(),
        "amplified PPTX must be rejected by search"
    );
    assert_eq!(response.total_hits, 0);
    assert_eq!(response.searched_files, 0);
}

#[test]
fn single_section_diagram_amplification_returns_file_too_large() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("diagram-amplification.pptx");
    // 20 slides (one non-paginated section) each reuse a 1 MiB diagram.
    build_diagram_amplification_deck(&path, 20, 1024 * 1024);

    let err = parse_pptx_file(&path, None, None).expect_err("output budget must reject the deck");
    match err {
        CoreError::FileTooLarge {
            size_bytes,
            limit_bytes,
            ..
        } => {
            assert_eq!(limit_bytes, MAX_PPTX_TOTAL_OUTPUT_BYTES as u64);
            assert!(size_bytes > limit_bytes);
        }
        other => panic!("expected FileTooLarge, got {other:?}"),
    }
}

/// Build a paginated deck where only the non-active slides (from `title_slide_start`, 1-based)
/// carry huge titles. The active section stays tiny; the titles are read only while building
/// the TOC, which must still be charged to the rendered-output budget.
fn build_paginated_title_amplification_deck(
    path: &Path,
    slide_count: usize,
    title_slide_start: usize,
    title_bytes: usize,
) {
    let mut presentation = String::from(
        r#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst>"#,
    );
    let mut presentation_rels = String::from(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    let title = "T".repeat(title_bytes);
    let mut entries: Vec<(String, Vec<u8>)> = Vec::with_capacity(slide_count + 2);
    for i in 1..=slide_count {
        presentation.push_str(&format!("<p:sldId id=\"{}\" r:id=\"rId{i}\"/>", 255 + i));
        presentation_rels.push_str(&format!(
            r#"<Relationship Id="rId{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide{i}.xml"/>"#
        ));
        let slide = if i >= title_slide_start {
            format!(
                r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:nvSpPr><p:cNvPr id="1" name="Title"/><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>{title}</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#
            )
        } else {
            r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree/></p:cSld></p:sld>"#.to_string()
        };
        entries.push((format!("ppt/slides/slide{i}.xml"), slide.into_bytes()));
    }
    presentation.push_str("</p:sldIdLst></p:presentation>");
    presentation_rels.push_str("</Relationships>");
    entries.push((
        "ppt/presentation.xml".to_string(),
        presentation.into_bytes(),
    ));
    entries.push((
        "ppt/_rels/presentation.xml.rels".to_string(),
        presentation_rels.into_bytes(),
    ));
    let refs: Vec<(&str, &[u8])> = entries
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    write_zip(path, &refs);
}

#[test]
fn paginated_toc_titles_are_charged_to_output_budget() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("toc-title-amplification.pptx");
    // Slides 1–20 are the active section and stay tiny. Slides 21–24 are probed only for their
    // titles; 4 × 9 MiB exceeds the output budget even though the rendered slide HTML does not.
    build_paginated_title_amplification_deck(&path, 24, 21, 9 * 1024 * 1024);

    let err = parse_pptx_file(&path, Some(0), None)
        .expect_err("oversized probed TOC titles must be rejected");
    match err {
        CoreError::FileTooLarge {
            size_bytes,
            limit_bytes,
            ..
        } => {
            assert_eq!(limit_bytes, MAX_PPTX_TOTAL_OUTPUT_BYTES as u64);
            assert!(size_bytes > limit_bytes);
        }
        other => panic!("expected FileTooLarge, got {other:?}"),
    }
}
