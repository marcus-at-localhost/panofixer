//! Optional AI fill for Retouch with two local inpainting models, each downloaded on demand from a
//! pinned address, checked against its SHA-256 checksum, and run on the CPU with a pure-Rust
//! inference engine (no extra runtime to install):
//! - **LaMa** (about 208 MB): best at continuing lines, edges and structures; about 12–15 s per pass.
//! - **Small** (MI-GAN, about 30 MB): much faster, softer on structures.
//! Both work on 512 x 512 squares. A prepared model is shared, so several fills (a crop-wide pass
//! and native-resolution tiles) can run together. Nothing is downloaded until the person asks for
//! it; the models stay in Pano360's private data folder and can be removed again one by one.

use crate::rawengine;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tract_onnx::prelude::*;

/// Both models work on square pictures of this size.
pub const SIZE: usize = 512;

/// The optional AI models.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Model {
    /// Big-LaMa, fp32, inputs 0..1 float image and a float mask (1 = hole).
    Lama,
    /// MI-GAN, u8 image and a u8 mask (255 = keep).
    Small,
}

impl Model {
    fn index(self) -> usize {
        self as usize
    }

    /// Short name used on buttons and in messages.
    pub fn name(self) -> &'static str {
        match self {
            Model::Lama => "LaMa AI",
            Model::Small => "Small AI",
        }
    }

    /// Model credit shown in the app (license attribution).
    pub fn credit(self) -> &'static str {
        match self {
            Model::Lama => "LaMa inpainting model (Big-LaMa; ONNX port by Carve-Photos) · Apache License 2.0",
            Model::Small => "MI-GAN inpainting model · MIT License · Copyright (c) 2024 Picsart AI Research (PAIR)",
        }
    }

    /// Pinned revision of the published model file.
    fn url(self) -> &'static str {
        match self {
            Model::Lama => "https://huggingface.co/Carve/LaMa-ONNX/resolve/c3c0c9e468934d62e79c329e35d82dd09ff8c444/lama_fp32.onnx",
            Model::Small => "https://huggingface.co/andraniksargsyan/migan/resolve/406830d0fa60666da0071c342ad2fbc8f30c5c64/migan.onnx",
        }
    }

    pub fn bytes(self) -> u64 {
        match self {
            Model::Lama => 208_044_816,
            Model::Small => 29_546_882,
        }
    }

    fn sha256(self) -> &'static str {
        match self {
            Model::Lama => "1faef5301d78db7dda502fe59966957ec4b79dd64e16f03ed96913c7a4eb68d6",
            Model::Small => "593eba0b7e04730f1b61c0a3cbca68d97d8d6a7ff5c6a44a7b9d7fcd880fc5ae",
        }
    }

    fn file_name(self) -> &'static str {
        match self {
            Model::Lama => "retouch-lama-512.onnx",
            Model::Small => "retouch-migan-512.onnx",
        }
    }

    /// Download size in whole MB for labels.
    pub fn mb(self) -> u64 {
        (self.bytes() as f64 / 1e6).round() as u64
    }
}

pub fn path(model: Model) -> PathBuf {
    rawengine::data_root().join("models").join(model.file_name())
}

pub fn installed(model: Model) -> bool {
    std::fs::metadata(path(model)).map(|m| m.len() == model.bytes()).unwrap_or(false)
}

/// Download progress: bytes done, bytes total.
pub fn install(model: Model, progress: &dyn Fn(u64, u64), cancel: &AtomicBool) -> Result<(), String> {
    let (url, total, sha) = (model.url(), model.bytes(), model.sha256());
    let target = path(model);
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
        let resp = agent.get(url).call().map_err(|e| format!("Download failed: {e}"))?;
        if let Some(len) = resp.header("Content-Length").and_then(|v| v.parse::<u64>().ok()) {
            if len != total {
                return Err(format!("The server offers {len} bytes, but the approved model has {total} bytes. Nothing was installed."));
            }
        }
        let mut r = resp.into_reader().take(total + 1);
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
                progress(done, total);
                last = Instant::now();
            }
        }
        progress(done, total);
        f.flush().map_err(|e| e.to_string())?;
        drop(f);
        if done != total {
            return Err(format!("The download has {done} bytes, expected {total}. Nothing was installed."));
        }
        let digest: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if !digest.eq_ignore_ascii_case(sha) {
            return Err("The downloaded model does not match the approved SHA-256 checksum. Nothing was installed.".into());
        }
        std::fs::rename(&part, &target).map_err(|e| format!("Could not move the model into place: {e}"))
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    res
}

