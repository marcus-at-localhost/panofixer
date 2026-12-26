// Hide the console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod aimodel;
mod app;
mod auto;
mod balanced;
mod bluetint;
mod clip;
mod demo;
mod exif;
mod gpano;
mod grade;
mod lut;
mod meadow;
mod jpeg;
mod metaloss;
mod otherapps;
mod quality;
mod rawengine;
mod rawjob;
mod render;
mod retouch;
mod seam;
mod streetview;
mod svmark;
mod theme;
mod widgets;
mod x5;

use eframe::egui;
use std::path::PathBuf;
use std::sync::Arc;

/// App name and version (from Cargo.toml) for the window title.
pub const WINDOW_TITLE: &str = concat!("Pano360 v", env!("CARGO_PKG_VERSION"));

/// Window/taskbar icon: the header's globe glyph, rendered by `examples/make_icon.rs`.
fn icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-256.png")).unwrap_or_default()
}

// Reserve the report before doing any work. Exclusive creation protects existing
// photos, hard links and reports even when another process writes concurrently.
fn create_output(path: &std::path::Path) -> Result<std::fs::File, String> {
    std::fs::File::create_new(path).map_err(|e| format!("Cannot create {}. Choose a new filename. {e}", path.display()))
}

fn reserve_report(out: &std::path::Path) -> Result<std::fs::File, String> {
    if out.try_exists().map_err(|e| e.to_string())? {
        return Err(format!("{} already exists. Choose a new filename.", out.display()));
    }
    let mut name = out.as_os_str().to_owned();
    name.push(".json");
    create_output(std::path::Path::new(&name))
}

fn write_photo(out: &std::path::Path, jpeg: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut file = create_output(out)?;
    file.write_all(jpeg).and_then(|_| file.sync_all()).map_err(|e| e.to_string())
}

fn finish_report(mut file: std::fs::File, report: &serde_json::Value) -> bool {
    if let Err(e) = serde_json::to_writer_pretty(&mut file, report).map_err(std::io::Error::other).and_then(|_| file.sync_all()) {
        eprintln!("Cannot write report: {e}");
        return false;
    }
    true
}

