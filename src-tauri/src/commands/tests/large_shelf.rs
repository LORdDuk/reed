//! Opt-in benchmark driven by scripts/bench-large-shelf.mjs.
use super::*;
use std::time::{Duration, Instant};

fn image_pdf() -> Vec<u8> {
    let commands = "q 10 0 0 10 0 0 cm /Im Do Q";
    let mut data = String::from("%PDF-1.4\n");
    let mut xref = String::from("xref\n0 6\n0000000000 65535 f \n");
    for (i, obj) in [
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] /Resources << /XObject << /Im 5 0 R >> >> /Contents 4 0 R >>".into(),
        format!("<< /Length {} >>\nstream\n{commands}\nendstream", commands.len()),
        "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Length 1 >>\nstream\nX\nendstream".into(),
    ].iter().enumerate() {
        xref.push_str(&format!("{:010} 00000 n \n", data.len()));
        data.push_str(&format!("{} 0 obj\n{obj}\nendobj\n", i + 1));
    }
    format!(
        "{data}{xref}trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
        data.len()
    )
    .into_bytes()
}

fn fixture(root: &Path) -> Vec<WorkspaceTarget> {
    let mut targets = Vec::new();
    for i in 0..1000 {
        let path = root.join(format!("独立-{i:04}.md"));
        fs::write(&path, format!("# Book {i}\n正文\n")).unwrap();
        targets.push(WorkspaceTarget {
            path: normalize_display_path(&path),
            kind: WorkspaceKind::SingleFile,
        });
    }
    for i in 0..20 {
        let folder = root.join(format!("书架-{i:02}"));
        let deep = folder.join("一/二/三/四/五");
        fs::create_dir_all(&deep).unwrap();
        fs::write(folder.join(".hidden.md"), "hidden sample").unwrap();
        for j in 0..49 {
            match (i, j) {
                (0, 0) => fs::write(folder.join("broken.epub"), "invalid"),
                (0, 1) => fs::write(folder.join("image.pdf"), image_pdf()),
                _ => fs::write(deep.join(format!("{j:02}.txt")), "正文\n".repeat(16)),
            }
            .unwrap();
        }
        targets.push(WorkspaceTarget {
            path: normalize_display_path(&folder),
            kind: WorkspaceKind::Folder,
        });
    }
    targets
}

fn peak_mib() -> f64 {
    #[cfg(windows)]
    {
        let output = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &format!("(Get-Process -Id {}).PeakWorkingSet64", std::process::id()),
            ])
            .output()
            .unwrap();
        return String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse::<f64>()
            .unwrap()
            / 1048576.;
    }
    #[cfg(target_os = "linux")]
    {
        let status = fs::read_to_string("/proc/self/status").unwrap();
        return status
            .lines()
            .find(|l| l.starts_with("VmHWM:"))
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse::<f64>()
            .unwrap()
            / 1024.;
    }
    #[allow(unreachable_code)]
    0.
}

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.
}

#[test]
#[ignore = "run scripts/bench-large-shelf.mjs"]
fn benchmark_large_shelf() {
    let temp = TempDir::new().unwrap();
    let root = canonical_display_path(temp.path());
    let targets = fixture(&root);
    let state_path = root.join("state.json");
    AppState::new(state_path.clone())
        .session
        .lock()
        .unwrap()
        .store
        .update_and_save(|s| s.opened_targets = targets.clone())
        .unwrap();
    let seed = fs::read(&state_path).unwrap();
    for round in 0..20 {
        fs::write(&state_path, &seed).unwrap();
        let start = Instant::now();
        let state = AppState::new(state_path.clone());
        let payload = bootstrap_session_with_samples(None, &state).unwrap();
        let cold = ms(start);
        assert_eq!(payload.workspaces.len(), 1020);
        assert_eq!(
            payload
                .workspaces
                .iter()
                .map(|w| w.file_count)
                .sum::<usize>(),
            2000
        );
        let mut switches = vec![];
        for i in 0..50 {
            let path = &targets[(i * 19 + round) % 1000].path;
            let stale = state.register_request(None, None);
            let start = Instant::now();
            let response = read_markdown_file_impl(path, &state).unwrap();
            switches.push(ms(start));
            assert_eq!(response.document.path.as_ref(), Some(path));
            assert!(read_markdown_file_with_stamp(&targets[999].path, stale, &state).is_err());
        }
        let opts = SearchOptions {
            query: "no-such-term".into(),
            ..Default::default()
        };
        let start = Instant::now();
        let result = search_workspace_impl(opts.clone(), state.next_search_seq(), &state).unwrap();
        let search = ms(start);
        assert_eq!(
            result.searched_files
                + result.skipped_unreadable_files
                + result.skipped_pdf_files
                + result.skipped_unsupported_files
                + result.skipped_large_files,
            2000
        );
        assert_eq!(result.skipped_pdf_files, 1);
        assert_eq!(result.skipped_unreadable_files, 1);
        assert_eq!(result.coverage.skipped_count, 2);
        let release = std::thread::scope(|scope| {
            let id = format!("bench-{round}");
            let seq = state.begin_search(Some(id.clone())).unwrap();
            let session = &state;
            let job = scope.spawn(move || search_workspace_impl(opts, seq, session));
            std::thread::sleep(Duration::from_millis(5));
            let start = Instant::now();
            assert!(state.cancel_search(id));
            assert!(job.join().unwrap().is_err());
            ms(start)
        });
        println!(
            "REED_BENCH {}",
            serde_json::json!({"round":round,"coldMs":cold,"switchMs":switches,"searchMs":search,"releaseMs":release,"peakMiB":peak_mib()})
        );
    }
}
