//! Optional RawTherapee engine for developing RAW photos.
//!
//! RawTherapee is never bundled. Pano360 either downloads an approved, version-pinned portable
//! release from the official upstream GitHub release (SHA-256 checked before extraction) into an
//! app-managed folder, or uses an installation the person already has. Approved versions are
//! compiled into the app (`assets/raw/engines.json`); a newer upstream release is never installed
//! unless a Pano360 release approves it. Each managed version lives in its own folder, the
//! previous selection is kept for rollback, and user installations are never modified.
//!
//! Layout under the data folder (`%LOCALAPPDATA%\Pano360`, or `Pano360-data` next to the exe):
//!   engines/state.json                              active and previous engine
//!   engines/RawTherapee/<version>/x64/…             extracted managed release
//!   engines/RawTherapee/<version>/settings, cache   RT_SETTINGS / RT_CACHE for that version
//!   engines/RawTherapee/external/settings, cache    the same for a user installation
//!   engines/.staging-*                              downloads in progress (removed afterwards)

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// An approved engine release (compiled into the app).
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Manifest {
    pub engine: String,
    pub version: String,
    pub platform: String,
    pub url: String,
    pub archive_bytes: u64,
    pub unpacked_bytes: u64,
    pub sha256: String,
    /// Path of `rawtherapee-cli.exe` inside the archive.
    pub executable: String,
    /// Processing profiles tested with this release.
    pub profile_set: String,
    pub stitch_model: String,
    pub license: String,
    pub source: String,
}

#[derive(Deserialize)]
struct ManifestFile {
    engines: Vec<Manifest>,
}

/// Approved releases, oldest first; the last one is recommended.
pub fn approved() -> Vec<Manifest> {
    serde_json::from_str::<ManifestFile>(include_str!("../assets/raw/engines.json")).map(|f| f.engines).unwrap_or_default()
}

pub fn recommended() -> Manifest {
    approved().pop().expect("assets/raw/engines.json lists at least one engine")
}

/// Which engine is selected.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Choice {
    Managed { version: String },
    External { path: PathBuf, version: String },
}

#[derive(Serialize, Deserialize, Default, Debug)]
struct State {
    active: Option<Choice>,
    previous: Option<Choice>,
}

/// A usable engine.
#[derive(Clone, Debug, PartialEq)]
pub struct Engine {
    pub exe: PathBuf,
    pub version: String,
    /// Downloaded and managed by Pano360 (otherwise the person's own installation).
    pub managed: bool,
}

impl Engine {
    /// The version was tested with Pano360's profiles.
    pub fn tested(&self) -> bool {
        approved().iter().any(|m| m.version == self.version)
    }

    /// Folder holding this engine's own RT_SETTINGS and RT_CACHE (never the person's settings).
    fn state_dir(&self) -> PathBuf {
        if self.managed {
            engines_dir().join("RawTherapee").join(&self.version)
        } else {
            engines_dir().join("RawTherapee").join("external")
        }
    }

    /// A silent background command for `rawtherapee-cli.exe` with isolated settings and cache.
    pub fn command(&self) -> Command {
        let base = self.state_dir();
        let (settings, cache) = (base.join("settings"), base.join("cache"));
        let _ = std::fs::create_dir_all(&settings);
        let _ = std::fs::create_dir_all(&cache);
        let mut c = Command::new(&self.exe);
        c.env("RT_SETTINGS", settings).env("RT_CACHE", cache).stdin(Stdio::null());
        if let Some(dir) = self.exe.parent() {
            c.current_dir(dir);
        }
        no_window(&mut c);
        c
    }
}

#[cfg(windows)]
fn no_window(c: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    c.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn no_window(_: &mut Command) {}

/// Pano360's private data folder: `PANO360_DATA` if set, `Pano360-data` next to the executable
/// (portable mode) if it exists, else `%LOCALAPPDATA%\Pano360`.
pub fn data_root() -> PathBuf {
    // Explicit override (tests, or a custom location).
    if let Some(d) = std::env::var_os("PANO360_DATA").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("Pano360-data"))) {
        if dir.is_dir() {
            return dir;
        }
    }
    std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Pano360")
}

