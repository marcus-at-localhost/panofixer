//! Optional AI fill for Retouch: a small image inpainting model (about 30 MB), downloaded on demand
//! from a pinned address, checked against its SHA-256 checksum, and run on the CPU with a
//! pure-Rust inference engine (no extra runtime to install). Nothing is downloaded until the person
//! asks for it; the model stays in Pano360's private data folder and can be removed again.

use crate::rawengine;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tract_onnx::prelude::*;

/// Model credit shown in the app (MIT license requires the copyright notice).
pub const MODEL_CREDIT: &str = "MI-GAN inpainting model · MIT License · Copyright (c) 2024 Picsart AI Research (PAIR)";
/// Pinned revision of the published model file.
pub const MODEL_URL: &str = "https://huggingface.co/andraniksargsyan/migan/resolve/406830d0fa60666da0071c342ad2fbc8f30c5c64/migan.onnx";
pub const MODEL_BYTES: u64 = 29_546_882;
pub const MODEL_SHA256: &str = "593eba0b7e04730f1b61c0a3cbca68d97d8d6a7ff5c6a44a7b9d7fcd880fc5ae";
/// The model works on square pictures of this size.
pub const SIZE: usize = 512;

pub fn path() -> PathBuf {
    rawengine::data_root().join("models").join("retouch-migan-512.onnx")
}

pub fn installed() -> bool {
    std::fs::metadata(path()).map(|m| m.len() == MODEL_BYTES).unwrap_or(false)
}

/// Download progress: bytes done, bytes total.
pub fn install(progress: &dyn Fn(u64, u64), cancel: &AtomicBool) -> Result<(), String> {
    let target = path();
    let dir = target.parent().ok_or("no data folder")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    let part = target.with_extension("part");
    let res = (|| -> Result<(), String> {
        let tls = native_tls::TlsConnector::new().map_err(|e| format!("Secure connection not available: {e}"))?;
        let agent = ureq::AgentBuilder::new()
            .tls_connector(Arc::new(tls))
            .timeout_connect(Duration::from_secs(20))
            .timeout_read(Duration::from_secs(60))
            .user_agent(concat!("Pano360/", env!("CARGO_PKG_VERSION")))
            .build();
        let resp = agent.get(MODEL_URL).call().map_err(|e| format!("Download failed: {e}"))?;
        if let Some(len) = resp.header("Content-Length").and_then(|v| v.parse::<u64>().ok()) {
            if len != MODEL_BYTES {
                return Err(format!("The server offers {len} bytes, but the approved model has {MODEL_BYTES} bytes. Nothing was installed."));
            }
        }
        let mut r = resp.into_reader().take(MODEL_BYTES + 1);
        let mut f = std::fs::File::create(&part).map_err(|e| e.to_string())?;
        let mut h = Sha256::new();
        let mut buf = vec![0u8; 1 << 20];
        let mut done = 0u64;
        let mut last = Instant::now();
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err("Canceled.".into());
            }
            let n = r.read(&mut buf).map_err(|e| format!("Download interrupted: {e}"))?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
            f.write_all(&buf[..n]).map_err(|e| format!("Could not write the download: {e}"))?;
            done += n as u64;
            if last.elapsed() > Duration::from_millis(100) {
                progress(done, MODEL_BYTES);
                last = Instant::now();
            }
        }
        progress(done, MODEL_BYTES);
        f.flush().map_err(|e| e.to_string())?;
        drop(f);
        if done != MODEL_BYTES {
            return Err(format!("The download has {done} bytes, expected {MODEL_BYTES}. Nothing was installed."));
        }
        let digest: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if !digest.eq_ignore_ascii_case(MODEL_SHA256) {
            return Err("The downloaded model does not match the approved SHA-256 checksum. Nothing was installed.".into());
        }
        std::fs::rename(&part, &target).map_err(|e| format!("Could not move the model into place: {e}"))
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    res
}

pub fn remove() -> Result<(), String> {
    *LOADED.lock().unwrap() = None;
    match std::fs::remove_file(path()) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Could not remove the model: {e}")),
    }
}

type Plan = Arc<TypedRunnableModel>;

/// The prepared model (loaded once per session on first use).
static LOADED: Mutex<Option<Plan>> = Mutex::new(None);

fn load() -> Result<Plan, String> {
    if let Some(p) = LOADED.lock().unwrap().as_ref() {
        return Ok(p.clone());
    }
    let p = path();
    let bytes = std::fs::read(&p).map_err(|_| "The AI model is not installed. Download it in the Retouch section.".to_string())?;
    let digest: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    if !digest.eq_ignore_ascii_case(MODEL_SHA256) {
        return Err("The AI model file is damaged. Remove it and download it again.".into());
    }
    let plan = tract_onnx::onnx()
        .model_for_read(&mut std::io::Cursor::new(bytes))
        .and_then(|m| m.with_input_fact(0, u8::fact([1, 3, SIZE, SIZE]).into()))
        .and_then(|m| m.with_input_fact(1, u8::fact([1, 1, SIZE, SIZE]).into()))
        .and_then(|m| m.into_optimized())
        .and_then(|m| m.into_runnable())
        .map_err(|e| format!("The AI model could not be prepared: {e}"))?;
    let plan: Plan = plan;
    *LOADED.lock().unwrap() = Some(plan.clone());
    Ok(plan)
}

/// Fill a SIZE × SIZE RGB picture: `keep` marks the pixels to keep (false = fill).
pub fn inpaint(rgb: &[u8], keep: &[bool]) -> Result<Vec<u8>, String> {
    let n = SIZE * SIZE;
    if rgb.len() != n * 3 || keep.len() != n {
        return Err("internal: wrong picture size for the AI model".into());
    }
    let plan = load()?;
    let mut planar = vec![0u8; n * 3];
    for i in 0..n {
        for c in 0..3 {
            planar[c * n + i] = rgb[i * 3 + c];
        }
    }
    let mask: Vec<u8> = keep.iter().map(|&k| if k { 255 } else { 0 }).collect();
    let image = Tensor::from_shape::<u8>(&[1, 3, SIZE, SIZE], &planar).map_err(|e| e.to_string())?;
    let mask = Tensor::from_shape::<u8>(&[1, 1, SIZE, SIZE], &mask).map_err(|e| e.to_string())?;
    let out = plan.run(tvec!(image.into(), mask.into())).map_err(|e| format!("The AI fill failed: {e}"))?;
    let t = out[0].clone().into_tensor();
    let v = t.to_plain_array_view::<u8>().map_err(|e| e.to_string())?;
    let o = v.as_slice().ok_or("internal: unexpected AI output layout")?;
    if o.len() != n * 3 {
        return Err("internal: unexpected AI output size".into());
    }
    let mut res = vec![0u8; n * 3];
    for i in 0..n {
        for c in 0..3 {
            res[i * 3 + c] = o[c * n + i];
        }
    }
    Ok(res)
}
