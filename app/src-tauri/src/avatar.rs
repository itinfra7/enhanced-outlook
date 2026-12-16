//! Outlook 발신자 프로필 사진(`app-avatar` 프로토콜 및 다운로드).
//!
//! Exchange OWA의 `GetPersonaPhoto`로 가져와 메모리에 캐시한다. 사진이 없으면 404를 돌려주어
//! 프런트엔드가 웹메일과 동일한 이니셜 원형 배지로 표시하게 한다.

use std::collections::HashMap;
use std::sync::Mutex;

use tauri::http::{Response, StatusCode, header};
use tauri::{AppHandle, Manager, UriSchemeResponder};
use tauri_plugin_dialog::DialogExt;

use crate::files;
use crate::state::{AppState, lock};

type Photo = (String, Vec<u8>);
type PhotoCache = HashMap<(String, String), Option<Photo>>;

const MAX_CACHE: usize = 2000;

static CACHE: Mutex<Option<PhotoCache>> = Mutex::new(None);

fn normalize_size(s: &str) -> &'static str {
    match s {
        "HR64x64" => "HR64x64",
        "HR96x96" => "HR96x96",
        "HR120x120" => "HR120x120",
        "HR240x240" => "HR240x240",
        "HR360x360" => "HR360x360",
        "HR480x480" => "HR480x480",
        "HR648x648" => "HR648x648",
        _ => "HR64x64",
    }
}

fn cache_get(key: &(String, String)) -> Option<Option<Photo>> {
    lock(&CACHE).as_ref().and_then(|m| m.get(key).cloned())
}

fn cache_put(key: (String, String), val: Option<Photo>) {
    let mut guard = lock(&CACHE);
    let map = guard.get_or_insert_with(HashMap::new);
    if map.len() >= MAX_CACHE {
        map.clear();
    }
    map.insert(key, val);
}

pub fn clear_cache() {
    if let Some(m) = lock(&CACHE).as_mut() {
        m.clear();
    }
}

/// OWA `GetPersonaPhoto`는 사진이 없는 발신자에게 404 대신 1x1 빈 이미지를 HTTP 200으로 돌려준다.
fn is_tiny_placeholder(bytes: &[u8]) -> bool {
    if bytes.len() < 120 {
        return true;
    }
    // PNG: 8바이트 시그니처 + 4바이트 길이 + "IHDR" + 4바이트 width + 4바이트 height
    if bytes.len() >= 24 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" && &bytes[12..16] == b"IHDR" {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return w <= 1 || h <= 1;
    }
    // GIF: "GIF87a" / "GIF89a" + 2바이트 LE width + 2바이트 LE height
    if bytes.len() >= 10 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        let w = u16::from_le_bytes([bytes[6], bytes[7]]);
        let h = u16::from_le_bytes([bytes[8], bytes[9]]);
        return w <= 1 || h <= 1;
    }
    false
}

/// 발신자 사진 가져오기(캐시 우선). 고해상도 요청이 없으면 작은 크기로 폴백한다.
pub async fn fetch_photo(st: &AppState, email: &str, size: &str) -> Option<Photo> {
    let email = email.trim().to_ascii_lowercase();
    if email.is_empty() || !email.contains('@') {
        return None;
    }
    let size = normalize_size(size);
    let key = (email.clone(), size.to_owned());
    if let Some(cached) = cache_get(&key) {
        return cached;
    }
    if !st.client().is_logged_in() {
        return None;
    }
    let sizes: &[&str] = if size == "HR480x480" {
        &["HR480x480", "HR240x240", "HR64x64"]
    } else {
        &[size]
    };
    let mut found = None;
    let mut had_err = false;
    for s in sizes {
        match st.client().get_persona_photo(&email, s).await {
            Ok(Some(photo)) if !is_tiny_placeholder(&photo.1) => {
                found = Some(photo);
                break;
            }
            Ok(_) => {}
            Err(_) => {
                had_err = true;
                break;
            }
        }
    }
    if !had_err {
        cache_put(key, found.clone());
    }
    found
}

fn not_found() -> Response<Vec<u8>> {
    Response::builder()
        .status(StatusCode::NOT_FOUND)
        .body(Vec::new())
        .unwrap_or_default()
}

/// `http://app-avatar.localhost/{size}/{encoded_email}`
pub fn handle_protocol(app: AppHandle, path: String, responder: UriSchemeResponder) {
    tauri::async_runtime::spawn(async move {
        let mut parts = path.trim_start_matches('/').splitn(2, '/');
        let (Some(size), Some(raw_email)) = (parts.next(), parts.next()) else {
            responder.respond(not_found());
            return;
        };
        let email = percent_encoding::percent_decode_str(raw_email)
            .decode_utf8_lossy()
            .into_owned();
        let st = app.state::<AppState>();
        let resp = match fetch_photo(&st, &email, size).await {
            Some((mime, bytes)) if mime.starts_with("image/") => Response::builder()
                .header(header::CONTENT_TYPE, mime)
                .header(header::CACHE_CONTROL, "private, max-age=3600")
                .header("X-Content-Type-Options", "nosniff")
                .body(bytes)
                .unwrap_or_else(|_| not_found()),
            _ => not_found(),
        };
        responder.respond(resp);
    });
}

fn ext_for_mime(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        _ => "jpg",
    }
}

/// 발신자 얼굴 사진 다운로드(저장 대화상자).
#[tauri::command]
pub async fn save_sender_photo(
    app: AppHandle,
    email: String,
    name: String,
) -> Result<Option<String>, String> {
    let st = app.state::<AppState>();
    let Some((mime, bytes)) = fetch_photo(&st, &email, "HR480x480").await else {
        return Err("저장할 프로필 사진이 없습니다".into());
    };
    let base = if name.trim().is_empty() {
        email.trim()
    } else {
        name.trim()
    };
    let ext = ext_for_mime(&mime);
    let default_name = files::safe_file_name(&format!("{base}.{ext}"));
    let handle = app.clone();
    let picked = tauri::async_runtime::spawn_blocking(move || {
        handle
            .dialog()
            .file()
            .set_file_name(&default_name)
            .blocking_save_file()
            .and_then(|p| p.into_path().ok())
    })
    .await
    .map_err(|e| e.to_string())?;
    let Some(path) = picked else {
        return Ok(None);
    };
    std::fs::write(&path, bytes).map_err(|e| format!("사진을 저장할 수 없습니다: {e}"))?;
    Ok(Some(path.display().to_string()))
}