pub fn engines_dir() -> PathBuf {
    data_root().join("engines")
}

fn state_path() -> PathBuf {
    engines_dir().join("state.json")
}

fn load_state() -> State {
    std::fs::read_to_string(state_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save_state(s: &State) -> Result<(), String> {
    let p = state_path();
    std::fs::create_dir_all(engines_dir()).map_err(|e| e.to_string())?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(s).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| format!("Could not save the engine selection: {e}"))
}

/// Folder of a managed release.
pub fn managed_dir(version: &str) -> PathBuf {
    engines_dir().join("RawTherapee").join(version).join("x64")
}

fn managed_exe(version: &str) -> Option<PathBuf> {
    let m = approved().into_iter().find(|m| m.version == version)?;
    Some(managed_dir(version).join(&m.executable))
}

fn resolve(c: &Choice) -> Option<Engine> {
    match c {
        Choice::Managed { version } => {
            let exe = managed_exe(version)?;
            exe.is_file().then(|| Engine { exe, version: version.clone(), managed: true })
        }
        Choice::External { path, version } => path.is_file().then(|| Engine { exe: path.clone(), version: version.clone(), managed: false }),
    }
}

/// The selected engine, if it is still there.
pub fn active() -> Option<Engine> {
    load_state().active.as_ref().and_then(resolve)
}

/// The engine used before the current one (for rollback), if it is still there.
pub fn previous() -> Option<Engine> {
    let s = load_state();
    s.previous.as_ref().filter(|p| Some(*p) != s.active.as_ref()).and_then(resolve)
}

/// An approved release newer than the active managed engine (offered, never installed silently).
pub fn update_available() -> Option<Manifest> {
    let a = active()?;
    let rec = recommended();
    (a.managed && a.version != rec.version && approved().iter().position(|m| m.version == a.version) < approved().iter().position(|m| m.version == rec.version))
        .then_some(rec)
}

fn activate(choice: Choice) -> Result<Engine, String> {
    let engine = resolve(&choice).ok_or("The engine is missing after installation.")?;
    let mut s = load_state();
    if s.active.as_ref() != Some(&choice) {
        s.previous = s.active.take();
        s.active = Some(choice);
    }
    save_state(&s)?;
    Ok(engine)
}

/// Switch back to the previous engine.
pub fn rollback() -> Result<Engine, String> {
    let mut s = load_state();
    let prev = s.previous.clone().ok_or("There is no previous engine.")?;
    let engine = resolve(&prev).ok_or("The previous engine is no longer available.")?;
    s.previous = s.active.take();
    s.active = Some(prev);
    save_state(&s)?;
    Ok(engine)
}

/// Stop using any engine (downloaded files stay until removed).
pub fn deactivate() -> Result<(), String> {
    let mut s = load_state();
    if let Some(a) = s.active.take() {
        s.previous = Some(a);
    }
    save_state(&s)
}

/// Run `rawtherapee-cli.exe` without arguments and read its version.
pub fn probe(exe: &Path) -> Result<String, String> {
    if !exe.is_file() {
        return Err(format!("{} does not exist.", exe.display()));
    }
    let name = exe.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if name != "rawtherapee-cli.exe" && name != "rawtherapee-cli" {
        return Err("Please choose rawtherapee-cli.exe (the command-line program in the RawTherapee folder).".into());
    }
    let mut c = Command::new(exe);
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(dir) = exe.parent() {
        c.current_dir(dir);
    }
    no_window(&mut c);
    let mut child = c.spawn().map_err(|e| format!("Could not start {}: {e}", exe.display()))?;
    let start = Instant::now();
    loop {
        if child.try_wait().map_err(|e| e.to_string())?.is_some() {
            break;
        }
        if start.elapsed() > Duration::from_secs(30) {
            let _ = child.kill();
            return Err("rawtherapee-cli.exe did not answer within 30 s.".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut out = String::new();
    if let Some(mut s) = child.stdout.take() {
        let _ = s.read_to_string(&mut out);
    }
    if let Some(mut s) = child.stderr.take() {
        let _ = s.read_to_string(&mut out);
    }
    parse_version(&out).ok_or_else(|| "This program did not identify itself as RawTherapee's command-line tool.".into())
}

fn parse_version(out: &str) -> Option<String> {
    let line = out.lines().find(|l| l.contains("RawTherapee, version"))?;
    let v = line.split("version").nth(1)?.trim().trim_end_matches(", command line.").split(',').next()?.trim();
    (!v.is_empty()).then(|| v.to_string())
}

/// RawTherapee installations found in the usual places (not modified, only listed).
pub fn find_existing() -> Vec<(PathBuf, String)> {
    let mut roots: Vec<PathBuf> = ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"]
        .iter()
        .filter_map(|v| std::env::var_os(v).map(PathBuf::from))
        .collect();
    if let Some(l) = std::env::var_os("LOCALAPPDATA") {
        roots.push(PathBuf::from(l).join("Programs"));
    }
    let mut found: Vec<PathBuf> = Vec::new();
    for r in roots {
        let Ok(rd) = std::fs::read_dir(&r) else { continue };
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_ascii_lowercase();
            if !n.starts_with("rawtherapee") {
                continue;
            }
            let p = e.path();
            let direct = p.join("rawtherapee-cli.exe");
            if direct.is_file() {
                found.push(direct);
            }
            // Versioned subfolders, e.g. "RawTherapee\5.13\rawtherapee-cli.exe".
            for sub in std::fs::read_dir(&p).into_iter().flatten().flatten() {
                let c = sub.path().join("rawtherapee-cli.exe");
                if c.is_file() {
                    found.push(c);
                }
            }
        }
    }
    found.sort();
    found.dedup();
    let managed = engines_dir();
    found.into_iter().filter(|p| !p.starts_with(&managed)).filter_map(|p| probe(&p).ok().map(|v| (p, v))).collect()
}

/// Use the person's own installation (never changed by Pano360).
pub fn use_external(exe: &Path) -> Result<Engine, String> {
    let version = probe(exe)?;
    activate(Choice::External { path: exe.to_path_buf(), version })
}

/// Install progress.
#[derive(Clone, Debug)]
pub enum Progress {
    Downloading { done: u64, total: u64 },
    Verifying,
    Extracting { done: u64, total: u64 },
    Testing,
}

struct Staging(PathBuf);

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Download, verify, extract, test and activate an approved release. On any failure (or
/// cancellation) the staging folder is removed and the current selection stays as it was.
pub fn install(m: &Manifest, progress: &dyn Fn(Progress), cancel: &AtomicBool) -> Result<Engine, String> {
    if !approved().contains(m) {
        return Err("This engine version is not approved by this Pano360 release.".into());
    }
    let target = managed_dir(&m.version);
    // Already installed and working: just select it.
    if let Some(exe) = managed_exe(&m.version).filter(|e| e.is_file()) {
        if probe(&exe).ok().as_deref() == Some(m.version.as_str()) {
            return activate(Choice::Managed { version: m.version.clone() });
        }
    }
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let staging = Staging(engines_dir().join(format!(".staging-{}-{stamp}", std::process::id())));
    std::fs::create_dir_all(&staging.0).map_err(|e| format!("Could not create {}: {e}", staging.0.display()))?;
    let archive = staging.0.join("engine.zip");
    download(m, &archive, progress, cancel)?;
    progress(Progress::Verifying);
    extract(m, &archive, &staging.0.join("x64"), progress, cancel)?;
    let _ = std::fs::remove_file(&archive);
    progress(Progress::Testing);
    let exe = staging.0.join("x64").join(&m.executable);
    let v = probe(&exe)?;
    if v != m.version {
        return Err(format!("The downloaded program reports version {v}, expected {}.", m.version));
    }
    render_test(&exe, &staging.0)?;
    if cancel.load(Ordering::Relaxed) {
        return Err("Cancelled.".into());
    }
    // Move into place: replace a broken earlier copy of the same version only.
    if target.exists() {
        std::fs::remove_dir_all(&target).map_err(|e| format!("Could not replace {}: {e}", target.display()))?;
    }
    std::fs::create_dir_all(target.parent().unwrap_or(&target)).map_err(|e| e.to_string())?;
    std::fs::rename(staging.0.join("x64"), &target).map_err(|e| format!("Could not move the engine into place: {e}"))?;
    activate(Choice::Managed { version: m.version.clone() })
}

fn download(m: &Manifest, to: &Path, progress: &dyn Fn(Progress), cancel: &AtomicBool) -> Result<(), String> {
    let tls = native_tls::TlsConnector::new().map_err(|e| format!("Secure connection not available: {e}"))?;
    let agent = ureq::AgentBuilder::new()
        .tls_connector(std::sync::Arc::new(tls))
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(60))
        .user_agent(concat!("Pano360/", env!("CARGO_PKG_VERSION")))
        .build();
    let resp = agent.get(&m.url).call().map_err(|e| format!("Download failed: {e}"))?;
    if let Some(len) = resp.header("Content-Length").and_then(|v| v.parse::<u64>().ok()) {
        if len != m.archive_bytes {
            return Err(format!("The server offers {len} bytes, but the approved file has {} bytes. Nothing was installed.", m.archive_bytes));
        }
    }
    let mut r = resp.into_reader().take(m.archive_bytes + 1);
    let mut f = std::fs::File::create(to).map_err(|e| e.to_string())?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut done = 0u64;
    let mut last = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled.".into());
        }
        let n = r.read(&mut buf).map_err(|e| format!("Download interrupted: {e}"))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        f.write_all(&buf[..n]).map_err(|e| format!("Could not write the download: {e}"))?;
        done += n as u64;
        if last.elapsed() > Duration::from_millis(100) {
            progress(Progress::Downloading { done, total: m.archive_bytes });
            last = Instant::now();
        }
    }
    progress(Progress::Downloading { done, total: m.archive_bytes });
    f.flush().map_err(|e| e.to_string())?;
    if done != m.archive_bytes {
        return Err(format!("The download has {done} bytes, expected {}. Nothing was installed.", m.archive_bytes));
    }
    let digest: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if !digest.eq_ignore_ascii_case(&m.sha256) {
        return Err("The downloaded file does not match the approved SHA-256 checksum. Nothing was installed.".into());
    }
    Ok(())
}

/// Extract with checks: no absolute or `..` paths, no links, and no more than the approved size.
fn extract(m: &Manifest, archive: &Path, to: &Path, progress: &dyn Fn(Progress), cancel: &AtomicBool) -> Result<(), String> {
    let f = std::fs::File::open(archive).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| format!("The archive cannot be read: {e}"))?;
    let limit = m.unpacked_bytes + m.unpacked_bytes / 50;
    let mut done = 0u64;
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    for i in 0..z.len() {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled.".into());
        }
        let mut e = z.by_index(i).map_err(|e| format!("The archive cannot be read: {e}"))?;
        let rel = e.enclosed_name().ok_or_else(|| format!("Unsafe path in the archive: {}", e.name()))?;
        if e.is_symlink() {
            return Err(format!("The archive contains a link ({}), which is not allowed.", e.name()));
        }
        let out = to.join(&rel);
        if e.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        done += e.size();
        if done > limit {
            return Err("The archive expands to more than the approved size.".into());
        }
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let mut w = std::fs::File::create(&out).map_err(|err| format!("Could not write {}: {err}", out.display()))?;
        let size = e.size();
        let n = std::io::copy(&mut (&mut e).take(size + 1), &mut w).map_err(|err| format!("Could not extract {}: {err}", rel.display()))?;
        if n != size {
            return Err(format!("{} has an unexpected size in the archive.", rel.display()));
        }
        if i % 50 == 0 {
            progress(Progress::Extracting { done, total: m.unpacked_bytes });
        }
    }
    progress(Progress::Extracting { done, total: m.unpacked_bytes });
    Ok(())
}

