//! 임시 파일함: Exchange 서버의 `임시 파일함` 폴더에 파일·폴더를 순수 Rust 7z(필요 시 분할)로 올려
//! 다른 PC에서도 다운로드할 수 있게 하고, 7일(1주)이 지난 항목은 서버·로컬에서 완전 삭제한다.
//!
//! - 최대 사용 용량: 500 MB (압축 크기 기준)
//! - 파트 크기: 서버 최대 메일 크기의 60%(Base64 오버헤드 감안, 5~18 MB)
//! - 제목 메타데이터: `[EO-TEMP v1] id=<hex> part=<k>/<n> kind=<file|dir> orig=<u64> comp=<u64> sha=<hex> name=<이름>`

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use eo_owa::{DeleteType, FileAttachment, FolderRef, ItemId};
use eo_store::TEMPBOX_FOLDER;
use mail_parser::MessageParser;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_dialog::DialogExt;

use crate::applog;
use crate::commands::now_ms;
use crate::crypto;
use crate::files;
use crate::state::{AppState, lock};

type CmdResult<T> = Result<T, String>;

/// 임시 파일함 최대 사용 용량(500 MB).
pub const MAX_TOTAL_BYTES: u64 = 500 * 1024 * 1024;
/// 보관 기간: 7일(1주).
pub const RETENTION_MS: i64 = 7 * 24 * 60 * 60 * 1000;
const MIN_PART_BYTES: u64 = 5 * 1024 * 1024;
const MAX_PART_BYTES: u64 = 18 * 1024 * 1024;
const DEFAULT_MAX_MSG_BYTES: u64 = 30 * 1024 * 1024;
const SUBJECT_PREFIX_V1: &str = "[EO-TEMP v1] ";
const SUBJECT_PREFIX_V2: &str = "[EO-TEMP v2] ";
const EXPIRE_COOLDOWN: Duration = Duration::from_secs(10 * 60);

static BUSY: AtomicBool = AtomicBool::new(false);
static LAST_EXPIRE: Mutex<Option<Instant>> = Mutex::new(None);

struct BusyGuard;
impl Drop for BusyGuard {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release);
    }
}