/// `--develop <photo.dng> <out.jpg> [--engine <rawtherapee-cli.exe>] [--profile natural|embedded|soft|vivid]
/// [--balanced 0..100] [--reduce-blue 0..100] [--stitch camera|classic] [--alignment standard|flow] [--width N]
/// [--cancel-after S]`: develop and stitch without the window (for testing and unattended use). The DNG is checked the same way as when it is dropped into the
/// window. `--balanced` bakes the camera's Balanced table into the result (Natural only, default 0),
/// `--reduce-blue` weakens the blue tint (X5 with Natural only, default 0; the window starts at 60). Writes
/// `<out.jpg>.json` with the timings or the error.
fn develop_cli(args: &[std::ffi::OsString]) -> i32 {
    use std::sync::atomic::AtomicBool;
    let (Some(dng), Some(out)) = (args.first().map(PathBuf::from), args.get(1).map(PathBuf::from)) else {
        eprintln!("usage: pano360 --develop <photo.dng> <out.jpg> [--engine <rawtherapee-cli.exe>] [--profile natural|embedded|soft|vivid] [--balanced 0..100] [--reduce-blue 0..100] [--stitch camera|classic] [--alignment standard|flow] [--width N]");
        return 2;
    };
    let fail = |e: String| {
        let report = serde_json::json!({ "ok": false, "error": e });
        println!("{report}");
        1
    };
    let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).and_then(|v| v.to_str());
    let stitch = match arg("--stitch").map(x5::StitchChoice::parse) {
        None => x5::StitchChoice::Camera,
        Some(Some(s)) => s,
        Some(None) => {
            eprintln!("--stitch must be camera or classic");
            return 2;
        }
    };
    // `--alignment standard|flow` (default: the geometry's own, independent of the window's setting).
    let alignment = match args.iter().position(|a| a == "--alignment") {
        None => seam::Wish::default(),
        Some(i) => match args.get(i + 1).and_then(|v| v.to_str()).and_then(seam::Alignment::parse) {
            Some(a) => seam::Wish::both(a),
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
    let percent = |name: &str| match arg(name).map(|v| v.trim_end_matches('%').parse::<f32>()) {
        None => Some(0.0),
        Some(Ok(v)) if (0.0..=100.0).contains(&v) => Some(v),
        Some(_) => {
            eprintln!("{name} must be a number from 0 to 100.");
            None
        }
    };
    let (Some(amount), Some(blue_tint)) = (percent("--balanced"), percent("--reduce-blue")) else { return 2 };
    // Unsupported files and profiles fail here, before any engine is looked at.
    let inspection = match x5::inspect(&dng) {
        Ok(i) => i,
        Err(e) => return fail(e),
    };
    if let Err(e) = profile.eligible(inspection.layout, &inspection.embedded) {
        return fail(format!("{e} Use --profile natural (available for every supported camera)."));
    }
    let profile = profile.for_layout(inspection.layout);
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
    if let (Ok(e), true) = (&engine, blue_tint > 0.0) {
        let l = inspection.layout;
        if let Err(err) = bluetint::available(l.camera, l.sensor, profile.id, profile.revision, &e.version) {
            return fail(format!("--reduce-blue {blue_tint}: {err}. Use --reduce-blue 0."));
        }
    }
    let sidecar = match reserve_report(&out) {
        Ok(f) => f,
        Err(e) => { eprintln!("{e}"); return 1; }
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
        rawjob::spawn(dng.clone(), e, profile, rawjob::Options { stitch, width, preview: true, balanced: table, blue_tint, alignment }, cancel, tx, || {});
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
            let written = write_photo(&out, &d.jpeg);
            serde_json::json!({
                "ok": written.is_ok(), "error": written.err(), "output": out, "width": d.w, "height": d.h,
                "engine": d.info.engine, "profile": d.info.profile, "profile_id": d.info.profile_id, "stitch": d.info.stitch, "camera": d.info.camera, "leveled": d.info.leveled, "seam": d.info.seam,
                "balanced": d.info.balanced, "balanced_table": table.map(|(t, _)| t.id()), "balanced_revision": table.map(|(t, _)| t.revision()), "balanced_amount": table.map(|(_, a)| a).unwrap_or(0.0),
                "reduce_blue": blue_tint,
                "alignment": d.info.alignment.requested.id(), "alignment_result": d.info.alignment.result, "alignment_algorithm": d.info.alignment.algorithm,
                "alignment_proposed": d.info.alignment.proposed, "alignment_disagreement": d.info.alignment.disagreement.map(|(a, b)| [a, b]),
                "alignment_rejections": seam::REJECTIONS.iter().map(|r| r.load(std::sync::atomic::Ordering::Relaxed)).collect::<Vec<_>>(),
                "alignment_reason": d.info.alignment.reason, "alignment_coverage": d.info.alignment.coverage, "alignment_seconds": d.info.alignment.seconds,
                "embedded_profile": d.embedded.as_ref().err().map(|e| e.as_str()).unwrap_or("usable"), "software": d.info.software(),
                "seconds": d.info.timings.iter().map(|(k, v)| (k.to_string(), *v)).collect::<std::collections::BTreeMap<_, _>>(),
            })
        }
        Err(e) => serde_json::json!({ "ok": false, "error": e }),
    };
    println!("{report}");
    if finish_report(sidecar, &report) && report["ok"] == true { 0 } else { 1 }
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

/// `--stitch <photo.insp> <out.jpg> [--method camera|classic] [--alignment standard|flow] [--width N]`: stitch one of the
/// camera's 360° photos without the window (for testing and unattended use), checked the same way
/// as when it is dropped into the window; no RAW engine is involved. Writes `<out.jpg>.json` with
/// the timings, the alignment result or the error. `--stitch <photo.insp | folder> <report.json>
/// --check` only checks the photo, or every photo in the folder, and writes the results.
fn stitch_cli(args: &[std::ffi::OsString]) -> i32 {
    use std::sync::atomic::AtomicBool;
    const USAGE: &str = "usage: pano360 --stitch <photo.insp> <out.jpg> [--method camera|classic] [--alignment standard|flow] [--width N] | --stitch <photo.insp | folder> <report.json> --check";
    let (mut path, mut out, mut width) = (None, None, None::<usize>);
    let mut check = false;
    let mut alignment = seam::Wish::default();
    let mut method = x5::StitchChoice::Camera;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.to_str() {
            Some("--check") => check = true,
            Some("--method") => match it.next().and_then(|v| v.to_str()).and_then(x5::StitchChoice::parse) {
                Some(v) => method = v,
                None => {
                    eprintln!("--method must be camera or classic");
                    return 2;
                }
            },
            Some("--alignment") => match it.next().and_then(|v| v.to_str()).and_then(seam::Alignment::parse) {
                Some(v) => alignment = seam::Wish::both(v),
                None => {
                    eprintln!("--alignment must be standard or flow");
                    return 2;
                }
            },
            Some("--width") => match it.next().and_then(|v| v.to_str()).and_then(|v| v.parse::<usize>().ok()).filter(|w| *w >= 512) {
                Some(w) => width = Some(w),
                None => {
                    eprintln!("--width must be a width of at least 512 pixels");
                    return 2;
                }
            },
            Some(v) if v.starts_with("--") => {
                eprintln!("{USAGE}");
                return 2;
            }
            _ if path.is_none() => path = Some(PathBuf::from(a)),
            _ if out.is_none() => out = Some(PathBuf::from(a)),
            _ => {
                eprintln!("{USAGE}");
                return 2;
            }
        }
    }
    let (Some(path), Some(out)) = (path, out) else {
        eprintln!("{USAGE}");
        return 2;
    };
    let name = |p: &std::path::Path| p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let inspect = |p: &std::path::Path| -> serde_json::Value {
        let bytes = match std::fs::read(p) {
            Ok(b) => b,
            Err(e) => return serde_json::json!({ "file": name(p), "ok": false, "error": format!("Could not read the photo: {e}") }),
        };
        match x5::Insp::parse(&bytes) {
            Ok(i) => serde_json::json!({
                "file": name(p), "ok": true, "bytes": bytes.len(), "camera": i.model, "layout": i.layout.key,
                "width": i.layout.sensor.0, "height": i.layout.sensor.1, "icc_segments": i.icc.len(),
                "taken": i.info.taken, "gps": i.info.gps.map(|(a, b)| [a, b]),
            }),
            Err(e) => serde_json::json!({ "file": name(p), "ok": false, "bytes": bytes.len(), "error": e }),
        }
    };
    if check {
        let files: Vec<PathBuf> = if path.is_dir() {
            let scan = || -> std::io::Result<Vec<PathBuf>> {
                let mut files = Vec::new();
                for entry in std::fs::read_dir(&path)? {
                    let p = entry?.path();
                    if x5::is_insp(&p) && p.metadata()?.is_file() { files.push(p); }
                }
                Ok(files)
            };
            let mut v = match scan() {
                Ok(files) => files,
                Err(e) => { eprintln!("Cannot scan {}: {e}", path.display()); return 1; }
            };
            v.sort_by_key(|p| name(p).to_lowercase());
            v
        } else {
            vec![path.clone()]
        };
        let results: Vec<serde_json::Value> = files.iter().map(|p| inspect(p)).collect();
        let refused: Vec<&serde_json::Value> = results.iter().filter(|r| r["ok"] == false).collect();
        let mut reasons: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
        for r in &refused {
            *reasons.entry(r["error"].as_str().unwrap_or("").to_string()).or_default() += 1;
        }
        let report = serde_json::json!({ "folder": path, "checked": results.len(), "accepted": results.len() - refused.len(), "refused": reasons, "files": results });
        match create_output(&out) {
            Ok(f) => if !finish_report(f, &report) { return 1; },
            Err(e) => { eprintln!("{e}"); return 1; }
        }
        println!("{} of {} photos accepted", results.len() - refused.len(), results.len());
        return if !files.is_empty() && refused.is_empty() { 0 } else { 1 };
    }
    let sidecar = match reserve_report(&out) {
        Ok(f) => f,
        Err(e) => { eprintln!("{e}"); return 1; }
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    rawjob::spawn_insp(path, rawjob::Options { stitch: method, width, alignment, ..Default::default() }, cancel, tx, || {});
    let mut last = String::new();
    let res = loop {
        match rx.recv() {
            Ok(rawjob::Msg::Stage(s, _)) if s != last && !s.contains(" s") => {
                println!("{s}");
                last = s;
            }
            Ok(rawjob::Msg::Done(r)) => break r,
            Ok(_) => {}
            Err(_) => break Err("The job stopped unexpectedly.".to_string()),
        }
    };
    let report = match &res {
        Ok(d) => {
            let written = write_photo(&out, &d.jpeg);
            serde_json::json!({
                "ok": written.is_ok(), "error": written.err(), "output": out, "width": d.w, "height": d.h,
                "source_kind": d.info.source_kind.name(), "stitch": d.info.stitch, "camera": d.info.camera, "leveled": d.info.leveled, "seam": d.info.seam,
                "alignment": d.info.alignment.requested.id(), "alignment_result": d.info.alignment.result, "alignment_algorithm": d.info.alignment.algorithm,
                "alignment_proposed": d.info.alignment.proposed, "alignment_disagreement": d.info.alignment.disagreement.map(|(a, b)| [a, b]),
                "alignment_reason": d.info.alignment.reason, "alignment_coverage": d.info.alignment.coverage, "alignment_seconds": d.info.alignment.seconds,
                "alignment_rejections": seam::REJECTIONS.iter().map(|r| r.load(std::sync::atomic::Ordering::Relaxed)).collect::<Vec<_>>(),
                "software": d.info.software(), "exif": { "make": d.exif.make, "model": d.exif.model, "taken": d.exif.info.taken, "gps": d.exif.info.gps.map(|(a, b)| [a, b]) },
                "seconds": d.info.timings.iter().map(|(k, v)| (k.to_string(), *v)).collect::<std::collections::BTreeMap<_, _>>(),
            })
        }
        Err(e) => serde_json::json!({ "ok": false, "error": e }),
    };
    println!("{report}");
    if finish_report(sidecar, &report) && report["ok"] == true { 0 } else { 1 }
}

fn main() -> eframe::Result {
    let all: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if all.first().map(|a| a == "--develop").unwrap_or(false) {
        std::process::exit(develop_cli(&all[1..]));
    }
    if all.first().map(|a| a == "--stitch").unwrap_or(false) {
        std::process::exit(stitch_cli(&all[1..]));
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
        .with_title(WINDOW_TITLE)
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

#[cfg(test)]
mod output_tests {
    use super::*;

    #[test]
    fn exclusive_outputs_protect_photos_and_reports() {
        let dir = std::env::temp_dir().join(format!("pano-output-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let src = dir.join("original.insp");
        let out = dir.join("copy.jpg");
        let side = dir.join("copy.jpg.json");
        std::fs::write(&src, b"photo").unwrap();
        assert!(reserve_report(&src).is_err());
        assert!(create_output(&src).is_err());
        std::fs::hard_link(&src, &side).unwrap();
        assert!(reserve_report(&out).is_err());
        std::fs::remove_file(&side).unwrap();
        let report = reserve_report(&out).unwrap();
        // Another process creates an alias after the initial check.
        std::fs::hard_link(&src, &out).unwrap();
        assert!(write_photo(&out, b"replacement").is_err());
        assert!(finish_report(report, &serde_json::json!({"ok": false})));
        assert_eq!(std::fs::read(&src).unwrap(), b"photo");
        for file in [src, out, side] { std::fs::remove_file(file).unwrap(); }
        std::fs::remove_dir(dir).unwrap();
    }
}