/// Develop a tiny JPEG with the default profile to make sure the engine runs on this PC.
fn render_test(exe: &Path, dir: &Path) -> Result<(), String> {
    let input = dir.join("render-test.jpg");
    let output = dir.join("render-test-out.jpg");
    let img = image::RgbImage::from_fn(32, 32, |x, y| image::Rgb([(x * 8) as u8, (y * 8) as u8, 128]));
    img.save(&input).map_err(|e| e.to_string())?;
    let profile = dir.join("render-test.pp3");
    std::fs::write(&profile, crate::rawjob::default_profile().pp3).map_err(|e| e.to_string())?;
    // Throwaway settings and cache folders inside the staging folder.
    let mut c = Command::new(exe);
    c.env("RT_SETTINGS", dir.join("rt-settings")).env("RT_CACHE", dir.join("rt-cache")).stdin(Stdio::null());
    if let Some(d) = exe.parent() {
        c.current_dir(d);
    }
    no_window(&mut c);
    c.arg("-o").arg(&output).arg("-j90").arg("-Y").arg("-p").arg(&profile).arg("-c").arg(&input);
    c.stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = c.spawn().map_err(|e| format!("The engine does not start: {e}"))?;
    let start = Instant::now();
    loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            if !s.success() {
                return Err(format!("The engine's test development failed ({s})."));
            }
            break;
        }
        if start.elapsed() > Duration::from_secs(120) {
            let _ = child.kill();
            return Err("The engine's test development did not finish within 2 minutes.".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    image::open(&output).map_err(|_| "The engine's test development produced no readable image.".to_string())?;
    Ok(())
}

/// Managed versions present on disk.
pub fn installed_versions() -> Vec<String> {
    approved().into_iter().filter(|m| managed_exe(&m.version).map(|p| p.is_file()).unwrap_or(false)).map(|m| m.version).collect()
}

/// Delete managed versions that are neither active nor kept for rollback.
pub fn remove_unused() -> Result<usize, String> {
    let s = load_state();
    let keep: Vec<String> = [&s.active, &s.previous]
        .iter()
        .filter_map(|c| match c {
            Some(Choice::Managed { version }) => Some(version.clone()),
            _ => None,
        })
        .collect();
    let mut n = 0;
    for v in installed_versions() {
        if !keep.contains(&v) {
            std::fs::remove_dir_all(engines_dir().join("RawTherapee").join(&v)).map_err(|e| e.to_string())?;
            n += 1;
        }
    }
    // Leftover staging folders from an interrupted download.
    for e in std::fs::read_dir(engines_dir()).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with(".staging-") {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_is_pinned() {
        let m = recommended();
        assert_eq!(m.version, "5.13");
        assert_eq!(m.sha256.len(), 64);
        assert!(m.url.starts_with("https://github.com/RawTherapee/RawTherapee/releases/download/"));
        assert!(m.executable.ends_with("rawtherapee-cli.exe"));
    }

    #[test]
    fn version_line_is_parsed() {
        assert_eq!(parse_version("RawTherapee, version 5.13, command line.\nTerminating without anything to do.\n").as_deref(), Some("5.13"));
        assert_eq!(parse_version("RawTherapee, version 5.12-rc1, command line.").as_deref(), Some("5.12-rc1"));
        assert_eq!(parse_version("something else"), None);
    }
}
