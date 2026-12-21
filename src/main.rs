// Hide the console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod auto;
mod clip;
mod demo;
mod exif;
mod gpano;
mod grade;
mod lut;
mod jpeg;
mod quality;
mod rawengine;
mod rawjob;
mod render;
mod streetview;
mod svmark;
mod theme;
mod x5;

use eframe::egui;
use std::path::PathBuf;
use std::sync::Arc;

/// Window/taskbar icon: the header's globe glyph, rendered by `examples/make_icon.rs`.
fn icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-256.png")).unwrap_or_default()
}

/// `--develop <photo.dng> <out.jpg> [--engine <rawtherapee-cli.exe>] [--stitch classic|shared] [--width N] [--cancel-after S]`:
/// develop and stitch without the window (for testing). The DNG is checked the same way as when it
/// is dropped into the window. Writes `<out.jpg>.json` with the timings or the error.
fn develop_cli(args: &[std::ffi::OsString]) -> i32 {
    use std::sync::atomic::AtomicBool;
    let (Some(dng), Some(out)) = (args.first().map(PathBuf::from), args.get(1).map(PathBuf::from)) else {
        eprintln!("usage: pano360 --develop <photo.dng> <out.jpg> [--engine <rawtherapee-cli.exe>] [--stitch classic|shared] [--width N]");
        return 2;
    };
    let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).and_then(|v| v.to_str());
    let stitch = match arg("--stitch").map(x5::StitchChoice::parse) {
        None => x5::StitchChoice::Classic,
        Some(Some(s)) => s,
        Some(None) => {
            eprintln!("--stitch must be classic or shared");
            return 2;
        }
    };
    // Unsupported files fail here, before any engine is looked at.
    if let Err(e) = x5::quick_check(&dng) {
        let report = serde_json::json!({ "ok": false, "error": e });
        println!("{report}");
        return 1;
    }
    let engine = match args.iter().position(|a| a == "--engine").and_then(|i| args.get(i + 1)) {
        Some(p) => rawengine::probe(std::path::Path::new(p)).map(|version| rawengine::Engine { exe: PathBuf::from(p), version, managed: false }),
        None => rawengine::active().ok_or_else(|| "No RawTherapee engine is set up.".to_string()),
    };
    let width = arg("--width").and_then(|v| v.parse().ok());
    let (tx, rx) = std::sync::mpsc::channel();
    let res = engine.and_then(|e| {
        let cancel = Arc::new(AtomicBool::new(false));
        // `--cancel-after <seconds>`: test cancellation.
        if let Some(secs) = args.iter().position(|a| a == "--cancel-after").and_then(|i| args.get(i + 1)).and_then(|v| v.to_str()?.parse::<u64>().ok()) {
            let c = cancel.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(secs));
                c.store(true, std::sync::atomic::Ordering::Relaxed);
            });
        }
        rawjob::spawn(dng.clone(), e, rawjob::default_profile(), rawjob::Options { stitch, width }, cancel, tx, || {});
        let mut last = String::new();
        loop {
            match rx.recv() {
                Ok(rawjob::Msg::Stage(s, _)) if s != last && !s.contains(" s") => {
                    println!("{s}");
                    last = s;
                }
                Ok(rawjob::Msg::Done(r)) => break r,
                Ok(_) => {}
                Err(_) => break Err("The job stopped unexpectedly.".into()),
            }
        }
    });
    let report = match &res {
        Ok(d) => {
            let written = std::fs::write(&out, &d.jpeg).map_err(|e| e.to_string());
            serde_json::json!({
                "ok": written.is_ok(), "error": written.err(), "output": out, "width": d.w, "height": d.h,
                "engine": d.info.engine, "profile": d.info.profile, "stitch": d.info.stitch, "camera": d.info.camera, "leveled": d.info.leveled,
                "seconds": d.info.timings.iter().map(|(k, v)| (k.to_string(), *v)).collect::<std::collections::BTreeMap<_, _>>(),
            })
        }
        Err(e) => serde_json::json!({ "ok": false, "error": e }),
    };
    println!("{report}");
    let mut rp = out.clone().into_os_string();
    rp.push(".json");
    let _ = std::fs::write(PathBuf::from(rp), serde_json::to_string_pretty(&report).unwrap_or_default());
    if report["ok"] == true { 0 } else { 1 }
}

