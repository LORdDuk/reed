use super::*;

pub(super) fn ensure_active_exportable_document(state: &AppState) -> Result<PathBuf, String> {
    let session = state.session.lock().map_err(|e| e.to_string())?;
    let Some(doc_path) = session.active_document_path.clone() else {
        return Err("当前没有可导出的打开文档。".to_string());
    };
    if session.active_format == Some(DocumentFormat::Pdf) {
        return Err("PDF 文档本身不支持再次导出为 PDF。".to_string());
    }
    Ok(doc_path)
}

#[cfg(any(desktop, test))]
pub(super) fn sanitize_pdf_export_file_name(
    raw_title: Option<&str>,
    active_doc_path: Option<&Path>,
) -> String {
    let fallback_stem = active_doc_path
        .and_then(|p| p.file_stem())
        .and_then(|s| s.to_str())
        .unwrap_or("document");
    let raw_stem = raw_title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_stem);
    let without_ext = if raw_stem.len() > 4
        && raw_stem.as_bytes()[raw_stem.len() - 4..].eq_ignore_ascii_case(b".pdf")
    {
        &raw_stem[..raw_stem.len() - 4]
    } else {
        raw_stem
    };
    let cleaned: String = without_ext
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let truncated: String = cleaned.trim().chars().take(120).collect();
    let trimmed = truncated.trim_end_matches(['.', ' ']);
    let head = trimmed
        .split_once('.')
        .map(|(s, _)| s)
        .unwrap_or(trimmed)
        .trim_end_matches(['.', ' ']);
    let stem = if trimmed.is_empty() || head.is_empty() || is_windows_reserved_stem(head) {
        "document".to_string()
    } else {
        trimmed.to_string()
    };
    format!("{stem}.pdf")
}

fn map_pdf_export_validation_error(err: reader_core::CoreError) -> String {
    match err {
        reader_core::CoreError::OutOfScope(_) => {
            "不支持导出到网络路径、设备路径或包含符号链接的目录。".to_string()
        }
        reader_core::CoreError::InvalidPath(_) => {
            "导出文件名不合法，请使用 .pdf 扩展名且避免保留名称或覆盖符号链接。".to_string()
        }
        other => format!("导出路径校验失败：{other}"),
    }
}

#[tauri::command]
pub async fn pick_pdf_export_target(
    doc_title: Option<String>,
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
) -> Result<Option<u64>, String> {
    #[cfg(not(windows))]
    {
        let _ = (doc_title, window, app);
        return Err("当前平台暂不支持原生 PDF 导出。".to_string());
    }

    #[cfg(windows)]
    {
        use tauri_plugin_dialog::{DialogExt, FilePath};

        let (default_name, source_doc_path, session_epoch) = {
            let app_clone = app.clone();
            run_blocking(move || {
                let state = app_clone.state::<AppState>();
                if state.is_pdf_export_in_progress() {
                    return Err("正在导出 PDF，请等待当前导出完成。".to_string());
                }
                let active_path = ensure_active_exportable_document(&state)?;
                let epoch = state.current_session_epoch();
                let default_name = sanitize_pdf_export_file_name(
                    doc_title.as_deref(),
                    Some(active_path.as_path()),
                );
                Ok((default_name, active_path, epoch))
            })
            .await?
        };

        let dialog = app
            .dialog()
            .file()
            .set_title("导出为 PDF")
            .set_file_name(&default_name)
            .add_filter("PDF", &["pdf"])
            .set_parent(&window);

        let picked = run_blocking(move || Ok(dialog.blocking_save_file())).await?;
        let Some(picked_path) = picked else {
            app.state::<AppState>().clear_pending_pdf_export();
            return Ok(None);
        };

        let dest = match picked_path {
            FilePath::Path(p) => p,
            FilePath::Url(_) => {
                app.state::<AppState>().clear_pending_pdf_export();
                return Err("不支持导出到该目标位置。".to_string());
            }
        };

        run_blocking(move || {
            let state = app.state::<AppState>();
            let current_doc = ensure_active_exportable_document(&state).inspect_err(|_| {
                state.clear_pending_pdf_export();
            })?;
            if !paths_equal(&current_doc, &source_doc_path)
                || state.current_session_epoch() != session_epoch
            {
                state.clear_pending_pdf_export();
                return Err("当前打开的文档已变更，请重新选择导出位置。".to_string());
            }
            let safe_dest = reader_core::validate_pdf_export_path(&dest).map_err(|err| {
                state.clear_pending_pdf_export();
                map_pdf_export_validation_error(err)
            })?;
            let token = state.authorize_pdf_export(safe_dest, source_doc_path, session_epoch);
            Ok(Some(token))
        })
        .await
    }
}

