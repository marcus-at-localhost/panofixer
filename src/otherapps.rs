//! Other programs the person edits photos in: their list, starting one, and noticing when it saved.

use crate::jpeg::Jpeg;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// Time between two looks at a file that is open in another program.
pub const POLL: Duration = Duration::from_secs(1);

/// Windows: the program must be started as administrator.
const ELEVATION_REQUIRED: i32 = 740;

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct OtherApp {
    pub name: String,
    pub path: PathBuf,
}

fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Windows ignores upper and lower case in paths.
fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

impl OtherApp {
    /// The name for the menu; the file name if the person cleared it.
    pub fn label(&self) -> String {
        match self.name.trim() {
            "" => stem(&self.path),
            n => n.into(),
        }
    }

    pub fn installed(&self) -> bool {
        self.path.is_file()
    }
}

/// Adds a program, once.
pub fn add(list: &mut Vec<OtherApp>, exe: PathBuf) {
    if !list.iter().any(|a| same_path(&a.path, &exe)) {
        list.push(OtherApp { name: stem(&exe), path: exe });
    }
}

/// The program for the shortcut: the one used last, else the first.
pub fn preferred<'a>(list: &'a [OtherApp], last: Option<&Path>) -> Option<&'a OtherApp> {
    last.and_then(|p| list.iter().find(|a| same_path(&a.path, p))).or(list.first())
}

fn command(app: &OtherApp, photo: &Path) -> std::io::Result<Command> {
    // Not `canonicalize`: many programs cannot open the `\\?\` paths it returns.
    let photo = std::path::absolute(photo)?;
    let mut c = Command::new(&app.path);
    c.arg(photo);
    if let Some(dir) = app.path.parent().filter(|d| d.is_dir()) {
        c.current_dir(dir);
    }
    Ok(c)
}

