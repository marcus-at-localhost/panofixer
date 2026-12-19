//! Publishing to Google Street View with the Street View Publish API.
//!
//! - Sign-in: OAuth 2.0 for installed apps – the browser opens Google's consent page, Google
//!   redirects to a one-time listener on 127.0.0.1, the code is exchanged with PKCE.
//! - The person supplies their own OAuth client ("Desktop app") from their Google Cloud project.
//! - Client and refresh token live in %APPDATA%\Pano360\google-account.json (private per user),
//!   never next to the photos or in the program folder.
//! - Upload: photo:startUpload → raw bytes to the upload URL → photo (pose + capture time).
//! - Afterwards the returned photo ID is written into the file's XMP (see svmark.rs).

use crate::svmark::Marker;
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const SCOPE: &str = "https://www.googleapis.com/auth/streetviewpublish";
const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const REVOKE_URL: &str = "https://oauth2.googleapis.com/revoke";
const API: &str = "https://streetviewpublish.googleapis.com/v1";

/// Pages of the Google Cloud console used in the setup steps.
pub const CONSOLE_NEW_PROJECT: &str = "https://console.cloud.google.com/projectcreate";
pub const CONSOLE_ENABLE_API: &str = "https://console.cloud.google.com/apis/library/streetviewpublish.googleapis.com";
pub const CONSOLE_CONSENT: &str = "https://console.cloud.google.com/apis/credentials/consent";
pub const CONSOLE_NEW_CLIENT: &str = "https://console.cloud.google.com/apis/credentials/oauthclient";

/// Google's guidance for 360° photos (megapixels); smaller photos may be rejected.
pub const MIN_MEGAPIXELS: f64 = 7.5;

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
pub struct Account {
    pub client_id: String,
    pub client_secret: String,
    /// Empty until the person signed in.
    #[serde(default)]
    pub refresh_token: String,
    /// Shown in the panel ("Signed in on …").
    #[serde(default)]
    pub signed_in_at: Option<u64>,
}

impl Account {
    pub fn has_client(&self) -> bool {
        !self.client_id.trim().is_empty()
    }
    pub fn signed_in(&self) -> bool {
        self.has_client() && !self.refresh_token.is_empty()
    }
}

/// %APPDATA%\Pano360 (falls back to the temp folder if APPDATA is missing).
pub fn data_dir() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Pano360")
}

fn account_path() -> PathBuf {
    data_dir().join("google-account.json")
}

fn history_path() -> PathBuf {
    data_dir().join("streetview-history.json")
}

pub fn load_account() -> Account {
    std::fs::read(account_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save_account(a: &Account) -> Result<(), String> {
    std::fs::create_dir_all(data_dir()).map_err(|e| e.to_string())?;
    let json = serde_json::to_vec_pretty(a).map_err(|e| e.to_string())?;
    std::fs::write(account_path(), json).map_err(|e| format!("Could not store the Google account: {e}"))
}

/// Read client_id / client_secret from the JSON file the Cloud console offers for download.
pub fn parse_client_json(text: &str) -> Result<(String, String), String> {
    let v: serde_json::Value = serde_json::from_str(text).map_err(|_| "This is not a Google client JSON file.".to_string())?;
    let c = v.get("installed").or_else(|| v.get("web")).unwrap_or(&v);
    let id = c.get("client_id").and_then(|x| x.as_str()).unwrap_or_default();
    let secret = c.get("client_secret").and_then(|x| x.as_str()).unwrap_or_default();
    if id.is_empty() {
        return Err("No client_id in this file. Download the JSON of a \"Desktop app\" OAuth client.".into());
    }
    if v.get("web").is_some() {
        return Err("This is a \"Web application\" client. Create one of type \"Desktop app\" instead.".into());
    }
    Ok((id.to_string(), secret.to_string()))
}

/// One published photo, remembered so the same file isn't uploaded twice by accident.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Published {
    pub file: String,
    pub size: u64,
    pub photo_id: String,
    pub share_link: String,
    pub at: u64,
}

pub fn load_history() -> Vec<Published> {
    std::fs::read(history_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn add_history(p: Published) {
    let mut h = load_history();
    h.push(p);
    let _ = std::fs::create_dir_all(data_dir());
    if let Ok(json) = serde_json::to_vec_pretty(&h) {
        let _ = std::fs::write(history_path(), json);
    }
}

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Messages from the background work to the window.
pub enum Msg {
    Progress(String),
    SignedIn(Account),
    /// The upload worked; the second part says whether the ID was written into the file.
    Published(Published, Result<Marker, String>),
    Failed(String),
}

fn agent() -> Result<ureq::Agent, String> {
    let tls = native_tls::TlsConnector::new().map_err(|e| format!("Secure connection not available: {e}"))?;
    Ok(ureq::AgentBuilder::new()
        .tls_connector(Arc::new(tls))
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(120))
        .timeout_write(Duration::from_secs(600))
        .build())
}

pub fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                    out.push(v);
                    i += 2;
                } else {
                    out.push(b'%');
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Query parameters of the first line of an HTTP request ("GET /?code=…&state=… HTTP/1.1").
pub fn query_params(request_line: &str) -> Vec<(String, String)> {
    let target = request_line.split_whitespace().nth(1).unwrap_or("");
    let q = target.split_once('?').map(|(_, q)| q).unwrap_or("");
    q.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (percent_decode(k), percent_decode(v))
        })
        .collect()
}