pub fn remove(model: Model) -> Result<(), String> {
    LOADED.lock().unwrap()[model.index()] = None;
    match std::fs::remove_file(path(model)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Could not remove the model: {e}")),
    }
}

type Plan = Arc<TypedRunnableModel>;

/// The prepared models (each loaded once per session on first use). Concurrent fills share them.
static LOADED: Mutex<[Option<Plan>; 2]> = Mutex::new([None, None]);

/// Load and optimize a model once before several fills run at the same time.
pub fn prepare(model: Model) -> Result<(), String> {
    load(model).map(|_| ())
}

fn load(model: Model) -> Result<Plan, String> {
    if let Some(p) = LOADED.lock().unwrap()[model.index()].as_ref() {
        return Ok(p.clone());
    }
    let name = model.name();
    let bytes = std::fs::read(path(model)).map_err(|_| format!("The {name} model is not installed. Download it in the Retouch section."))?;
    let digest: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    if !digest.eq_ignore_ascii_case(model.sha256()) {
        return Err(format!("The {name} model file is damaged. Remove it and download it again."));
    }
    let (image, mask) = match model {
        Model::Lama => (f32::fact([1, 3, SIZE, SIZE]), f32::fact([1, 1, SIZE, SIZE])),
        Model::Small => (u8::fact([1, 3, SIZE, SIZE]), u8::fact([1, 1, SIZE, SIZE])),
    };
    let plan = tract_onnx::onnx()
        .model_for_read(&mut std::io::Cursor::new(bytes))
        .and_then(|m| m.with_input_fact(0, image.into()))
        .and_then(|m| m.with_input_fact(1, mask.into()))
        .and_then(|m| m.into_optimized())
        .and_then(|m| m.into_runnable())
        .map_err(|e| format!("The {name} model could not be prepared: {e}"))?;
    let plan: Plan = plan;
    LOADED.lock().unwrap()[model.index()] = Some(plan.clone());
    Ok(plan)
}

/// Fill a SIZE × SIZE RGB picture: `keep` marks the pixels to keep (false = fill).
/// LaMa takes RGB in 0..1 (NCHW) and a float mask where 1 marks the hole and returns 0..255 RGB;
/// the small model takes u8 RGB (NCHW) and a u8 mask where 255 marks kept pixels and returns u8 RGB.
pub fn inpaint(model: Model, rgb: &[u8], keep: &[bool]) -> Result<Vec<u8>, String> {
    let n = SIZE * SIZE;
    if rgb.len() != n * 3 || keep.len() != n {
        return Err("internal: wrong picture size for the AI model".into());
    }
    let plan = load(model)?;
    let mut res = vec![0u8; n * 3];
    match model {
        Model::Lama => {
            let mut planar = vec![0f32; n * 3];
            for i in 0..n {
                for c in 0..3 {
                    planar[c * n + i] = rgb[i * 3 + c] as f32 / 255.0;
                }
            }
            let mask: Vec<f32> = keep.iter().map(|&k| if k { 0.0 } else { 1.0 }).collect();
            let image = Tensor::from_shape(&[1, 3, SIZE, SIZE], &planar).map_err(|e| e.to_string())?;
            let mask = Tensor::from_shape(&[1, 1, SIZE, SIZE], &mask).map_err(|e| e.to_string())?;
            let out = plan.run(tvec!(image.into(), mask.into())).map_err(|e| format!("The AI fill failed: {e}"))?;
            let t = out[0].clone().into_tensor();
            let v = t.to_plain_array_view::<f32>().map_err(|e| e.to_string())?;
            let o = v.as_slice().ok_or("internal: unexpected AI output layout")?;
            if o.len() != n * 3 {
                return Err("internal: unexpected AI output size".into());
            }
            // Some exports return 0..1 instead of 0..255; handle both.
            let scale = if o.iter().cloned().fold(f32::MIN, f32::max) <= 1.5 { 255.0 } else { 1.0 };
            for i in 0..n {
                for c in 0..3 {
                    res[i * 3 + c] = (o[c * n + i] * scale).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
        Model::Small => {
            // Hole pixels are blanked so the model cannot copy the object it should remove.
            let mut planar = vec![0u8; n * 3];
            for i in 0..n {
                if keep[i] {
                    for c in 0..3 {
                        planar[c * n + i] = rgb[i * 3 + c];
                    }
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
            for i in 0..n {
                for c in 0..3 {
                    res[i * 3 + c] = o[c * n + i];
                }
            }
        }
    }
    Ok(res)
}