/// Starts the program with the photo and does not wait: many programs hand the file to a window that is
/// already open and end at once.
pub fn launch(app: &OtherApp, photo: &Path) -> Result<(), String> {
    command(app, photo).and_then(|mut c| c.spawn()).map(|_| ()).map_err(|e| {
        if e.raw_os_error() == Some(ELEVATION_REQUIRED) {
            format!("{} needs administrator rights", app.label())
        } else {
            format!("Could not start {}: {e}", app.label())
        }
    })
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Stamp {
    len: u64,
    modified: SystemTime,
}

fn stamp_of(p: &Path) -> Option<Stamp> {
    let m = std::fs::metadata(p).ok()?;
    Some(Stamp { len: m.len(), modified: m.modified().ok()? })
}

/// Waits until a file stays the same for two checks.
#[derive(Default)]
struct Settle {
    last: Option<Stamp>,
    handled: Option<Stamp>,
}

impl Settle {
    fn check(&mut self, now: Option<Stamp>) -> bool {
        let settled = now.is_some() && now == self.last && now != self.handled;
        self.last = now;
        settled
    }

    fn handled(&mut self, s: Stamp) {
        self.handled = Some(s);
    }
}

fn is_finished_jpeg(p: &Path) -> bool {
    std::fs::read(p).ok().and_then(|b| Jpeg::parse(&b).ok()).is_some_and(|j| j.is_complete())
}

/// Looks at a file until it is dropped. It always reports the state it finds first, so nothing that
/// happened before the start is missed.
pub struct Watch {
    pub path: PathBuf,
    changes: Receiver<()>,
    stop: Arc<AtomicBool>,
}

impl Watch {
    /// `wake` runs after every report.
    pub fn start(path: PathBuf, wake: impl Fn() + Send + 'static) -> Watch {
        let (tx, changes) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (file, ended) = (path.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut settle = Settle::default();
            while !ended.load(Ordering::Relaxed) {
                let now = stamp_of(&file);
                if settle.check(now) && is_finished_jpeg(&file) {
                    if let Some(s) = now {
                        settle.handled(s);
                    }
                    if tx.send(()).is_err() {
                        return;
                    }
                    wake();
                }
                std::thread::sleep(POLL);
            }
        });
        Watch { path, changes, stop }
    }

    /// Whether the file has a new, finished state since the last call.
    pub fn seen(&self) -> bool {
        self.changes.try_iter().count() > 0
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn stamp(len: u64) -> Stamp {
        Stamp { len, modified: SystemTime::UNIX_EPOCH }
    }

    #[test]
    fn a_change_counts_after_two_equal_checks() {
        let mut s = Settle::default();
        let (a, b) = (stamp(1), stamp(2));
        assert!(!s.check(Some(a)));
        assert!(s.check(Some(a)));
        s.handled(a);
        assert!(!s.check(Some(a)));
        assert!(!s.check(None)); // replaced: missing for a moment
        assert!(!s.check(Some(b)));
        assert!(s.check(Some(b)));
        assert!(s.check(Some(b))); // not handled yet: tried again
    }

    #[test]
    fn the_photo_is_one_absolute_argument() {
        let app = OtherApp { name: "Editor".into(), path: r"C:\Apps\edit.exe".into() };
        let c = command(&app, Path::new("My Größe 1.jpg")).unwrap();
        let args: Vec<String> = c.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args.len(), 1);
        assert!(Path::new(&args[0]).is_absolute() && args[0].ends_with("My Größe 1.jpg"));
        assert!(!args[0].starts_with(r"\\?\"));
    }

    #[test]
    fn a_program_is_listed_once() {
        let mut l = Vec::new();
        add(&mut l, r"C:\Apps\Edit.exe".into());
        add(&mut l, r"c:\apps\edit.EXE".into());
        assert_eq!((l.len(), l[0].name.as_str()), (1, "Edit"));
        l[0].name = " ".into();
        assert_eq!(l[0].label(), "Edit");
    }

    #[test]
    fn a_missing_program_says_so() {
        let app = OtherApp { name: "Editor".into(), path: r"C:\none\edit.exe".into() };
        assert!(!app.installed());
        assert!(launch(&app, Path::new("x.jpg")).unwrap_err().starts_with("Could not start Editor"));
    }

    #[test]
    fn a_program_really_starts() {
        // A Windows tool that looks for the file and ends.
        let app = OtherApp { name: "Find".into(), path: r"C:\Windows\System32\where.exe".into() };
        assert!(app.installed());
        launch(&app, Path::new("no such photo.jpg")).unwrap();
    }

    #[test]
    fn the_shortcut_uses_the_last_program_still_listed() {
        let mut l = Vec::new();
        assert!(preferred(&l, None).is_none());
        add(&mut l, r"C:\a.exe".into());
        add(&mut l, r"C:\b.exe".into());
        assert_eq!(preferred(&l, Some(Path::new(r"C:\b.exe"))).unwrap().name, "b");
        assert_eq!(preferred(&l, Some(Path::new(r"C:\gone.exe"))).unwrap().name, "a");
        assert_eq!(preferred(&l, None).unwrap().name, "a");
    }

    #[test]
    fn an_unfinished_jpeg_is_not_reported() {
        let mut jpg = Vec::new();
        let img = image::RgbImage::from_fn(64, 32, |x, y| image::Rgb([x as u8, y as u8, 9]));
        img.write_to(&mut std::io::Cursor::new(&mut jpg), image::ImageFormat::Jpeg).unwrap();
        let dir = std::env::temp_dir().join(format!("pano360-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("photo.jpg");
        std::fs::write(&p, &jpg[..jpg.len() - 40]).unwrap();
        let w = Watch::start(p.clone(), || {});
        std::thread::sleep(POLL * 3);
        assert!(!w.seen());
        std::fs::write(&p, &jpg).unwrap();
        let t = Instant::now();
        while !w.seen() {
            assert!(t.elapsed() < POLL * 4, "the finished file was not reported");
            std::thread::sleep(Duration::from_millis(50));
        }
        drop(w);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