fn random_token(bytes: usize) -> Result<String, String> {
    let mut b = vec![0u8; bytes];
    getrandom::getrandom(&mut b).map_err(|e| e.to_string())?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b))
}

/// PKCE S256 challenge for `verifier` (RFC 7636).
pub fn pkce_challenge(verifier: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn google_error(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, resp) => {
            let body = resp.into_string().unwrap_or_default();
            let v: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
            let msg = v["error"]["message"]
                .as_str()
                .or_else(|| v["error_description"].as_str())
                .or_else(|| v["error"].as_str())
                .unwrap_or("")
                .to_string();
            let hint = if body.contains("SERVICE_DISABLED") || body.contains("has not been used in project") {
                " → Turn on the Street View Publish API in your Google Cloud project (step 2 of the setup)."
            } else if body.contains("invalid_grant") || code == 401 {
                " → Sign in again."
            } else if body.contains("invalid_client") {
                " → Check the Client ID and secret (setup step 4)."
            } else {
                ""
            };
            format!("Google answered {code}: {msg}{hint}")
        }
        ureq::Error::Transport(t) => format!("No connection to Google: {t}"),
    }
}

/// Browser sign-in. Blocks until the person finished in the browser, cancelled, or 5 minutes passed.
pub fn sign_in(mut account: Account, cancel: Arc<AtomicBool>, tx: &Sender<Msg>) -> Result<Account, String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("Could not start the sign-in listener: {e}"))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let redirect = format!("http://127.0.0.1:{port}");
    let verifier = random_token(48)?;
    let state = random_token(16)?;
    let url = format!(
        "{AUTH_URL}?client_id={}&redirect_uri={}&response_type=code&scope={}&code_challenge={}&code_challenge_method=S256&access_type=offline&prompt=consent&state={}",
        percent_encode(account.client_id.trim()),
        percent_encode(&redirect),
        percent_encode(SCOPE),
        pkce_challenge(&verifier),
        state
    );
    open::that(&url).map_err(|e| format!("Could not open the browser: {e}"))?;
    let _ = tx.send(Msg::Progress("Waiting for you to allow access in the browser…".into()));

    let deadline = Instant::now() + Duration::from_secs(300);
    let code = loop {
        if cancel.load(Ordering::SeqCst) {
            return Err("Sign-in cancelled.".into());
        }
        if Instant::now() > deadline {
            return Err("Sign-in timed out after 5 minutes.".into());
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let params = query_params(req.lines().next().unwrap_or(""));
                let get = |k: &str| params.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
                let (ok, page) = match (get("code"), get("error"), get("state")) {
                    (Some(c), _, Some(s)) if s == state => (Some(c), "Pano360 is now connected to your Google account. You can close this tab."),
                    (_, Some(_), _) => (None, "Access was not granted. You can close this tab and try again in Pano360."),
                    // Favicon or unrelated requests: keep waiting.
                    _ => {
                        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        continue;
                    }
                };
                let html = format!(
                    "<!doctype html><meta charset=utf-8><title>Pano360</title><body style=\"font-family:sans-serif;background:#14161b;color:#e6e9ed;display:grid;place-items:center;height:90vh\"><p style=\"font-size:18px\">{page}</p>"
                );
                let _ = stream.write_all(
                    format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}", html.len())
                        .as_bytes(),
                );
                match ok {
                    Some(c) => break c,
                    None => {
                        let why = get("error").unwrap_or_default();
                        return Err(if why == "access_denied" {
                            "Access was not granted. If Google said the app is unverified or blocked, add your account as a test user on the consent screen (setup step 3).".into()
                        } else {
                            format!("Google refused the sign-in: {why}")
                        });
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(format!("Sign-in listener failed: {e}")),
        }
    };

    let _ = tx.send(Msg::Progress("Finishing sign-in…".into()));
    let resp: serde_json::Value = agent()?
        .post(TOKEN_URL)
        .send_form(&[
            ("code", code.as_str()),
            ("client_id", account.client_id.trim()),
            ("client_secret", account.client_secret.trim()),
            ("redirect_uri", redirect.as_str()),
            ("grant_type", "authorization_code"),
            ("code_verifier", verifier.as_str()),
        ])
        .map_err(google_error)?
        .into_json()
        .map_err(|e| e.to_string())?;
    let refresh = resp["refresh_token"].as_str().unwrap_or_default();
    if refresh.is_empty() {
        return Err("Google did not return a lasting sign-in. Remove Pano360's access in your Google account and sign in again.".into());
    }
    account.refresh_token = refresh.to_string();
    account.signed_in_at = Some(now_secs());
    save_account(&account)?;
    Ok(account)
}

