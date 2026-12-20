use reader_core::{CoreError, PdfExportOptions, PdfExporter};
use tauri::WebviewWindow;

use crate::state::PdfExportGuard;

/// Native WebView2 PDF exporter implementing `reader_core::PdfExporter`.
pub struct WebView2PdfExporter {
    #[allow(dead_code)]
    window: WebviewWindow,
}

impl WebView2PdfExporter {
    pub fn new(window: WebviewWindow) -> Self {
        Self { window }
    }

    pub fn export_pdf_with_guard(
        &self,
        options: &PdfExportOptions,
        guard: PdfExportGuard,
    ) -> Result<(), CoreError> {
        #[cfg(windows)]
        {
            export_pdf_webview2(&self.window, options, Some(guard))
        }
        #[cfg(not(windows))]
        {
            let _ = (options, guard);
            Err(CoreError::Render(
                "当前系统暂不支持 WebView2 原生导出 PDF，请使用系统打印功能。".to_string(),
            ))
        }
    }
}

impl PdfExporter for WebView2PdfExporter {
    fn export_pdf(&self, options: &PdfExportOptions) -> Result<(), CoreError> {
        #[cfg(windows)]
        {
            export_pdf_webview2(&self.window, options, None)
        }
        #[cfg(not(windows))]
        {
            let _ = options;
            Err(CoreError::Render(
                "当前系统暂不支持 WebView2 原生导出 PDF，请使用系统打印功能。".to_string(),
            ))
        }
    }
}

#[cfg(windows)]
type PdfResultSender =
    std::sync::Arc<std::sync::Mutex<Option<std::sync::mpsc::SyncSender<Result<bool, String>>>>>;

#[cfg(windows)]
struct InflightExportResources {
    stage: Option<reader_core::PdfExportStage>,
    _guard: Option<PdfExportGuard>,
    timed_out: bool,
}

#[cfg(windows)]
fn send_once(slot: &PdfResultSender, value: Result<bool, String>) {
    if let Some(sender) = slot.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = sender.try_send(value);
    }
}