#[tauri::command]
pub async fn export_authorized_pdf(
    token: u64,
    paper_size: PaperSize,
    orientation: PageOrientation,
    include_backgrounds: bool,
    window: tauri::WebviewWindow,
    app: AppHandle,
) -> Result<String, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        let guard = state
            .try_begin_pdf_export()
            .ok_or_else(|| "正在导出 PDF，请等待当前导出完成。".to_string())?;
        let authorized = state
            .take_authorized_pdf_export(token)
            .ok_or_else(|| "PDF 导出授权已失效，请重新选择保存位置。".to_string())?;
        if authorized.session_epoch != state.current_session_epoch() {
            return Err("会话状态已刷新，请重新选择 PDF 保存位置。".to_string());
        }
        let current_doc = ensure_active_exportable_document(&state)?;
        if !paths_equal(&current_doc, &authorized.source_doc_path) {
            return Err("当前文档已切换，已取消导出以免写入错误文件。".to_string());
        }

        let display_dest = normalize_display_path(&authorized.dest_path);
        let options = PdfExportOptions {
            output_path: display_dest.clone(),
            paper_size,
            orientation,
            include_backgrounds,
            margin_top_in: 0.55,
            margin_bottom_in: 0.55,
            margin_left_in: 0.55,
            margin_right_in: 0.55,
        };
        crate::pdf_export::WebView2PdfExporter::new(window)
            .export_pdf_with_guard(&options, guard)
            .map_err(|err| match err {
                reader_core::CoreError::OutOfScope(_) | reader_core::CoreError::InvalidPath(_) => {
                    map_pdf_export_validation_error(err)
                }
                other => other.to_string(),
            })?;
        Ok(display_dest)
    })
    .await
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfExtractPagePayload {
    pub width_pt: f64,
    pub height_pt: f64,
    pub jpeg_base64: String,
}

#[cfg(any(desktop, test))]
fn ensure_active_pdf_document(state: &AppState) -> Result<PathBuf, String> {
    let session = state.session.lock().map_err(|e| e.to_string())?;
    let Some(doc_path) = session.active_document_path.clone() else {
        return Err("当前没有打开的 PDF 文档。".to_string());
    };
    if session.active_format != Some(DocumentFormat::Pdf) {
        return Err("只有 PDF 文档支持页面提取导出。".to_string());
    }
    Ok(doc_path)
}

#[tauri::command]
pub async fn pick_pdf_extract_target(
    doc_title: Option<String>,
    range_label: Option<String>,
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
) -> Result<Option<u64>, String> {
    #[cfg(not(desktop))]
    {
        let _ = (doc_title, range_label, window, app);
        return Err("当前平台暂不支持 PDF 页面提取导出。".to_string());
    }

    #[cfg(desktop)]
    {
        use tauri_plugin_dialog::{DialogExt, FilePath};

        let (default_name, source_doc_path, session_epoch) = {
            let app_clone = app.clone();
            run_blocking(move || {
                let state = app_clone.state::<AppState>();
                if state.is_pdf_export_in_progress() {
                    return Err("正在导出 PDF，请等待当前任务完成。".to_string());
                }
                let active_path = ensure_active_pdf_document(&state)?;
                let epoch = state.current_session_epoch();
                let suffix = range_label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| {
                        format!(
                            "-p{}",
                            s.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|', ' '], "")
                        )
                    })
                    .unwrap_or_else(|| "-pages".to_string());
                let raw_base = doc_title
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| active_path.file_stem().and_then(|s| s.to_str()))
                    .unwrap_or("document");
                let combined = format!("{raw_base}{suffix}");
                let default_name =
                    sanitize_pdf_export_file_name(Some(&combined), Some(&active_path));
                Ok((default_name, active_path, epoch))
            })
            .await?
        };

        let dialog = app
            .dialog()
            .file()
            .set_title("提取页面并保存为 PDF")
            .set_file_name(&default_name)
            .add_filter("PDF", &["pdf"])
            .set_parent(&window);

        let picked = run_blocking(move || Ok(dialog.blocking_save_file())).await?;
        let Some(picked_path) = picked else {
            app.state::<AppState>().clear_pending_pdf_export();
            return Ok(None);
        };

        let dest = match picked_path {
            FilePath::Path(p) => p,
            FilePath::Url(_) => {
                app.state::<AppState>().clear_pending_pdf_export();
                return Err("不支持导出到该目标位置。".to_string());
            }
        };

        run_blocking(move || {
            let state = app.state::<AppState>();
            let current_doc = ensure_active_pdf_document(&state).inspect_err(|_| {
                state.clear_pending_pdf_export();
            })?;
            if !paths_equal(&current_doc, &source_doc_path)
                || state.current_session_epoch() != session_epoch
            {
                state.clear_pending_pdf_export();
                return Err("当前打开的 PDF 已变更，请重新选择保存位置。".to_string());
            }
            let safe_dest = reader_core::validate_pdf_export_path(&dest).map_err(|err| {
                state.clear_pending_pdf_export();
                map_pdf_export_validation_error(err)
            })?;
            if paths_equal(&safe_dest, &source_doc_path) {
                state.clear_pending_pdf_export();
                return Err("不允许覆盖源 PDF 文档，请选择其他保存位置。".to_string());
            }
            let token = state.authorize_pdf_export(safe_dest, source_doc_path, session_epoch);
            Ok(Some(token))
        })
        .await
    }
}