/// `--raw-engine status | install | use <rawtherapee-cli.exe> | rollback | off | clean`: manage the
/// optional RAW engine without the window (for maintainers and tests).
fn engine_cli(args: &[std::ffi::OsString]) -> i32 {
    use std::sync::atomic::AtomicBool;
    let cmd = args.first().and_then(|a| a.to_str()).unwrap_or("status");
    let res: Result<String, String> = match cmd {
        "status" => Ok(String::new()),
        "install" => {
            let m = rawengine::recommended();
            let last = std::cell::RefCell::new(String::new());
            rawengine::install(
                &m,
                &|p| {
                    let t = match p {
                        rawengine::Progress::Downloading { done, total } => format!("download {}%", done * 100 / total.max(1)),
                        rawengine::Progress::Extracting { done, total } => format!("extract {}%", done * 100 / total.max(1)),
                        other => format!("{other:?}"),
                    };
                    if *last.borrow() != t && (t.ends_with("0%") || !t.contains('%')) {
                        println!("{t}");
                    }
                    *last.borrow_mut() = t;
                },
                &AtomicBool::new(false),
            )
            .map(|e| format!("installed {}", e.version))
        }
        "use" => match args.get(1) {
            Some(p) => rawengine::use_external(std::path::Path::new(p)).map(|e| format!("using {}", e.exe.display())),
            None => Err("use needs the path of rawtherapee-cli.exe".into()),
        },
        "rollback" => rawengine::rollback().map(|e| format!("using {} {}", e.version, e.exe.display())),
        "off" => rawengine::deactivate().map(|_| "deactivated".into()),
        "clean" => rawengine::remove_unused().map(|n| format!("removed {n}")),
        other => Err(format!("unknown command {other}")),
    };
    let show = |e: Option<rawengine::Engine>| e.map(|e| serde_json::json!({"version": e.version, "managed": e.managed, "tested": e.tested(), "exe": e.exe}));
    let report = serde_json::json!({
        "ok": res.is_ok(), "result": res.as_ref().ok(), "error": res.as_ref().err(),
        "active": show(rawengine::active()), "previous": show(rawengine::previous()),
        "installed": rawengine::installed_versions(), "data": rawengine::data_root(),
    });
    println!("{report}");
    if res.is_ok() { 0 } else { 1 }
}

fn main() -> eframe::Result {
    let all: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if all.first().map(|a| a == "--develop").unwrap_or(false) {
        std::process::exit(develop_cli(&all[1..]));
    }
    if all.first().map(|a| a == "--raw-engine").unwrap_or(false) {
        std::process::exit(engine_cli(&all[1..]));
    }
    // Windows passes the selected files as arguments.
    // `--screenshot <file.png>` and `--self-test <file.json>` are for automated checks.
    let mut files: Vec<PathBuf> = Vec::new();
    let mut auto: Option<auto::Kind> = None;
    let mut it = std::env::args_os().skip(1);
    while let Some(a) = it.next() {
        match a.to_str() {
            Some("--screenshot") => auto = it.next().map(|p| auto::Kind::Screenshot(PathBuf::from(p))),
            Some("--self-test") => auto = it.next().map(|p| auto::Kind::SelfTest(PathBuf::from(p))),
            _ => files.push(PathBuf::from(a)),
        }
    }
    if auto.is_some() && files.is_empty() {
        match demo::write(&std::env::temp_dir().join("pano360-auto")) {
            Ok(p) => files.push(p),
            Err(e) => eprintln!("could not write the demo panorama: {e}"),
        }
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Pano360")
        .with_app_id("pano360")
        .with_inner_size([1280.0, 760.0])
        .with_min_inner_size([960.0, 600.0])
        .with_drag_and_drop(true)
        .with_icon(Arc::new(icon()));
    if auto.is_some() {
        // Never steal focus from the person; on Windows also stay behind other windows.
        viewport = viewport.with_active(false);
        #[cfg(windows)]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    let options = eframe::NativeOptions { viewport, persist_window: auto.is_none(), ..Default::default() };
    eframe::run_native("Pano360", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, files, auto)))))
}