#[cfg(windows)]
fn export_pdf_webview2(
    window: &WebviewWindow,
    options: &PdfExportOptions,
    guard: Option<PdfExportGuard>,
) -> Result<(), CoreError> {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::sync::{mpsc, Arc, Mutex};
    use std::time::Duration;

    use reader_core::{PageOrientation, PdfExportStage};
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2Environment6, ICoreWebView2_7, COREWEBVIEW2_PRINT_ORIENTATION_LANDSCAPE,
        COREWEBVIEW2_PRINT_ORIENTATION_PORTRAIT,
    };
    use webview2_com::PrintToPdfCompletedHandler;
    use windows_core::{Interface, PCWSTR};

    let opts = options.sanitized();
    let stage = PdfExportStage::prepare(Path::new(&opts.output_path))?;
    let wide_path: Vec<u16> = stage
        .temp_path()
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    // Hold staging file and concurrency guard jointly so a timeout never deletes an open file
    // or releases the single-export lock before WebView2 finishes or drops the closure.
    let resources = Arc::new(Mutex::new(InflightExportResources {
        stage: Some(stage),
        _guard: guard,
        timed_out: false,
    }));
    let resources_for_closure = Arc::clone(&resources);

    let (tx, rx) = mpsc::sync_channel::<Result<bool, String>>(1);
    let tx_slot = Arc::new(Mutex::new(Some(tx)));
    let tx_for_closure = Arc::clone(&tx_slot);

    let dispatch_res = window.with_webview(move |platform_webview| {
        let result: Result<(), String> = (|| {
            let controller = platform_webview.controller();
            let environment = platform_webview.environment();

            // SAFETY: `with_webview` runs on the WebView2 UI thread where controller and
            // environment COM pointers are valid and apartment-threaded.
            let core_webview = unsafe { controller.CoreWebView2() }
                .map_err(|err| format!("获取 WebView2 核心接口失败：{err}"))?;
            let webview7: ICoreWebView2_7 = core_webview
                .cast()
                .map_err(|err| format!("当前 WebView2 运行时不支持 PrintToPdf：{err}"))?;
            let env6: ICoreWebView2Environment6 = environment
                .cast()
                .map_err(|err| format!("当前 WebView2 运行时不支持打印设置：{err}"))?;

            // SAFETY: Creating and mutating print settings happens synchronously on the UI thread.
            let settings = unsafe { env6.CreatePrintSettings() }
                .map_err(|err| format!("创建打印设置失败：{err}"))?;
            let (raw_w, raw_h) = opts.paper_size.dimensions_inches();
            let (page_w, page_h, orientation) = match opts.orientation {
                PageOrientation::Landscape => {
                    (raw_h, raw_w, COREWEBVIEW2_PRINT_ORIENTATION_LANDSCAPE)
                }
                PageOrientation::Portrait => {
                    (raw_w, raw_h, COREWEBVIEW2_PRINT_ORIENTATION_PORTRAIT)
                }
            };

            unsafe {
                settings
                    .SetPageWidth(page_w)
                    .map_err(|err| format!("设置纸张宽度失败：{err}"))?;
                settings
                    .SetPageHeight(page_h)
                    .map_err(|err| format!("设置纸张高度失败：{err}"))?;
                settings
                    .SetOrientation(orientation)
                    .map_err(|err| format!("设置页面方向失败：{err}"))?;
                settings
                    .SetMarginTop(opts.margin_top_in)
                    .map_err(|err| format!("设置上边距失败：{err}"))?;
                settings
                    .SetMarginBottom(opts.margin_bottom_in)
                    .map_err(|err| format!("设置下边距失败：{err}"))?;
                settings
                    .SetMarginLeft(opts.margin_left_in)
                    .map_err(|err| format!("设置左边距失败：{err}"))?;
                settings
                    .SetMarginRight(opts.margin_right_in)
                    .map_err(|err| format!("设置右边距失败：{err}"))?;
                settings
                    .SetShouldPrintBackgrounds(opts.include_backgrounds)
                    .map_err(|err| format!("设置背景打印失败：{err}"))?;
                settings
                    .SetShouldPrintHeaderAndFooter(false)
                    .map_err(|err| format!("设置页眉页脚失败：{err}"))?;
                settings
                    .SetScaleFactor(1.0)
                    .map_err(|err| format!("设置缩放比例失败：{err}"))?;
            }

            let tx_cb = Arc::clone(&tx_for_closure);
            let res_cb = Arc::clone(&resources_for_closure);
            let handler = PrintToPdfCompletedHandler::create(Box::new(move |hr_res, is_ok| {
                // If caller already timed out, drop stage & guard here once WebView2 releases the file.
                let was_timed_out = {
                    let mut guard = res_cb.lock().unwrap_or_else(|e| e.into_inner());
                    if guard.timed_out {
                        guard.stage.take();
                        guard._guard.take();
                        true
                    } else {
                        false
                    }
                };
                if !was_timed_out {
                    match hr_res {
                        Ok(()) => send_once(&tx_cb, Ok(is_ok)),
                        Err(err) => send_once(&tx_cb, Err(err.to_string())),
                    }
                }
                Ok(())
            }));

            // SAFETY: `wide_path` is a null-terminated UTF-16 buffer alive for the synchronous
            // initiation of `PrintToPdf`; WebView2 copies the path before returning.
            unsafe {
                webview7
                    .PrintToPdf(PCWSTR(wide_path.as_ptr()), &settings, &handler)
                    .map_err(|err| format!("调用 PrintToPdf 失败：{err}"))?;
            }
            Ok(())
        })();

        if let Err(err) = result {
            send_once(&tx_for_closure, Err(err));
        }
    });

    if let Err(err) = dispatch_res {
        send_once(&tx_slot, Err(format!("调度 WebView2 导出任务失败：{err}")));
    }
    // Release caller's strong handle so channel disconnects immediately if `with_webview` or
    // WebView2 drops the closure/handler without invoking the callback.
    drop(tx_slot);

    match rx.recv_timeout(Duration::from_secs(60)) {
        Ok(Ok(true)) => {
            let stage = {
                let mut res = resources.lock().unwrap_or_else(|e| e.into_inner());
                res.stage.take()
            };
            let result = match stage {
                Some(s) => s.commit().map(|_| ()),
                None => Err(CoreError::Render("导出暂存文件状态异常。".to_string())),
            };
            // Explicitly release guard after commit/cleanup completes.
            resources.lock().unwrap_or_else(|e| e.into_inner())._guard.take();
            result
        }
        Ok(Ok(false)) => {
            let mut res = resources.lock().unwrap_or_else(|e| e.into_inner());
            res.stage.take();
            res._guard.take();
            Err(CoreError::Render("WebView2 导出 PDF 未能成功完成。".to_string()))
        }
        Ok(Err(msg)) => {
            let mut res = resources.lock().unwrap_or_else(|e| e.into_inner());
            res.stage.take();
            res._guard.take();
            Err(CoreError::Render(format!("WebView2 导出 PDF 失败：{msg}")))
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
            // Leave `stage` and `_guard` for the late completion handler (or closure drop) to clean up.
            resources.lock().unwrap_or_else(|e| e.into_inner()).timed_out = true;
            Err(CoreError::Render("导出 PDF 超时，请稍后重试。".to_string()))
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            let mut res = resources.lock().unwrap_or_else(|e| e.into_inner());
            res.stage.take();
            res._guard.take();
            Err(CoreError::Render("导出 PDF 任务意外中断。".to_string()))
        }
    }
}
