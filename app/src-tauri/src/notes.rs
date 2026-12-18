//! 메모장(1.5.0+): 네이버 메모장 스타일 순수 텍스트 메모.
//!
//! - 서버(`메모장 - EO` 폴더)의 제목·본문과 로컬 SQLite(`notes` 테이블)의 제목·본문을 모두 AES-256-GCM으로 암호화한다.
//! - 키는 로그인 계정 이메일 기반(`<email>-EO`) SHA-256 32바이트.
//! - 서버 제목(v2): `[EO-NOTE v2] id=<8hex> pin=<0|1> color=<색상> enc=<ENC1:...>` (기존 v1 평문 하위 호환).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use eo_owa::{DeleteType, FolderRef, ItemId};
use eo_store::{NOTES_FOLDER, NoteRow};
use mail_parser::MessageParser;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};

use crate::applog;
use crate::commands::now_ms;
use crate::crypto;
use crate::state::AppState;

type CmdResult<T> = Result<T, String>;

const SUBJECT_PREFIX_V1: &str = "[EO-NOTE v1] ";
const SUBJECT_PREFIX_V2: &str = "[EO-NOTE v2] ";
static SYNCING: AtomicBool = AtomicBool::new(false);
static SEQ: AtomicU64 = AtomicU64::new(1);