/// Forget the sign-in locally and ask Google to revoke it.
pub fn sign_out(account: &Account) -> Account {
    if !account.refresh_token.is_empty() {
        if let Ok(a) = agent() {
            let _ = a.post(REVOKE_URL).send_form(&[("token", account.refresh_token.as_str())]);
        }
    }
    let mut a = account.clone();
    a.refresh_token.clear();
    a.signed_in_at = None;
    let _ = save_account(&a);
    a
}

fn access_token(agent: &ureq::Agent, account: &Account) -> Result<String, String> {
    let resp: serde_json::Value = agent
        .post(TOKEN_URL)
        .send_form(&[
            ("client_id", account.client_id.trim()),
            ("client_secret", account.client_secret.trim()),
            ("refresh_token", account.refresh_token.as_str()),
            ("grant_type", "refresh_token"),
        ])
        .map_err(google_error)?
        .into_json()
        .map_err(|e| e.to_string())?;
    resp["access_token"].as_str().map(str::to_string).ok_or_else(|| "Google sent no access token. Sign in again.".into())
}

/// Everything Google needs about one photo besides its bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct Pose {
    pub lat: f64,
    pub lng: f64,
    pub altitude: Option<f64>,
    /// Compass heading of the image center, degrees.
    pub heading: Option<f64>,
    /// RFC 3339.
    pub capture_time: Option<String>,
}

/// Body of `photo.create`.
pub fn photo_body(upload_url: &str, pose: &Pose) -> serde_json::Value {
    let mut p = serde_json::json!({
        "latLngPair": { "latitude": pose.lat, "longitude": pose.lng }
    });
    if let Some(h) = pose.heading {
        p["heading"] = serde_json::json!(h.rem_euclid(360.0));
    }
    if let Some(a) = pose.altitude {
        p["altitude"] = serde_json::json!(a);
    }
    let mut body = serde_json::json!({ "uploadReference": { "uploadUrl": upload_url }, "pose": p });
    if let Some(t) = &pose.capture_time {
        body["captureTime"] = serde_json::json!(t);
    }
    body
}

