//! 메모장 저장소(1.5.0). 로컬 SQLite `notes` 테이블에 보관하고 서버 `메모장` 폴더와 동기화한다.

use rusqlite::{OptionalExtension, Row, params};

use crate::{Result, Store};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteRow {
    pub id: String,
    pub server_item_id: Option<String>,
    pub change_key: Option<String>,
    pub title: String,
    pub body: String,
    pub color: String,
    pub pinned: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub dirty: bool,
    pub deleted: bool,
}

const COLS: &str = "id, server_item_id, change_key, title, body, color, pinned, created_at, updated_at, dirty, deleted";

fn row_of(r: &Row<'_>) -> rusqlite::Result<NoteRow> {
    Ok(NoteRow {
        id: r.get(0)?,
        server_item_id: r.get(1)?,
        change_key: r.get(2)?,
        title: r.get(3)?,
        body: r.get(4)?,
        color: r.get(5)?,
        pinned: r.get(6)?,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
        dirty: r.get(9)?,
        deleted: r.get(10)?,
    })
}

impl Store {
    /// 삭제되지 않은 모든 메모(고정 우선 → 최근 수정순).
    pub fn notes_list(&self) -> Result<Vec<NoteRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM notes WHERE deleted = 0 ORDER BY pinned DESC, updated_at DESC, id ASC"
        ))?;
        let rows = stmt.query_map([], row_of)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// 삭제 대기 포함 모든 메모(동기화용).
    pub fn notes_all(&self) -> Result<Vec<NoteRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM notes"))?;
        let rows = stmt.query_map([], row_of)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn note_get(&self, id: &str) -> Result<Option<NoteRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {COLS} FROM notes WHERE id = ?1"),
                [id],
                row_of,
            )
            .optional()?)
    }

    /// 로컬에서 메모를 생성하거나 수정한다(`dirty = 1`).
    pub fn note_save_local(
        &self,
        id: &str,
        title: &str,
        body: &str,
        color: &str,
        pinned: bool,
        now_ms: i64,
    ) -> Result<NoteRow> {
        let conn = self.conn();
        let updated = conn.execute(
            "UPDATE notes SET title = ?2, body = ?3, color = ?4, pinned = ?5, \
               updated_at = MAX(?6, updated_at + 1), dirty = 1, deleted = 0 \
             WHERE id = ?1",
            params![id, title, body, color, pinned, now_ms],
        )?;
        if updated == 0 {
            conn.execute(
                "INSERT INTO notes(id, title, body, color, pinned, created_at, updated_at, dirty, deleted) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, 1, 0)",
                params![id, title, body, color, pinned, now_ms],
            )?;
        }
        drop(conn);
        Ok(self.note_get(id)?.expect("inserted or updated note"))
    }

    /// 삭제 표시(오프라인이면 로그인 후 서버에서도 삭제되도록 남긴다).
    pub fn note_mark_deleted(&self, id: &str, now_ms: i64) -> Result<Option<NoteRow>> {
        let Some(existing) = self.note_get(id)? else {
            return Ok(None);
        };
        if existing.server_item_id.is_none() {
            // 서버에 올린 적 없는 메모는 바로 지운다.
            self.note_purge(id)?;
            return Ok(Some(existing));
        }
        self.conn().execute(
            "UPDATE notes SET deleted = 1, dirty = 1, updated_at = MAX(?2, updated_at + 1) WHERE id = ?1",
            params![id, now_ms],
        )?;
        self.note_get(id)
    }

    /// 로컬 DB에서 완전히 삭제.
    pub fn note_purge(&self, id: &str) -> Result<()> {
        self.conn()
            .execute("DELETE FROM notes WHERE id = ?1", [id])?;
        Ok(())
    }

    /// 서버에 올린 뒤 동기화 완료 표시(올리는 동안 추가 수정이 없었을 때만 `dirty = 0`).
    pub fn note_mark_synced(
        &self,
        id: &str,
        server_item_id: &str,
        change_key: Option<&str>,
        version_ms: i64,
    ) -> Result<()> {
        self.conn().execute(
            "UPDATE notes SET server_item_id = ?2, change_key = COALESCE(?3, change_key), \
               dirty = CASE WHEN updated_at = ?4 THEN 0 ELSE dirty END \
             WHERE id = ?1",
            params![id, server_item_id, change_key, version_ms],
        )?;
        Ok(())
    }

    /// 서버에서 내려온 메모를 반영한다(로컬 미반영 수정이 없는 경우만).
    #[allow(clippy::too_many_arguments)]
    pub fn note_apply_server(
        &self,
        id: &str,
        server_item_id: &str,
        change_key: Option<&str>,
        title: &str,
        body: &str,
        color: &str,
        pinned: bool,
        date_ms: i64,
    ) -> Result<()> {
        let conn = self.conn();
        let existing: Option<(bool, bool)> = conn
            .query_row(
                "SELECT dirty, deleted FROM notes WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match existing {
            Some((true, _)) | Some((_, true)) => {
                // 로컬에 아직 서버로 올릴 수정·삭제가 있으면 서버 항목 ID만 이어 둔다.
                conn.execute(
                    "UPDATE notes SET server_item_id = COALESCE(server_item_id, ?2) WHERE id = ?1",
                    params![id, server_item_id],
                )?;
            }
            Some((false, false)) => {
                conn.execute(
                    "UPDATE notes SET server_item_id = ?2, change_key = ?3, title = ?4, body = ?5, \
                       color = ?6, pinned = ?7, updated_at = ?8 \
                     WHERE id = ?1",
                    params![
                        id,
                        server_item_id,
                        change_key,
                        title,
                        body,
                        color,
                        pinned,
                        date_ms
                    ],
                )?;
            }
            None => {
                conn.execute(
                    "INSERT INTO notes(id, server_item_id, change_key, title, body, color, pinned, \
                       created_at, updated_at, dirty, deleted) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8, 0, 0)",
                    params![
                        id,
                        server_item_id,
                        change_key,
                        title,
                        body,
                        color,
                        pinned,
                        date_ms
                    ],
                )?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_crud_and_sync_state() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let n = store
            .note_save_local("abcd1234", "할 일", "장보기", "yellow", true, 1000)
            .unwrap();
        assert!(n.dirty && n.pinned && !n.deleted);
        store
            .note_mark_synced("abcd1234", "SRV1", Some("CK1"), n.updated_at)
            .unwrap();
        let n2 = store.note_get("abcd1234").unwrap().unwrap();
        assert!(!n2.dirty);
        assert_eq!(n2.server_item_id.as_deref(), Some("SRV1"));

        // 서버에서 갱신 내려옴
        store
            .note_apply_server(
                "abcd1234",
                "SRV1",
                Some("CK2"),
                "할 일2",
                "우유",
                "blue",
                false,
                2000,
            )
            .unwrap();
        let n3 = store.note_get("abcd1234").unwrap().unwrap();
        assert_eq!(n3.title, "할 일2");
        assert_eq!(n3.body, "우유");
        assert_eq!(n3.color, "blue");
        assert!(!n3.pinned);

        // 삭제 표시 -> 완전 삭제
        store.note_mark_deleted("abcd1234", 3000).unwrap();
        assert!(store.notes_list().unwrap().is_empty());
        assert_eq!(store.notes_all().unwrap().len(), 1);
        store.note_purge("abcd1234").unwrap();
        assert!(store.notes_all().unwrap().is_empty());
    }
}