struct TempDirGuard(PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartMeta {
    pub id: String,
    pub part: usize,
    pub total: usize,
    pub is_dir: bool,
    pub orig_size: u64,
    pub comp_size: u64,
    pub sha: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EncMetaPayload {
    is_dir: bool,
    orig: u64,
    comp: u64,
    sha: String,
    name: String,
}

/// 서버 제목(v2): 원본 파일명·크기·종류를 모두 AES-256-GCM으로 암호화한다.
pub fn format_subject_encrypted(m: &PartMeta, key: &[u8; 32]) -> Result<String, String> {
    let payload = EncMetaPayload {
        is_dir: m.is_dir,
        orig: m.orig_size,
        comp: m.comp_size,
        sha: m.sha.clone(),
        name: m.name.clone(),
    };
    let json = serde_json::to_string(&payload).map_err(err)?;
    let enc = crypto::encrypt_str(key, &json)?;
    Ok(format!(
        "{SUBJECT_PREFIX_V2}id={} part={}/{} enc={enc}",
        m.id, m.part, m.total
    ))
}

pub fn parse_subject_with_key(s: &str, key: Option<&[u8; 32]>) -> Option<PartMeta> {
    let trimmed = s.trim();
    if let Some(rest) = trimmed.strip_prefix(SUBJECT_PREFIX_V2) {
        let key = key?;
        let mut id = None;
        let mut part = None;
        let mut total = None;
        let mut enc = None;
        for tok in rest.split_whitespace() {
            let (k, v) = tok.split_once('=')?;
            match k {
                "id" => id = Some(v.to_owned()),
                "part" => {
                    let (p, t) = v.split_once('/')?;
                    part = p.parse::<usize>().ok();
                    total = t.parse::<usize>().ok();
                }
                "enc" => enc = Some(v),
                _ => {}
            }
        }
        let (id, part, total, enc) = (id?, part?, total?, enc?);
        if id.is_empty() || part == 0 || total == 0 || part > total {
            return None;
        }
        let json = crypto::decrypt_str(key, enc).ok()?;
        let p: EncMetaPayload = serde_json::from_str(&json).ok()?;
        return Some(PartMeta {
            id,
            part,
            total,
            is_dir: p.is_dir,
            orig_size: p.orig,
            comp_size: p.comp,
            sha: p.sha,
            name: p.name,
        });
    }
    parse_subject_v1(trimmed)
}

pub fn parse_subject_v1(s: &str) -> Option<PartMeta> {
    let rest = s.trim().strip_prefix(SUBJECT_PREFIX_V1)?;
    let (head, name) = rest.split_once(" name=")?;
    let mut id = None;
    let mut part = None;
    let mut total = None;
    let mut is_dir = None;
    let mut orig_size = None;
    let mut comp_size = None;
    let mut sha = None;
    for tok in head.split_whitespace() {
        let (k, v) = tok.split_once('=')?;
        match k {
            "id" => id = Some(v.to_owned()),
            "part" => {
                let (p, t) = v.split_once('/')?;
                part = p.parse::<usize>().ok();
                total = t.parse::<usize>().ok();
            }
            "kind" => {
                is_dir = match v {
                    "dir" => Some(true),
                    "file" => Some(false),
                    _ => None,
                };
            }
            "orig" => orig_size = v.parse::<u64>().ok(),
            "comp" => comp_size = v.parse::<u64>().ok(),
            "sha" => sha = Some(v.to_owned()),
            _ => {}
        }
    }
    let (id, part, total, is_dir, orig_size, comp_size, sha) =
        (id?, part?, total?, is_dir?, orig_size?, comp_size?, sha?);
    if id.is_empty() || part == 0 || total == 0 || part > total || name.trim().is_empty() {
        return None;
    }
    Some(PartMeta {
        id,
        part,
        total,
        is_dir,
        orig_size,
        comp_size,
        sha,
        name: name.to_owned(),
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TempFileView {
    pub id: String,
    pub name: String,
    pub is_dir: bool,
    pub orig_size: u64,
    pub comp_size: u64,
    pub parts_have: usize,
    pub parts_total: usize,
    pub complete: bool,
    pub uploaded_at: i64,
    pub expires_at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TempBoxView {
    pub files: Vec<TempFileView>,
    pub used_bytes: u64,
    pub max_bytes: u64,
    pub online: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TempProgress {
    pub kind: String,
    pub name: String,
    pub step: String,
    pub done: usize,
    pub total: usize,
}

#[derive(Debug, Clone)]
struct ServerPart {
    meta: PartMeta,
    server_id: String,
    date_ms: i64,
}

fn emit_progress(app: &AppHandle, kind: &str, name: &str, step: &str, done: usize, total: usize) {
    let _ = app.emit(
        "tempbox-progress",
        TempProgress {
            kind: kind.to_owned(),
            name: name.to_owned(),
            step: step.to_owned(),
            done,
            total,
        },
    );
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn parse_iso_ms(s: &str) -> i64 {
    eo_store::parse_rfc3339_ms(s).unwrap_or_else(now_ms)
}

/// 서버의 `임시 파일함` 폴더 ID를 찾고, 없으면(`create == true`) 최상위(`msgfolderroot`) 아래에 만든다.
async fn server_folder_id(st: &AppState, create: bool) -> CmdResult<Option<String>> {
    // 1) 로컬 DB에 이미 동기화된 폴더가 있으면 바로 사용.
    if let Ok(folders) = st.store.folders()
        && let Some(f) = folders
            .iter()
            .find(|f| f.parent_id.is_none() && f.name == TEMPBOX_FOLDER && f.server_id.is_some())
    {
        return Ok(f.server_id.clone());
    }
    if !st.client().is_logged_in() {
        return Ok(None);
    }
    // 2) 서버 폴더 목록에서 직접 확인(다른 PC에서 먼저 만들었을 수 있다).
    let root_ref = FolderRef::Distinguished("msgfolderroot".into());
    let server_folders = st.client().find_folders_deep().await.map_err(err)?;
    if let Some(f) = server_folders
        .iter()
        .find(|f| f.display_name == TEMPBOX_FOLDER)
    {
        return Ok(Some(f.folder_id.id.clone()));
    }
    if !create {
        return Ok(None);
    }
    // 3) 없으면 서버에 새로 생성.
    let sid = st
        .client()
        .create_folder(&root_ref, TEMPBOX_FOLDER)
        .await
        .map_err(err)?;
    applog::info(format!("서버에 '{TEMPBOX_FOLDER}' 폴더를 만들었습니다"));
    Ok(Some(sid))
}

/// 서버 `임시 파일함` 폴더의 모든 파트 항목 조회.
async fn fetch_server_parts(st: &AppState, folder_sid: &str) -> CmdResult<Vec<ServerPart>> {
    let key = crypto::account_key(st).ok();
    let mut out = Vec::new();
    let mut offset = 0_u32;
    let fref = FolderRef::Id(folder_sid.to_owned());
    loop {
        let page = st
            .client()
            .find_items(&fref, offset, 200, &["Subject", "DateTimeReceived", "Size"])
            .await
            .map_err(err)?;
        let count = page.items.len();
        for item in page.items {
            let Some(sid) = item.item_id.map(|i| i.id) else {
                continue;
            };
            let Some(subj) = item.subject.as_deref() else {
                continue;
            };
            let Some(meta) = parse_subject_with_key(subj, key.as_ref()) else {
                continue;
            };
            let date_ms = item
                .date_time_received
                .as_deref()
                .map(parse_iso_ms)
                .unwrap_or_else(now_ms);
            out.push(ServerPart {
                meta,
                server_id: sid,
                date_ms,
            });
        }
        if page.includes_last || count == 0 {
            break;
        }
        offset += count as u32;
    }
    Ok(out)
}

fn summarize_parts(parts: &[ServerPart], online: bool) -> TempBoxView {
    let mut groups: BTreeMap<String, Vec<&ServerPart>> = BTreeMap::new();
    for p in parts {
        groups.entry(p.meta.id.clone()).or_default().push(p);
    }
    let mut files = Vec::new();
    let mut used_bytes: u64 = 0;
    for (id, list) in groups {
        let first = list[0];
        let mut seen = vec![false; first.meta.total];
        let mut min_date = i64::MAX;
        for p in &list {
            if p.meta.part >= 1 && p.meta.part <= seen.len() {
                seen[p.meta.part - 1] = true;
            }
            min_date = min_date.min(p.date_ms);
        }
        let parts_have = seen.iter().filter(|&&b| b).count();
        let complete = parts_have == first.meta.total;
        used_bytes = used_bytes.saturating_add(first.meta.comp_size);
        let uploaded_at = if min_date == i64::MAX {
            now_ms()
        } else {
            min_date
        };
        files.push(TempFileView {
            id,
            name: first.meta.name.clone(),
            is_dir: first.meta.is_dir,
            orig_size: first.meta.orig_size,
            comp_size: first.meta.comp_size,
            parts_have,
            parts_total: first.meta.total,
            complete,
            uploaded_at,
            expires_at: uploaded_at + RETENTION_MS,
        });
    }
    files.sort_by_key(|f| std::cmp::Reverse(f.uploaded_at));
    TempBoxView {
        files,
        used_bytes,
        max_bytes: MAX_TOTAL_BYTES,
        online,
    }
}

fn part_limit(st: &AppState) -> u64 {
    let max_msg = lock(&st.max_message_bytes)
        .and_then(|m| u64::try_from(m).ok())
        .unwrap_or(DEFAULT_MAX_MSG_BYTES);
    (max_msg * 60 / 100).clamp(MIN_PART_BYTES, MAX_PART_BYTES)
}

fn path_size(path: &Path) -> std::io::Result<u64> {
    let md = fs::metadata(path)?;
    if md.is_file() {
        return Ok(md.len());
    }
    let mut total = 0_u64;
    if md.is_dir() {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            total = total.saturating_add(path_size(&entry.path())?);
        }
    }
    Ok(total)
}

fn sha256_file_short(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0_u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(16);
    for b in &digest[..8] {
        hex.push_str(&format!("{b:02x}"));
    }
    Ok(hex)
}

fn make_bundle_id(name: &str) -> String {
    let mut h = Sha256::new();
    h.update(name.as_bytes());
    h.update(now_ms().to_le_bytes());
    let d = h.finalize();
    format!("{:02x}{:02x}{:02x}{:02x}", d[0], d[1], d[2], d[3])
}

/// 폴더를 복사한다(임시 디렉토리 → 사용자 지정 경로).
fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_all(&entry.path(), &to)?;
        } else {
            fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

/// 임시 파일함 목록 조회.
#[tauri::command]
pub async fn tempbox_list(app: AppHandle) -> CmdResult<TempBoxView> {
    let st = app.state::<AppState>();
    let online = st.client().is_logged_in();
    if !online {
        return Ok(TempBoxView {
            files: Vec::new(),
            used_bytes: 0,
            max_bytes: MAX_TOTAL_BYTES,
            online: false,
        });
    }
    let Some(folder_sid) = server_folder_id(&st, false).await? else {
        return Ok(TempBoxView {
            files: Vec::new(),
            used_bytes: 0,
            max_bytes: MAX_TOTAL_BYTES,
            online: true,
        });
    };
    let parts = fetch_server_parts(&st, &folder_sid).await?;
    Ok(summarize_parts(&parts, true))
}

/// 업로드할 파일 또는 폴더 선택 대화상자.
#[tauri::command]
pub async fn tempbox_pick(app: AppHandle, folder: bool) -> CmdResult<Vec<String>> {
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if folder {
            Ok(handle
                .dialog()
                .file()
                .blocking_pick_folders()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|p| p.into_path().ok().map(|x| x.to_string_lossy().into_owned()))
                .collect())
        } else {
            Ok(handle
                .dialog()
                .file()
                .blocking_pick_files()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|p| p.into_path().ok().map(|x| x.to_string_lossy().into_owned()))
                .collect())
        }
    })
    .await
    .map_err(err)?
}

/// 파일 또는 폴더들을 7z(대용량 시 분할) 압축해 서버 `임시 파일함`에 업로드한다.
#[tauri::command]
pub async fn tempbox_upload(app: AppHandle, paths: Vec<String>) -> CmdResult<TempBoxView> {
    if paths.is_empty() {
        return tempbox_list(app).await;
    }
    let st = app.state::<AppState>();
    if !st.client().is_logged_in() {
        return Err("Outlook에 로그인하면 임시 파일함을 쓸 수 있습니다".into());
    }
    if BUSY.swap(true, Ordering::AcqRel) {
        return Err("이미 임시 파일함 작업이 진행 중입니다".into());
    }
    let _busy = BusyGuard;

    let pw = crypto::account_password(&st)?;
    let key = crypto::key_from_password(&pw);
    let Some(folder_sid) = server_folder_id(&st, true).await? else {
        return Err("서버에 임시 파일함 폴더를 만들지 못했습니다".into());
    };
    let existing = fetch_server_parts(&st, &folder_sid).await?;
    let mut used = summarize_parts(&existing, true).used_bytes;
    let p_limit = part_limit(&st);
    let root_tmp = st.root.join("tmp");

    for raw_path in paths {
        let src = PathBuf::from(&raw_path);
        if !src.exists() {
            return Err(format!("경로를 찾을 수 없습니다: {}", src.display()));
        }
        let is_dir = src.is_dir();
        let name = src
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "file".into());

        let bundle_id = make_bundle_id(&name);
        let work_dir = root_tmp.join(format!("tempbox-up-{bundle_id}"));
        fs::create_dir_all(&work_dir).map_err(err)?;
        let _cleanup = TempDirGuard(work_dir.clone());
        let archive_path = work_dir.join("archive.7z");

        emit_progress(&app, "upload", &name, "7z 암호화 압축 중…", 0, 1);
        let src_clone = src.clone();
        let arch_clone = archive_path.clone();
        let pw_clone = pw.clone();
        let (orig_size, comp_size, sha) = tauri::async_runtime::spawn_blocking(move || {
            let orig = path_size(&src_clone)?;
            sevenz_rust2::compress_to_path_encrypted(
                &src_clone,
                &arch_clone,
                sevenz_rust2::Password::from(pw_clone.as_str()),
            )
            .map_err(|e| std::io::Error::other(format!("7z 암호화 압축 실패: {e}")))?;
            let comp = fs::metadata(&arch_clone)?.len();
            let sha = sha256_file_short(&arch_clone)?;
            Ok::<_, std::io::Error>((orig, comp, sha))
        })
        .await
        .map_err(err)?
        .map_err(err)?;

        if used.saturating_add(comp_size) > MAX_TOTAL_BYTES {
            let remain_mb = MAX_TOTAL_BYTES.saturating_sub(used) as f64 / (1024.0 * 1024.0);
            let need_mb = comp_size as f64 / (1024.0 * 1024.0);
            return Err(format!(
                "임시 파일함 최대 용량(500 MB)을 초과합니다. (남은 용량 {remain_mb:.1} MB, 압축 크기 {need_mb:.1} MB)"
            ));
        }

        let total_parts = ((comp_size.max(1) - 1) / p_limit + 1) as usize;
        let fref = FolderRef::Id(folder_sid.clone());
        let mut created_ids: Vec<ItemId> = Vec::new();

        let upload_res: CmdResult<()> = async {
            let mut file = File::open(&archive_path).map_err(err)?;
            let mut remaining = comp_size;
            for part_idx in 1..=total_parts {
                let to_read = remaining.min(p_limit) as usize;
                let mut chunk = vec![0_u8; to_read];
                file.read_exact(&mut chunk).map_err(err)?;
                remaining = remaining.saturating_sub(to_read as u64);

                emit_progress(
                    &app,
                    "upload",
                    &name,
                    &format!("업로드 중 ({part_idx}/{total_parts})…"),
                    part_idx - 1,
                    total_parts,
                );
                let meta = PartMeta {
                    id: bundle_id.clone(),
                    part: part_idx,
                    total: total_parts,
                    is_dir,
                    orig_size,
                    comp_size,
                    sha: sha.clone(),
                    name: name.clone(),
                };
                let subj = format_subject_encrypted(&meta, &key)?;
                let body = format!(
                    "Enhanced Outlook 임시 파일함 암호화 보관 항목입니다.\n파트: {part_idx}/{total_parts}\n7일 후 자동 삭제됩니다."
                );
                let item = st
                    .client()
                    .create_draft_in_folder(&fref, &subj, &body)
                    .await
                    .map_err(err)?;
                created_ids.push(item.clone());
                // 서버 첨부 파일명에서도 원본 파일명을 노출하지 않는다.
                let att_name = if total_parts == 1 {
                    format!("eo-{bundle_id}.7z")
                } else {
                    format!("eo-{bundle_id}.7z.{part_idx:03}")
                };
                let att = FileAttachment {
                    name: att_name,
                    content_type: "application/x-7z-compressed".into(),
                    content: chunk,
                    is_inline: false,
                    content_id: None,
                };
                st.client()
                    .create_attachment(&item, &att)
                    .await
                    .map_err(err)?;
                emit_progress(
                    &app,
                    "upload",
                    &name,
                    &format!("업로드 중 ({part_idx}/{total_parts})…"),
                    part_idx,
                    total_parts,
                );
            }
            Ok(())
        }
        .await;

        if let Err(e) = upload_res {
            // 실패 시 이미 올린 미완성 파트는 서버에서 롤백 삭제.
            if !created_ids.is_empty() {
                let _ = st
                    .client()
                    .delete_items(&created_ids, DeleteType::HardDelete)
                    .await;
            }
            return Err(e);
        }
        used = used.saturating_add(comp_size);
        applog::info(format!(
            "임시 파일함 업로드: {name} ({} 파트, 압축 {:.2} MB)",
            total_parts,
            comp_size as f64 / (1024.0 * 1024.0)
        ));
    }

    let parts = fetch_server_parts(&st, &folder_sid).await?;
    Ok(summarize_parts(&parts, true))
}

/// 서버에서 모든 파트를 받아 7z 해제 후 지정 경로에 저장(임시 파일 자동 정리).
#[tauri::command]
pub async fn tempbox_download(app: AppHandle, id: String) -> CmdResult<Option<String>> {
    let st = app.state::<AppState>();
    if !st.client().is_logged_in() {
        return Err("Outlook에 로그인하면 다운로드할 수 있습니다".into());
    }
    if BUSY.swap(true, Ordering::AcqRel) {
        return Err("이미 임시 파일함 작업이 진행 중입니다".into());
    }
    let _busy = BusyGuard;

    let Some(folder_sid) = server_folder_id(&st, false).await? else {
        return Err("임시 파일함이 없습니다".into());
    };
    let all = fetch_server_parts(&st, &folder_sid).await?;
    let mut parts: Vec<ServerPart> = all.into_iter().filter(|p| p.meta.id == id).collect();
    if parts.is_empty() {
        return Err("파일을 찾을 수 없습니다(이미 삭제되었을 수 있습니다)".into());
    }
    parts.sort_by_key(|p| p.meta.part);
    let meta = parts[0].meta.clone();
    if parts.len() != meta.total
        || parts
            .iter()
            .enumerate()
            .any(|(idx, p)| p.meta.part != idx + 1)
    {
        return Err(format!(
            "분할 파일 일부가 누락되어 다운로드할 수 없습니다 ({}/{})",
            parts.len(),
            meta.total
        ));
    }

    // 저장 위치 먼저 묻기.
    let handle = app.clone();
    let default_name = files::safe_file_name(&meta.name);
    let is_dir = meta.is_dir;
    let picked = tauri::async_runtime::spawn_blocking(move || {
        if is_dir {
            handle
                .dialog()
                .file()
                .blocking_pick_folder()
                .and_then(|p| p.into_path().ok())
        } else {
            handle
                .dialog()
                .file()
                .set_file_name(&default_name)
                .blocking_save_file()
                .and_then(|p| p.into_path().ok())
        }
    })
    .await
    .map_err(err)?;
    let Some(dest) = picked else {
        return Ok(None);
    };

    let work_dir = st.root.join("tmp").join(format!("tempbox-dn-{id}"));
    fs::create_dir_all(&work_dir).map_err(err)?;
    let _cleanup = TempDirGuard(work_dir.clone());
    let archive_path = work_dir.join("archive.7z");
    let extract_dir = work_dir.join("out");
    fs::create_dir_all(&extract_dir).map_err(err)?;

    {
        let mut out_file = File::create(&archive_path).map_err(err)?;
        for (idx, p) in parts.iter().enumerate() {
            emit_progress(
                &app,
                "download",
                &meta.name,
                &format!("다운로드 중 ({}/{})…", idx + 1, meta.total),
                idx,
                meta.total,
            );
            let item = ItemId {
                id: p.server_id.clone(),
                change_key: None,
            };
            let raw = st
                .client()
                .get_mime(&[item])
                .await
                .map_err(err)?
                .into_iter()
                .next()
                .ok_or("파트 응답이 비었습니다")?
                .map_err(err)?;
            let parsed = MessageParser::default()
                .parse(&raw)
                .ok_or("파트 EML을 해석할 수 없습니다")?;
            let att = parsed
                .attachments()
                .next()
                .ok_or("파트에 압축 첨부가 없습니다")?;
            out_file.write_all(att.contents()).map_err(err)?;
            emit_progress(
                &app,
                "download",
                &meta.name,
                &format!("다운로드 중 ({}/{})…", idx + 1, meta.total),
                idx + 1,
                meta.total,
            );
        }
    }

    emit_progress(
        &app,
        "download",
        &meta.name,
        "암호 해제 및 압축 해제 중…",
        meta.total,
        meta.total,
    );
    let pw = crypto::account_password(&st)?;
    let arch_clone = archive_path.clone();
    let ext_clone = extract_dir.clone();
    let expected_sha = meta.sha.clone();
    let dest_clone = dest.clone();
    let orig_name = files::safe_file_name(&meta.name);
    let saved_path = tauri::async_runtime::spawn_blocking(move || {
        let actual_sha = sha256_file_short(&arch_clone)?;
        if actual_sha != expected_sha {
            return Err(std::io::Error::other(format!(
                "압축 파일 무결성 검증 실패 (기대 {expected_sha}, 실제 {actual_sha})"
            )));
        }
        // AES-256 암호화 7z 해제(기존 비암호화 v1 파일 하위 호환 폴백).
        if let Err(enc_err) = sevenz_rust2::decompress_file_with_password(
            &arch_clone,
            &ext_clone,
            sevenz_rust2::Password::from(pw.as_str()),
        ) {
            let _ = fs::remove_dir_all(&ext_clone);
            fs::create_dir_all(&ext_clone)?;
            sevenz_rust2::decompress_file(&arch_clone, &ext_clone)
                .map_err(|_| std::io::Error::other(format!("7z 압축 해제 실패: {enc_err}")))?;
        }
        if is_dir {
            let final_dir = dest_clone.join(&orig_name);
            copy_dir_all(&ext_clone, &final_dir)?;
            Ok(final_dir.display().to_string())
        } else {
            // 단일 파일: 해제된 첫 파일을 지정 경로에 저장.
            let extracted = fs::read_dir(&ext_clone)?
                .filter_map(Result::ok)
                .map(|e| e.path())
                .find(|p| p.is_file())
                .ok_or_else(|| std::io::Error::other("압축 안에 파일이 없습니다"))?;
            if let Some(parent) = dest_clone.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(&extracted, &dest_clone)?;
            Ok(dest_clone.display().to_string())
        }
    })
    .await
    .map_err(err)?
    .map_err(err)?;

    Ok(Some(saved_path))
}

/// 임시 파일함 항목 완전 삭제(서버 HardDelete + 로컬 정리).
#[tauri::command]
pub async fn tempbox_delete(app: AppHandle, id: String) -> CmdResult<TempBoxView> {
    let st = app.state::<AppState>();
    if !st.client().is_logged_in() {
        return Err("Outlook에 로그인하면 삭제할 수 있습니다".into());
    }
    let Some(folder_sid) = server_folder_id(&st, false).await? else {
        return tempbox_list(app).await;
    };
    let all = fetch_server_parts(&st, &folder_sid).await?;
    let targets: Vec<ItemId> = all
        .iter()
        .filter(|p| p.meta.id == id)
        .map(|p| ItemId {
            id: p.server_id.clone(),
            change_key: None,
        })
        .collect();
    if !targets.is_empty() {
        st.client()
            .delete_items(&targets, DeleteType::HardDelete)
            .await
            .map_err(err)?;
        purge_local_by_server_ids(&st, &targets);
    }
    let remaining: Vec<ServerPart> = all.into_iter().filter(|p| p.meta.id != id).collect();
    Ok(summarize_parts(&remaining, true))
}

fn purge_local_by_server_ids(st: &AppState, ids: &[ItemId]) {
    let mut local_ids = Vec::new();
    for item in ids {
        if let Ok(Some(id)) = st.store.message_id_by_server_id(&item.id) {
            local_ids.push(id);
        }
    }
    if !local_ids.is_empty() {
        let _ = st.store.purge_messages(&local_ids, now_ms(), None);
    }
}

/// 7일(1주) 지난 임시 파일함 항목을 서버·로컬에서 자동 완전 삭제한다.
pub async fn cleanup_expired(app: &AppHandle) {
    let st = app.state::<AppState>();
    if !st.client().is_logged_in() {
        return;
    }
    {
        let mut last = lock(&LAST_EXPIRE);
        if last.is_some_and(|t| t.elapsed() < EXPIRE_COOLDOWN) {
            return;
        }
        *last = Some(Instant::now());
    }
    let Ok(Some(folder_sid)) = server_folder_id(&st, false).await else {
        return;
    };
    let Ok(parts) = fetch_server_parts(&st, &folder_sid).await else {
        return;
    };
    let cutoff = now_ms() - RETENTION_MS;
    let expired: Vec<ItemId> = parts
        .iter()
        .filter(|p| p.date_ms < cutoff)
        .map(|p| ItemId {
            id: p.server_id.clone(),
            change_key: None,
        })
        .collect();
    if expired.is_empty() {
        return;
    }
    match st
        .client()
        .delete_items(&expired, DeleteType::HardDelete)
        .await
    {
        Ok(_) => {
            purge_local_by_server_ids(&st, &expired);
            applog::info(format!(
                "임시 파일함 만료(7일 경과) {}개 파트 자동 완전 삭제",
                expired.len()
            ));
        }
        Err(e) => applog::warn(format!("임시 파일함 만료 삭제 실패: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subject_round_trip() {
        let key = crypto::key_from_password("test@skbroadband.com-EO");
        let m = PartMeta {
            id: "a1b2c3d4".into(),
            part: 2,
            total: 5,
            is_dir: true,
            orig_size: 123_456_789,
            comp_size: 45_678_901,
            sha: "0123456789abcdef".into(),
            name: "2026 프로젝트 보고서 폴더".into(),
        };
        let s = format_subject_encrypted(&m, &key).unwrap();
        assert!(
            !s.contains("프로젝트"),
            "서버 제목에 원본 파일명이 노출되면 안 됨"
        );
        assert_eq!(parse_subject_with_key(&s, Some(&key)), Some(m));
        assert!(parse_subject_with_key("일반 메일 제목", Some(&key)).is_none());

        // 기존 v1 평문 제목 하위 호환
        let v1 = "[EO-TEMP v1] id=deadbeef part=1/1 kind=file orig=100 comp=50 sha=0123456789abcdef name=기존 파일.pdf";
        let p_v1 = parse_subject_with_key(v1, Some(&key)).unwrap();
        assert_eq!(p_v1.id, "deadbeef");
        assert!(!p_v1.is_dir);
        assert_eq!(p_v1.name, "기존 파일.pdf");
    }

    #[test]
    fn sevenz_file_and_dir_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let pw = "test@skbroadband.com-EO";
        // 1) 단일 파일 암호화 압축/해제
        let f = dir.path().join("hello.txt");
        fs::write(&f, b"enhanced outlook tempbox test content").unwrap();
        let arch = dir.path().join("f.7z");
        sevenz_rust2::compress_to_path_encrypted(&f, &arch, sevenz_rust2::Password::from(pw))
            .unwrap();
        let out_bad = dir.path().join("out_bad");
        assert!(
            sevenz_rust2::decompress_file_with_password(
                &arch,
                &out_bad,
                sevenz_rust2::Password::from("wrong-pass"),
            )
            .is_err()
        );
        let out_f = dir.path().join("out_f");
        sevenz_rust2::decompress_file_with_password(
            &arch,
            &out_f,
            sevenz_rust2::Password::from(pw),
        )
        .unwrap();
        assert_eq!(
            fs::read(out_f.join("hello.txt")).unwrap(),
            b"enhanced outlook tempbox test content"
        );

        // 2) 폴더 암호화 압축/해제
        let sub = dir.path().join("myfolder");
        fs::create_dir_all(sub.join("nested")).unwrap();
        fs::write(sub.join("a.txt"), b"AAA").unwrap();
        fs::write(sub.join("nested").join("b.txt"), b"BBB").unwrap();
        let arch_d = dir.path().join("d.7z");
        sevenz_rust2::compress_to_path_encrypted(&sub, &arch_d, sevenz_rust2::Password::from(pw))
            .unwrap();
        let out_d = dir.path().join("out_d");
        sevenz_rust2::decompress_file_with_password(
            &arch_d,
            &out_d,
            sevenz_rust2::Password::from(pw),
        )
        .unwrap();
        assert_eq!(fs::read(out_d.join("a.txt")).unwrap(), b"AAA");
        assert_eq!(
            fs::read(out_d.join("nested").join("b.txt")).unwrap(),
            b"BBB"
        );

        // 3) 기존 비암호화(평문 v1) 7z 압축 해제 하위 호환
        let arch_plain = dir.path().join("plain.7z");
        sevenz_rust2::compress_to_path(&f, &arch_plain).unwrap();
        let out_plain = dir.path().join("out_plain");
        if sevenz_rust2::decompress_file_with_password(
            &arch_plain,
            &out_plain,
            sevenz_rust2::Password::from(pw),
        )
        .is_err()
        {
            let _ = fs::remove_dir_all(&out_plain);
            fs::create_dir_all(&out_plain).unwrap();
            sevenz_rust2::decompress_file(&arch_plain, &out_plain).unwrap();
        }
        assert_eq!(
            fs::read(out_plain.join("hello.txt")).unwrap(),
            b"enhanced outlook tempbox test content"
        );
    }
}