pub fn publish(account: &Account, file: PathBuf, pose: Pose, backup: bool, tx: &Sender<Msg>) -> Result<(Published, Result<Marker, String>), String> {
    let bytes = std::fs::read(&file).map_err(|e| format!("Could not read the file: {e}"))?;
    let agent = agent()?;
    let _ = tx.send(Msg::Progress("Connecting to Google…".into()));
    let token = access_token(&agent, account)?;
    let auth = format!("Bearer {token}");

    let start: serde_json::Value = agent
        .post(&format!("{API}/photo:startUpload"))
        .set("Authorization", &auth)
        .set("Content-Type", "application/json")
        .send_string("{}")
        .map_err(google_error)?
        .into_json()
        .map_err(|e| e.to_string())?;
    let upload_url = start["uploadUrl"].as_str().ok_or("Google sent no upload address.")?.to_string();

    let _ = tx.send(Msg::Progress(format!("Uploading {:.1} MB…", bytes.len() as f64 / 1_048_576.0)));
    agent
        .post(&upload_url)
        .set("Authorization", &auth)
        .set("Content-Type", "image/jpeg")
        .set("X-Goog-Upload-Protocol", "raw")
        .set("X-Goog-Upload-Content-Length", &bytes.len().to_string())
        .send_bytes(&bytes)
        .map_err(google_error)?;

    let _ = tx.send(Msg::Progress("Placing the photo on the map…".into()));
    let photo: serde_json::Value = agent
        .post(&format!("{API}/photo"))
        .set("Authorization", &auth)
        .send_json(photo_body(&upload_url, &pose))
        .map_err(google_error)?
        .into_json()
        .map_err(|e| e.to_string())?;
    let mut published = Published {
        file: file.display().to_string(),
        size: bytes.len() as u64,
        photo_id: photo["photoId"]["id"].as_str().unwrap_or_default().to_string(),
        share_link: photo["shareLink"].as_str().unwrap_or_default().to_string(),
        at: now_secs(),
    };
    // Mark the file itself (lossless metadata write), so it is recognised later anywhere.
    let marker = if published.photo_id.is_empty() {
        Err("Google sent no photo ID.".to_string())
    } else {
        let _ = tx.send(Msg::Progress("Saving the Street View ID into the photo…".into()));
        let m = Marker {
            photo_id: published.photo_id.clone(),
            share_link: published.share_link.clone(),
            published_at: crate::svmark::rfc3339_utc(published.at),
        };
        crate::svmark::write_file(&file, &m, backup).map(|size| {
            published.size = size;
            m
        })
    };
    add_history(published.clone());
    Ok((published, marker))
}

/// Run sign-in or publishing on a worker thread and report through `tx`.
pub fn spawn_sign_in(account: Account, cancel: Arc<AtomicBool>, tx: Sender<Msg>, ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        let msg = match sign_in(account, cancel, &tx) {
            Ok(a) => Msg::SignedIn(a),
            Err(e) => Msg::Failed(e),
        };
        let _ = tx.send(msg);
        ctx.request_repaint();
    });
}

pub fn spawn_publish(account: Account, file: PathBuf, pose: Pose, backup: bool, tx: Sender<Msg>, ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        let msg = match publish(&account, file, pose, backup, &tx) {
            Ok((p, marker)) => Msg::Published(p, marker),
            Err(e) => Msg::Failed(e),
        };
        let _ = tx.send(msg);
        ctx.request_repaint();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_matches_rfc7636_example() {
        assert_eq!(pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    #[test]
    fn redirect_query_is_decoded() {
        let p = query_params("GET /?state=ab%2Fc&code=4%2F0Ad-x&scope=https%3A%2F%2Fwww.googleapis.com HTTP/1.1");
        assert_eq!(p[0], ("state".into(), "ab/c".into()));
        assert_eq!(p[1], ("code".into(), "4/0Ad-x".into()));
        assert_eq!(p[2].1, "https://www.googleapis.com");
    }

    #[test]
    fn client_json_from_console() {
        let j = r#"{"installed":{"client_id":"123.apps.googleusercontent.com","client_secret":"GOCSPX-x","redirect_uris":["http://localhost"]}}"#;
        assert_eq!(parse_client_json(j).unwrap(), ("123.apps.googleusercontent.com".into(), "GOCSPX-x".into()));
        assert!(parse_client_json(r#"{"web":{"client_id":"1"}}"#).is_err());
    }

    #[test]
    fn photo_body_has_pose_and_time() {
        let b = photo_body(
            "https://up/1",
            &Pose { lat: 52.5, lng: 13.4, altitude: Some(34.0), heading: Some(-90.0), capture_time: Some("2024-06-01T09:15:00Z".into()) },
        );
        assert_eq!(b["uploadReference"]["uploadUrl"], "https://up/1");
        assert_eq!(b["pose"]["latLngPair"]["latitude"], 52.5);
        assert_eq!(b["pose"]["heading"], 270.0);
        assert_eq!(b["captureTime"], "2024-06-01T09:15:00Z");
    }
}