struct SyncGuard;
impl Drop for SyncGuard {
    fn drop(&mut self) {
        SYNCING.store(false, Ordering::Release);
    }
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub fn normalize_color(c: &str) -> &'static str {
    match c.trim().to_ascii_lowercase().as_str() {
        "green" => "green",
        "blue" => "blue",
        "pink" => "pink",
        "purple" => "purple",
        "gray" => "gray",
        _ => "yellow",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteMeta {
    pub id: String,
    pub pinned: bool,
    pub color: String,
    pub title: String,
}

pub fn format_subject_encrypted(
    id: &str,
    pinned: bool,
    color: &str,
    title: &str,
    key: &[u8; 32],
) -> Result<String, String> {
    let pin = i32::from(pinned);
    let color = normalize_color(color);
    let enc = crypto::encrypt_str(key, title.trim())?;
    Ok(format!(
        "{SUBJECT_PREFIX_V2}id={id} pin={pin} color={color} enc={enc}"
    ))
}

pub fn parse_subject_with_key(s: &str, key: &[u8; 32]) -> Option<NoteMeta> {
    let trimmed = s.trim();
    if let Some(rest) = trimmed.strip_prefix(SUBJECT_PREFIX_V2) {
        let mut parts = rest.splitn(4, ' ');
        let t_id = parts.next()?.strip_prefix("id=")?;
        let t_pin = parts.next()?.strip_prefix("pin=")?;
        let t_color = parts.next()?.strip_prefix("color=")?;
        let t_enc = parts.next()?.strip_prefix("enc=")?;
        if t_id.is_empty() {
            return None;
        }
        let title = crypto::decrypt_str(key, t_enc).ok()?;
        return Some(NoteMeta {
            id: t_id.to_owned(),
            pinned: t_pin == "1",
            color: normalize_color(t_color).to_owned(),
            title,
        });
    }
    let rest = trimmed.strip_prefix(SUBJECT_PREFIX_V1)?;
    let mut parts = rest.splitn(4, ' ');
    let t_id = parts.next()?.strip_prefix("id=")?;
    let t_pin = parts.next()?.strip_prefix("pin=")?;
    let t_color = parts.next()?.strip_prefix("color=")?;
    let title = parts.next().unwrap_or("").to_owned();
    if t_id.is_empty() {
        return None;
    }
    Some(NoteMeta {
        id: t_id.to_owned(),
        pinned: t_pin == "1",
        color: normalize_color(t_color).to_owned(),
        title,
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteView {
    pub id: String,
    pub title: String,
    pub body: String,
    pub color: String,
    pub pinned: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub dirty: bool,
}

fn decrypt_view(key: Option<&[u8; 32]>, r: NoteRow) -> NoteView {
    let dec = |s: String| match key {
        Some(k) => crypto::decrypt_str(k, &s).unwrap_or(s),
        None => s,
    };
    NoteView {
        id: r.id,
        title: dec(r.title),
        body: dec(r.body),
        color: r.color,
        pinned: r.pinned,
        created_at: r.created_at,
        updated_at: r.updated_at,
        dirty: r.dirty,
    }
}

fn new_note_id() -> String {
    let mut h = Sha256::new();
    h.update(now_ms().to_le_bytes());
    h.update(SEQ.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    let d = h.finalize();
    format!("{:02x}{:02x}{:02x}{:02x}", d[0], d[1], d[2], d[3])
}

async fn server_folder_id(st: &AppState, create: bool) -> CmdResult<Option<String>> {
    if let Ok(folders) = st.store.folders()
        && let Some(f) = folders
            .iter()
            .find(|f| f.parent_id.is_none() && f.name == NOTES_FOLDER && f.server_id.is_some())
    {
        return Ok(f.server_id.clone());
    }
    if !st.client().is_logged_in() {
        return Ok(None);
    }
    let root_ref = FolderRef::Distinguished("msgfolderroot".into());
    let server_folders = st.client().find_folders_deep().await.map_err(err)?;
    if let Some(f) = server_folders
        .iter()
        .find(|f| f.display_name == NOTES_FOLDER)
    {
        return Ok(Some(f.folder_id.id.clone()));
    }
    if !create {
        return Ok(None);
    }
    let sid = st
        .client()
        .create_folder(&root_ref, NOTES_FOLDER)
        .await
        .map_err(err)?;
    applog::info(format!("서버에 '{NOTES_FOLDER}' 폴더를 만들었습니다"));
    Ok(Some(sid))
}

fn extract_text_body(raw: &[u8]) -> String {
    let Some(msg) = MessageParser::default().parse(raw) else {
        return String::new();
    };
    if let Some(t) = msg.body_text(0) {
        return t.replace("\r\n", "\n");
    }
    String::new()
}

/// 로컬 메모 목록(오프라인 즉시 응답, 메모리에서 복호화).
#[tauri::command]
pub async fn notes_list(app: AppHandle) -> CmdResult<Vec<NoteView>> {
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let st = handle.state::<AppState>();
        let key = crypto::account_key(&st).ok();
        let rows = st.store.notes_list().map_err(err)?;
        Ok(rows
            .into_iter()
            .map(|r| decrypt_view(key.as_ref(), r))
            .collect())
    })
    .await
    .map_err(err)?
}

/// 새 메모 생성(로컬 DB에도 암호화 저장).
#[tauri::command]
pub async fn note_create(app: AppHandle, color: Option<String>) -> CmdResult<NoteView> {
    let color = normalize_color(color.as_deref().unwrap_or("yellow")).to_owned();
    let id = new_note_id();
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let st = handle.state::<AppState>();
        let key = crypto::account_key(&st).ok();
        let (et, eb) = match &key {
            Some(k) => (crypto::encrypt_str(k, "")?, crypto::encrypt_str(k, "")?),
            None => (String::new(), String::new()),
        };
        let row = st
            .store
            .note_save_local(&id, &et, &eb, &color, false, now_ms())
            .map_err(err)?;
        Ok(decrypt_view(key.as_ref(), row))
    })
    .await
    .map_err(err)?
}

/// 메모 저장(로컬 DB 암호화 즉시 반영 + 온라인이면 백그라운드 서버 암호화 동기화).
#[tauri::command]
pub async fn note_save(
    app: AppHandle,
    id: String,
    title: String,
    body: String,
    color: String,
    pinned: bool,
    sync: bool,
) -> CmdResult<NoteView> {
    let color = normalize_color(&color).to_owned();
    let handle = app.clone();
    let view = tauri::async_runtime::spawn_blocking(move || {
        let st = handle.state::<AppState>();
        let key = crypto::account_key(&st).ok();
        let (et, eb) = match &key {
            Some(k) => (
                crypto::encrypt_str(k, &title)?,
                crypto::encrypt_str(k, &body)?,
            ),
            None => (title, body),
        };
        let row = st
            .store
            .note_save_local(&id, &et, &eb, &color, pinned, now_ms())
            .map_err(err)?;
        Ok::<_, String>(decrypt_view(key.as_ref(), row))
    })
    .await
    .map_err(err)??;
    if sync {
        let app_bg = app.clone();
        tauri::async_runtime::spawn(async move {
            let _ = sync_once(&app_bg).await;
        });
    }
    Ok(view)
}

/// 메모 완전 삭제(로컬 즉시 삭제 + 온라인이면 서버에서도 즉시 HardDelete).
#[tauri::command]
pub async fn note_delete(app: AppHandle, id: String) -> CmdResult<()> {
    let handle = app.clone();
    let id_c = id.clone();
    let marked = tauri::async_runtime::spawn_blocking(move || {
        let st = handle.state::<AppState>();
        st.store.note_mark_deleted(&id_c, now_ms()).map_err(err)
    })
    .await
    .map_err(err)??;

    let Some(row) = marked else {
        return Ok(());
    };
    let st = app.state::<AppState>();
    if let Some(sid) = row.server_item_id
        && st.client().is_logged_in()
    {
        let item = ItemId {
            id: sid.clone(),
            change_key: None,
        };
        if st
            .client()
            .delete_items(&[item], DeleteType::HardDelete)
            .await
            .is_ok()
        {
            let _ = st.store.note_purge(&id);
            if let Ok(Some(mid)) = st.store.message_id_by_server_id(&sid) {
                let _ = st.store.purge_messages(&[mid], now_ms(), None);
            }
        }
    }
    Ok(())
}

/// 서버 `메모장 - EO` 폴더와 양방향 동기화.
#[tauri::command]
pub async fn notes_sync(app: AppHandle) -> CmdResult<Vec<NoteView>> {
    sync_once(&app).await?;
    notes_list(app).await
}

/// 백그라운드 동기화(Outlook 동기화 완료 시 호출).
pub async fn sync_bg(app: &AppHandle) {
    if let Err(e) = sync_once(app).await {
        applog::warn(format!("메모장 동기화 실패: {e}"));
    }
}

async fn sync_once(app: &AppHandle) -> CmdResult<()> {
    let st = app.state::<AppState>();
    if !st.client().is_logged_in() {
        return Ok(());
    }
    let key = crypto::account_key(&st)?;
    if SYNCING.swap(true, Ordering::AcqRel) {
        return Ok(());
    }
    let _guard = SyncGuard;

    let local_all = st.store.notes_all().map_err(err)?;
    let has_local_push = local_all.iter().any(|n| n.dirty || n.deleted);
    let Some(folder_sid) = server_folder_id(&st, has_local_push).await? else {
        return Ok(());
    };
    let fref = FolderRef::Id(folder_sid.clone());
    let mut changed = false;

    // 1) Push: 삭제 대기 + 수정/생성 대기(서버에 AES-256-GCM 암호화 업로드)
    for n in &local_all {
        if n.deleted {
            if let Some(sid) = &n.server_item_id {
                let item = ItemId {
                    id: sid.clone(),
                    change_key: None,
                };
                st.client()
                    .delete_items(&[item], DeleteType::HardDelete)
                    .await
                    .map_err(err)?;
                if let Ok(Some(mid)) = st.store.message_id_by_server_id(sid) {
                    let _ = st.store.purge_messages(&[mid], now_ms(), None);
                }
            }
            st.store.note_purge(&n.id).map_err(err)?;
            changed = true;
            continue;
        }
        if !n.dirty {
            continue;
        }
        let plain_title = crypto::decrypt_str(&key, &n.title).unwrap_or_else(|_| n.title.clone());
        let plain_body = crypto::decrypt_str(&key, &n.body).unwrap_or_else(|_| n.body.clone());
        let subj = format_subject_encrypted(&n.id, n.pinned, &n.color, &plain_title, &key)?;
        let enc_body = crypto::encrypt_str(&key, &plain_body)?;
        let saved_id = match &n.server_item_id {
            Some(sid) => {
                let item = ItemId {
                    id: sid.clone(),
                    change_key: n.change_key.clone(),
                };
                match st.client().update_note_item(&item, &subj, &enc_body).await {
                    Ok(updated) => updated.unwrap_or(item),
                    Err(eo_owa::Error::Response { code, .. }) if code == "ErrorItemNotFound" => st
                        .client()
                        .create_draft_in_folder(&fref, &subj, &enc_body)
                        .await
                        .map_err(err)?,
                    Err(e) => return Err(err(e)),
                }
            }
            None => st
                .client()
                .create_draft_in_folder(&fref, &subj, &enc_body)
                .await
                .map_err(err)?,
        };
        st.store
            .note_mark_synced(
                &n.id,
                &saved_id.id,
                saved_id.change_key.as_deref(),
                n.updated_at,
            )
            .map_err(err)?;
        changed = true;
    }

    // 2) Pull: 서버 '메모장 - EO' 폴더 목록 조회
    let local_after: HashMap<String, NoteRow> = st
        .store
        .notes_all()
        .map_err(err)?
        .into_iter()
        .map(|n| (n.id.clone(), n))
        .collect();

    let mut server_seen: HashSet<String> = HashSet::new();
    let mut to_fetch: Vec<(ItemId, NoteMeta, i64)> = Vec::new();
    let mut offset = 0_u32;
    loop {
        let page = st
            .client()
            .find_items(&fref, offset, 200, &["Subject", "DateTimeReceived"])
            .await
            .map_err(err)?;
        let count = page.items.len();
        for item in page.items {
            let Some(item_id) = item.item_id else {
                continue;
            };
            let Some(subj) = item.subject.as_deref() else {
                continue;
            };
            let Some(meta) = parse_subject_with_key(subj, &key) else {
                continue;
            };
            let date_ms = item
                .date_time_received
                .as_deref()
                .and_then(eo_store::parse_rfc3339_ms)
                .unwrap_or_else(now_ms);
            server_seen.insert(meta.id.clone());
            let need_body = match local_after.get(&meta.id) {
                None => true,
                Some(loc) if loc.dirty || loc.deleted => false,
                Some(loc) => {
                    let loc_title =
                        crypto::decrypt_str(&key, &loc.title).unwrap_or_else(|_| loc.title.clone());
                    loc.server_item_id.as_deref() != Some(item_id.id.as_str())
                        || loc.change_key != item_id.change_key
                        || loc_title != meta.title
                        || loc.color != meta.color
                        || loc.pinned != meta.pinned
                }
            };
            if need_body {
                to_fetch.push((item_id, meta, date_ms));
            }
        }
        if page.includes_last || count == 0 {
            break;
        }
        offset += count as u32;
    }

    // 변경되거나 새 메모만 본문(EML) 배치 수신 → 로컬 DB에도 암호화 저장
    for chunk in to_fetch.chunks(20) {
        let ids: Vec<ItemId> = chunk.iter().map(|(id, _, _)| id.clone()).collect();
        let results = st.client().get_mime(&ids).await.map_err(err)?;
        for ((item_id, meta, date_ms), res) in chunk.iter().zip(results) {
            let Ok(raw) = res else {
                continue;
            };
            let raw_body = extract_text_body(&raw);
            let plain_body = crypto::decrypt_str(&key, raw_body.trim()).unwrap_or(raw_body);
            let enc_title = crypto::encrypt_str(&key, &meta.title)?;
            let enc_body = crypto::encrypt_str(&key, &plain_body)?;
            st.store
                .note_apply_server(
                    &meta.id,
                    &item_id.id,
                    item_id.change_key.as_deref(),
                    &enc_title,
                    &enc_body,
                    &meta.color,
                    meta.pinned,
                    *date_ms,
                )
                .map_err(err)?;
            changed = true;
        }
    }

    // 다른 PC에서 삭제된 메모 정리(서버 목록에 없고 로컬 dirty == 0인 것)
    for loc in local_after.values() {
        if loc.server_item_id.is_some()
            && !loc.dirty
            && !loc.deleted
            && !server_seen.contains(&loc.id)
        {
            st.store.note_purge(&loc.id).map_err(err)?;
            changed = true;
        }
    }

    if changed {
        let _ = app.emit("notes-changed", ());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_subject_round_trip() {
        let key = crypto::key_from_password("test@skbroadband.com-EO");
        let s =
            format_subject_encrypted("a1b2c3d4", true, "blue", "오늘 할 일 목록", &key).unwrap();
        assert!(
            !s.contains("오늘"),
            "서버 제목에 메모 제목 평문이 노출되면 안 됨"
        );
        let p = parse_subject_with_key(&s, &key).unwrap();
        assert_eq!(p.id, "a1b2c3d4");
        assert!(p.pinned);
        assert_eq!(p.color, "blue");
        assert_eq!(p.title, "오늘 할 일 목록");

        // 기존 v1 평문 하위 호환
        let v1 = "[EO-NOTE v1] id=12345678 pin=0 color=green 기존 제목";
        let p2 = parse_subject_with_key(v1, &key).unwrap();
        assert_eq!(p2.color, "green");
        assert_eq!(p2.title, "기존 제목");
    }
}