pub(super) fn export_extracted_pdf_pages_impl(
    token: u64,
    pages: Vec<PdfExtractPagePayload>,
    state: &AppState,
) -> Result<String, String> {
    let _guard = state
        .try_begin_pdf_export()
        .ok_or_else(|| "正在导出 PDF，请等待当前任务完成。".to_string())?;
    let authorized = state
        .take_authorized_pdf_export(token)
        .ok_or_else(|| "PDF 导出授权已失效，请重新选择保存位置。".to_string())?;
    if authorized.session_epoch != state.current_session_epoch() {
        return Err("会话状态已刷新，请重新选择 PDF 保存位置。".to_string());
    }
    if paths_equal(&authorized.dest_path, &authorized.source_doc_path) {
        return Err("不允许覆盖源 PDF 文档，请重新选择保存位置。".to_string());
    }
    #[cfg(any(desktop, test))]
    {
        let current_doc = ensure_active_pdf_document(state)?;
        if !paths_equal(&current_doc, &authorized.source_doc_path) {
            return Err("当前文档已切换，已取消导出以免写入错误文件。".to_string());
        }
    }
    if pages.is_empty() || pages.len() > MAX_PDF_EXTRACT_PAGES {
        return Err(format!(
            "单次提取页数必须在 1–{MAX_PDF_EXTRACT_PAGES} 页之间。"
        ));
    }

    // Bound the total Base64 payload (including per-page padding slack) before decoding a
    // single page, so an oversized request is rejected while it is still one flat string
    // allocation and never fans out into hundreds of MiB of decoded buffers.
    let max_b64_len = MAX_PDF_EXTRACT_PAGE_JPEG_BYTES.div_ceil(3) * 4 + 64;
    let total_b64_len = pages
        .iter()
        .try_fold(0usize, |acc, page| acc.checked_add(page.jpeg_base64.len()))
        .ok_or_else(|| "提取页面总数据量超出 64 MiB 上限。".to_string())?;
    let max_total_b64_len = MAX_PDF_EXTRACT_TOTAL_BYTES
        .div_ceil(3)
        .saturating_mul(4)
        .saturating_add(pages.len().saturating_mul(64));
    if total_b64_len > max_total_b64_len {
        return Err("提取页面总数据量超出 64 MiB 上限。".to_string());
    }

    let mut total_decoded = 0usize;
    let mut raster_pages = Vec::with_capacity(pages.len());
    for page in pages {
        let PdfExtractPagePayload {
            width_pt,
            height_pt,
            jpeg_base64,
        } = page;
        if jpeg_base64.len() > max_b64_len {
            return Err("单页图像数据超出限制。".to_string());
        }
        // `decode_base64_standard` skips ASCII whitespace; reject it up front so padding
        // cannot inflate the in-memory Base64 representation past the byte budget.
        if jpeg_base64.bytes().any(|b| b.is_ascii_whitespace()) {
            return Err("页面图像数据包含非法空白字符。".to_string());
        }
        let jpeg_bytes = decode_base64_standard(&jpeg_base64)
            .map_err(|err| format!("页面图像解码失败：{err}"))?;
        drop(jpeg_base64);
        if jpeg_bytes.len() > MAX_PDF_EXTRACT_PAGE_JPEG_BYTES {
            return Err("单页图像大小超出限制。".to_string());
        }
        total_decoded = total_decoded.saturating_add(jpeg_bytes.len());
        if total_decoded > MAX_PDF_EXTRACT_TOTAL_BYTES {
            return Err("提取页面总数据量超出 64 MiB 上限。".to_string());
        }
        raster_pages.push(PdfRasterPage {
            width_pt,
            height_pt,
            jpeg_bytes,
        });
    }

    let pdf_bytes = build_pdf_from_jpeg_pages(&raster_pages).map_err(|e| e.to_string())?;
    drop(raster_pages);
    write_safe_export_file(&authorized.dest_path, &["pdf"], &pdf_bytes).map_err(
        |err| match err {
            other @ (reader_core::CoreError::OutOfScope(_)
            | reader_core::CoreError::InvalidPath(_)) => map_pdf_export_validation_error(other),
            other => format!("写入 PDF 文件失败：{other}"),
        },
    )?;
    Ok(normalize_display_path(&authorized.dest_path))
}

#[tauri::command]
pub async fn export_extracted_pdf_pages(
    token: u64,
    pages: Vec<PdfExtractPagePayload>,
    app: AppHandle,
) -> Result<String, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        export_extracted_pdf_pages_impl(token, pages, &state)
    })
    .await
}
