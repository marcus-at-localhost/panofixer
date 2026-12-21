// Hide the console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod auto;
mod balanced;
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
mod seam;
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

/// `--develop <photo.dng> <out.jpg> [--engine <rawtherapee-cli.exe>] [--profile natural|embedded|soft|vivid]
/// [--balanced 0..100] [--stitch classic|shared] [--alignment standard|flow] [--width N] [--cancel-after S]`: develop and stitch without the
/// window (for testing and unattended use). The DNG is checked the same way as when it is dropped into the
/// window. `--balanced` bakes the camera's Balanced table into the result (Natural only, default 0). Writes
/// `<out.jpg>.json` with the timings or the error.
fn develop_cli(args: &[std::ffi::OsString]) -> i32 {
    use std::sync::atomic::AtomicBool;
    let (Some(dng), Some(out)) = (args.first().map(PathBuf::from), args.get(1).map(PathBuf::from)) else {
        eprintln!("usage: pano360 --develop <photo.dng> <out.jpg> [--engine <rawtherapee-cli.exe>] [--profile natural|embedded|soft|vivid] [--balanced 0..100] [--stitch classic|shared] [--alignment standard|flow] [--width N]");
        return 2;
    };
    let fail = |e: String| {
        let report = serde_json::json!({ "ok": false, "error": e });
        println!("{report}");
        1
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
    // `--alignment standard|flow` (default standard, independent of the window's setting).
    let alignment = match args.iter().position(|a| a == "--alignment") {
        None => seam::Alignment::Standard,
        Some(i) => match args.get(i + 1).and_then(|v| v.to_str()).and_then(seam::Alignment::parse) {
            Some(a) => a,
            None => {
                eprintln!("--alignment must be standard or flow");
                return 2;
            }
        },
    };
    let names = || rawjob::PROFILES.iter().map(|p| p.id).collect::<Vec<_>>().join(", ");
    let profile = match arg("--profile") {
        None => rawjob::default_profile(),
        Some(id) => match rawjob::profile(id) {
            Some(p) => p,
            None => {
                eprintln!("Unknown --profile \"{id}\". Choose one of: {}.", names());
                return 2;
            }
        },
    };
    let amount: f32 = match arg("--balanced").map(|v| v.trim_end_matches('%').parse::<f32>()) {
        None => 0.0,
        Some(Ok(v)) if (0.0..=100.0).contains(&v) => v,
        Some(_) => {
            eprintln!("--balanced must be a number from 0 to 100.");
            return 2;
        }
    };
    // Unsupported files and profiles fail here, before any engine is looked at.
    let inspection = match x5::inspect(&dng) {
        Ok(i) => i,
        Err(e) => return fail(e),
    };
    if let Err(e) = profile.eligible(inspection.layout, &inspection.embedded) {
        return fail(format!("{e} Use --profile natural (available for every supported camera)."));
    }
    let engine = match args.iter().position(|a| a == "--engine").and_then(|i| args.get(i + 1)) {
        Some(p) => rawengine::probe(std::path::Path::new(p)).map(|version| rawengine::Engine { exe: PathBuf::from(p), version, managed: false }),
        None => rawengine::active().ok_or_else(|| "No RawTherapee engine is set up.".to_string()),
    };
    let width = arg("--width").and_then(|v| v.parse().ok());
    // Balanced needs the validated camera, profile, revision and engine.
    let table = match (&engine, amount > 0.0) {
        (Ok(e), true) => match balanced::select(inspection.layout.camera, inspection.layout.sensor, profile.id, profile.revision, &e.version) {
            Ok(t) => Some((t, amount)),
            Err(err) => return fail(format!("--balanced {amount}: {err} Use --balanced 0 or --profile natural.")),
        },
        _ => None,
    };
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
        rawjob::spawn(dng.clone(), e, profile, rawjob::Options { stitch, width, preview: true, balanced: table, alignment }, cancel, tx, || {});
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
                "engine": d.info.engine, "profile": d.info.profile, "profile_id": d.info.profile_id, "stitch": d.info.stitch, "camera": d.info.camera, "leveled": d.info.leveled,
                "balanced": d.info.balanced, "balanced_table": table.map(|(t, _)| t.id()), "balanced_revision": table.map(|(t, _)| t.revision()), "balanced_amount": table.map(|(_, a)| a).unwrap_or(0.0),
                "alignment": d.info.alignment.requested.id(), "alignment_result": d.info.alignment.result, "alignment_algorithm": seam::ALGORITHM,
                "alignment_reason": d.info.alignment.reason, "alignment_coverage": d.info.alignment.coverage, "alignment_seconds": d.info.alignment.seconds,
                "embedded_profile": d.embedded.as_ref().err().map(|e| e.as_str()).unwrap_or("usable"), "software": d.info.software(),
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
