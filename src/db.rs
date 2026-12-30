use crate::config::ExclusionMatcher;
use crate::models::{
    AppSettings, DbStats, MediaItem, MediaType, ScannedFileEntry, ThumbState,
};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Single SQLite index & thumbnail cache database.
/// Configured with low RAM limits and WAL mode so background updates never block the UI.
pub struct GalleryDb {
    conn: Connection,
    path: PathBuf,
}

impl GalleryDb {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        Self::open_with_cache_kb(path, 8000)
    }

    pub fn open_with_cache_kb(path: &Path, cache_kb: i64) -> rusqlite::Result<Self> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let pragma = format!(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA cache_size = -{cache_kb};
             PRAGMA temp_store = MEMORY;
             PRAGMA mmap_size = 0;
             PRAGMA foreign_keys = ON;"
        );
        conn.execute_batch(&pragma)?;
        let db = Self {
            conn,
            path: path.to_path_buf(),
        };
        db.init_schema()?;
        Ok(db)
    }

    fn init_schema(&self) -> rusqlite::Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS files (
                id              INTEGER PRIMARY KEY AUTOINCREMENT,
                path            TEXT NOT NULL UNIQUE COLLATE NOCASE,
                drive           TEXT NOT NULL,
                folder          TEXT NOT NULL,
                folder_name     TEXT NOT NULL,
                file_name       TEXT NOT NULL,
                ext             TEXT NOT NULL,
                media_type      INTEGER NOT NULL,
                size_bytes      INTEGER NOT NULL,
                mtime_secs      INTEGER NOT NULL,
                ctime_secs      INTEGER NOT NULL,
                date_taken_secs INTEGER NOT NULL DEFAULT 0,
                width           INTEGER NOT NULL DEFAULT 0,
                height          INTEGER NOT NULL DEFAULT 0,
                duration_ms     INTEGER NOT NULL DEFAULT 0,
                orientation     INTEGER NOT NULL DEFAULT 1,
                camera_model    TEXT,
                is_favorite     INTEGER NOT NULL DEFAULT 0,
                thumb_state     INTEGER NOT NULL DEFAULT 0,
                last_seen_gen   INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_files_drive_folder ON files(drive, folder);
            CREATE INDEX IF NOT EXISTS idx_files_thumb_state ON files(thumb_state);
            CREATE INDEX IF NOT EXISTS idx_files_mtime ON files(mtime_secs DESC);

            CREATE TABLE IF NOT EXISTS thumbnails (
                file_id     INTEGER PRIMARY KEY,
                jpeg_bytes  BLOB NOT NULL,
                thumb_w     INTEGER NOT NULL,
                thumb_h     INTEGER NOT NULL,
                updated_at  INTEGER NOT NULL,
                FOREIGN KEY(file_id) REFERENCES files(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS settings (
                key   TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS meta (
                key   TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );",
        )?;
        Ok(())
    }

    pub fn load_settings(&self) -> AppSettings {
        let res: rusqlite::Result<Option<String>> = self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'app_settings'",
                [],
                |r| r.get(0),
            )
            .optional();
        if let Ok(Some(json)) = res
            && let Ok(parsed) = serde_json::from_str::<AppSettings>(&json)
        {
            return parsed;
        }
        AppSettings::default()
    }

    pub fn save_settings(&self, settings: &AppSettings) -> rusqlite::Result<()> {
        let json = serde_json::to_string(settings).unwrap_or_else(|_| "{}".to_string());
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES ('app_settings', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![json],
        )?;
        Ok(())
    }

    pub fn get_meta_i64(&self, key: &str) -> i64 {
        self.conn
            .query_row("SELECT value FROM meta WHERE key = ?1", params![key], |r| {
                let s: String = r.get(0)?;
                Ok(s.parse::<i64>().unwrap_or(0))
            })
            .optional()
            .ok()
            .flatten()
            .unwrap_or(0)
    }

    pub fn set_meta_i64(&self, key: &str, val: i64) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, val.to_string()],
        )?;
        Ok(())
    }

    pub fn next_scan_gen(&self) -> rusqlite::Result<i64> {
        let next = self.get_meta_i64("scan_gen") + 1;
        self.set_meta_i64("scan_gen", next)?;
        Ok(next)
    }

    /// Load lightweight metadata for all indexed files (never touches thumbnail blobs).
    pub fn load_all_items(&self) -> rusqlite::Result<Vec<MediaItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, path, drive, folder, folder_name, file_name, ext, media_type,
                    size_bytes, mtime_secs, ctime_secs, date_taken_secs, width, height,
                    duration_ms, orientation, camera_model, is_favorite, thumb_state
             FROM files",
        )?;

        let mut drive_intern: HashMap<String, Arc<str>> = HashMap::new();
        let mut folder_intern: HashMap<String, Arc<str>> = HashMap::new();
        let mut fname_intern: HashMap<String, Arc<str>> = HashMap::new();

        let rows = stmt.query_map([], |r| {
            let drive_s: String = r.get(2)?;
            let folder_s: String = r.get(3)?;
            let fname_s: String = r.get(4)?;
            let file_name_s: String = r.get(5)?;
            let ext_s: String = r.get(6)?;
            let cam_s: Option<String> = r.get(16)?;
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                drive_s,
                folder_s,
                fname_s,
                file_name_s,
                ext_s,
                r.get::<_, u8>(7)?,
                r.get::<_, i64>(8)?.max(0) as u64,
                r.get::<_, i64>(9)?,
                r.get::<_, i64>(10)?,
                r.get::<_, i64>(11)?,
                r.get::<_, i64>(12)?.max(0) as u32,
                r.get::<_, i64>(13)?.max(0) as u32,
                r.get::<_, i64>(14)?.max(0) as u64,
                r.get::<_, u8>(15)?,
                cam_s,
                r.get::<_, i64>(17)? != 0,
                r.get::<_, u8>(18)?,
            ))
        })?;

        let mut items = Vec::new();
        for row in rows {
            let (
                id,
                path,
                drive_s,
                folder_s,
                fname_s,
                file_name_s,
                ext_s,
                media_type,
                size_bytes,
                mtime_secs,
                ctime_secs,
                date_taken_secs,
                width,
                height,
                duration_ms,
                orientation,
                cam_s,
                is_favorite,
                thumb_state,
            ) = row?;

            let drive = if let Some(d) = drive_intern.get(&drive_s) {
                Arc::clone(d)
            } else {
                let a: Arc<str> = Arc::from(drive_s.as_str());
                drive_intern.insert(drive_s, Arc::clone(&a));
                a
            };
            let folder = if let Some(f) = folder_intern.get(&folder_s) {
                Arc::clone(f)
            } else {
                let a: Arc<str> = Arc::from(folder_s.as_str());
                folder_intern.insert(folder_s, Arc::clone(&a));
                a
            };
            let folder_name = if let Some(fnm) = fname_intern.get(&fname_s) {
                Arc::clone(fnm)
            } else {
                let a: Arc<str> = Arc::from(fname_s.as_str());
                fname_intern.insert(fname_s, Arc::clone(&a));
                a
            };

            items.push(MediaItem {
                id,
                path,
                drive,
                folder,
                folder_name,
                file_name: file_name_s.into_boxed_str(),
                ext: ext_s.into_boxed_str(),
                media_type: MediaType::from_u8(media_type),
                size_bytes,
                mtime_secs,
                ctime_secs,
                date_taken_secs,
                width,
                height,
                duration_ms,
                orientation,
                camera_model: cam_s.map(|s| s.into_boxed_str()),
                is_favorite,
                thumb_state: ThumbState::from_u8(thumb_state),
            });
        }
        Ok(items)
    }

    /// Map lowercase paths -> (id, size_bytes, mtime_secs) for ultra-fast incremental diffing.
    pub fn load_fingerprint_map(&self) -> rusqlite::Result<HashMap<String, (i64, u64, i64)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, path, size_bytes, mtime_secs FROM files")?;
        let mut map = HashMap::new();
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?.max(0) as u64,
                r.get::<_, i64>(3)?,
            ))
        })?;
        for row in rows {
            let (id, path, size, mtime) = row?;
            map.insert(path.to_ascii_lowercase(), (id, size, mtime));
        }
        Ok(map)
    }

    /// Upsert a batch of scanned files inside a single SQLite transaction.
    /// Returns `(added_items, updated_items)`.
    pub fn upsert_files_batch(
        &mut self,
        entries: &[ScannedFileEntry],
        scan_gen: i64,
    ) -> rusqlite::Result<(Vec<MediaItem>, Vec<MediaItem>)> {
        let tx = self.conn.transaction()?;
        let mut added = Vec::new();
        let mut updated = Vec::new();

        {
            let mut select_stmt = tx.prepare_cached(
                "SELECT id, size_bytes, mtime_secs, is_favorite, thumb_state,
                        date_taken_secs, width, height, duration_ms, orientation, camera_model
                 FROM files WHERE path = ?1",
            )?;
            let mut insert_stmt = tx.prepare_cached(
                "INSERT INTO files
                 (path, drive, folder, folder_name, file_name, ext, media_type,
                  size_bytes, mtime_secs, ctime_secs, last_seen_gen, thumb_state)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0)",
            )?;
            let mut touch_stmt =
                tx.prepare_cached("UPDATE files SET last_seen_gen = ?2 WHERE id = ?1")?;
            let mut update_stmt = tx.prepare_cached(
                "UPDATE files
                 SET drive = ?2, folder = ?3, folder_name = ?4, file_name = ?5, ext = ?6,
                     media_type = ?7, size_bytes = ?8, mtime_secs = ?9, ctime_secs = ?10,
                     thumb_state = 0, last_seen_gen = ?11
                 WHERE id = ?1",
            )?;

            for e in entries {
                let existing: Option<(
                    i64,
                    i64,
                    i64,
                    i64,
                    u8,
                    i64,
                    i64,
                    i64,
                    i64,
                    u8,
                    Option<String>,
                )> = select_stmt
                    .query_row(params![e.path], |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                            r.get(6)?,
                            r.get(7)?,
                            r.get(8)?,
                            r.get(9)?,
                            r.get(10)?,
                        ))
                    })
                    .optional()?;

                match existing {
                    None => {
                        insert_stmt.execute(params![
                            e.path,
                            e.drive,
                            e.folder,
                            e.folder_name,
                            e.file_name,
                            e.ext,
                            e.media_type.as_u8(),
                            e.size_bytes as i64,
                            e.mtime_secs,
                            e.ctime_secs,
                            scan_gen,
                        ])?;
                        let id = tx.last_insert_rowid();
                        added.push(MediaItem {
                            id,
                            path: e.path.clone(),
                            drive: Arc::from(e.drive.as_str()),
                            folder: Arc::from(e.folder.as_str()),
                            folder_name: Arc::from(e.folder_name.as_str()),
                            file_name: e.file_name.clone().into_boxed_str(),
                            ext: e.ext.clone().into_boxed_str(),
                            media_type: e.media_type,
                            size_bytes: e.size_bytes,
                            mtime_secs: e.mtime_secs,
                            ctime_secs: e.ctime_secs,
                            date_taken_secs: 0,
                            width: 0,
                            height: 0,
                            duration_ms: 0,
                            orientation: 1,
                            camera_model: None,
                            is_favorite: false,
                            thumb_state: ThumbState::Pending,
                        });
                    }
                    Some((
                        id,
                        old_size,
                        old_mtime,
                        is_fav,
                        thumb_state,
                        dt_taken,
                        w,
                        h,
                        dur,
                        orient,
                        cam,
                    )) => {
                        if old_size as u64 != e.size_bytes || old_mtime != e.mtime_secs {
                            update_stmt.execute(params![
                                id,
                                e.drive,
                                e.folder,
                                e.folder_name,
                                e.file_name,
                                e.ext,
                                e.media_type.as_u8(),
                                e.size_bytes as i64,
                                e.mtime_secs,
                                e.ctime_secs,
                                scan_gen,
                            ])?;
                            updated.push(MediaItem {
                                id,
                                path: e.path.clone(),
                                drive: Arc::from(e.drive.as_str()),
                                folder: Arc::from(e.folder.as_str()),
                                folder_name: Arc::from(e.folder_name.as_str()),
                                file_name: e.file_name.clone().into_boxed_str(),
                                ext: e.ext.clone().into_boxed_str(),
                                media_type: e.media_type,
                                size_bytes: e.size_bytes,
                                mtime_secs: e.mtime_secs,
                                ctime_secs: e.ctime_secs,
                                date_taken_secs: dt_taken,
                                width: w.max(0) as u32,
                                height: h.max(0) as u32,
                                duration_ms: dur.max(0) as u64,
                                orientation: orient,
                                camera_model: cam.map(|s| s.into_boxed_str()),
                                is_favorite: is_fav != 0,
                                thumb_state: ThumbState::Pending,
                            });
                        } else {
                            if scan_gen > 0 {
                                touch_stmt.execute(params![id, scan_gen])?;
                            }
                            let _ = thumb_state;
                        }
                    }
                }
            }
        }

        tx.commit()?;
        Ok((added, updated))
    }

    /// Touch a single unchanged file's scan generation (for fast incremental walks).
    pub fn mark_seen_batch(&mut self, ids: &[i64], scan_gen: i64) -> rusqlite::Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut stmt =
                tx.prepare_cached("UPDATE files SET last_seen_gen = ?2 WHERE id = ?1")?;
            for &id in ids {
                stmt.execute(params![id, scan_gen])?;
            }
        }
        tx.commit()
    }

    /// Remove files that were not seen in the completed full scan generation.
    pub fn prune_unseen(&mut self, scan_gen: i64) -> rusqlite::Result<Vec<i64>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM files WHERE last_seen_gen < ?1")?;
        let ids: Vec<i64> = stmt
            .query_map(params![scan_gen], |r| r.get(0))?
            .filter_map(Result::ok)
            .collect();
        drop(stmt);

        if !ids.is_empty() {
            self.conn.execute(
                "DELETE FROM files WHERE last_seen_gen < ?1",
                params![scan_gen],
            )?;
        }
        Ok(ids)
    }

    pub fn delete_by_paths(&mut self, paths: &[String]) -> rusqlite::Result<Vec<i64>> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let tx = self.conn.transaction()?;
        let mut removed = Vec::new();
        {
            let mut sel = tx.prepare_cached("SELECT id FROM files WHERE path = ?1")?;
            let mut del = tx.prepare_cached("DELETE FROM files WHERE id = ?1")?;
            for p in paths {
                if let Ok(id) = sel.query_row(params![p], |r| r.get::<_, i64>(0)) {
                    del.execute(params![id])?;
                    removed.push(id);
                }
            }
        }
        tx.commit()?;
        Ok(removed)
    }

    pub fn delete_by_ids(&mut self, ids: &[i64]) -> rusqlite::Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut del = tx.prepare_cached("DELETE FROM files WHERE id = ?1")?;
            for &id in ids {
                del.execute(params![id])?;
            }
        }
        tx.commit()
    }

    /// Immediately prune entries matching the updated exclusion rules.
    pub fn prune_excluded(&mut self, matcher: &ExclusionMatcher) -> rusqlite::Result<Vec<i64>> {
        let all: Vec<(i64, String)> = {
            let mut stmt = self.conn.prepare("SELECT id, path FROM files")?;
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .filter_map(Result::ok)
                .collect()
        };
        let to_remove: Vec<i64> = all
            .into_iter()
            .filter(|(_, p)| matcher.is_path_str_excluded(p, false))
            .map(|(id, _)| id)
            .collect();
        self.delete_by_ids(&to_remove)?;
        Ok(to_remove)
    }

    pub fn set_favorite(&self, id: i64, fav: bool) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE files SET is_favorite = ?2 WHERE id = ?1",
            params![id, if fav { 1 } else { 0 }],
        )?;
        Ok(())
    }

    pub fn load_thumbnail(&self, file_id: i64) -> Option<(Vec<u8>, u32, u32)> {
        self.conn
            .query_row(
                "SELECT jpeg_bytes, thumb_w, thumb_h FROM thumbnails WHERE file_id = ?1",
                params![file_id],
                |r| {
                    Ok((
                        r.get::<_, Vec<u8>>(0)?,
                        r.get::<_, i64>(1)?.max(0) as u32,
                        r.get::<_, i64>(2)?.max(0) as u32,
                    ))
                },
            )
            .optional()
            .ok()
            .flatten()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn save_thumbnail_and_meta(
        &self,
        file_id: i64,
        jpeg_bytes: &[u8],
        thumb_w: u32,
        thumb_h: u32,
        orig_w: u32,
        orig_h: u32,
        duration_ms: u64,
        date_taken_secs: i64,
        orientation: u8,
        camera_model: Option<&str>,
    ) -> rusqlite::Result<()> {
        let now = chrono::Utc::now().timestamp();
        self.conn.execute(
            "INSERT INTO thumbnails (file_id, jpeg_bytes, thumb_w, thumb_h, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(file_id) DO UPDATE SET
               jpeg_bytes = excluded.jpeg_bytes,
               thumb_w = excluded.thumb_w,
               thumb_h = excluded.thumb_h,
               updated_at = excluded.updated_at",
            params![file_id, jpeg_bytes, thumb_w as i64, thumb_h as i64, now],
        )?;
        self.conn.execute(
            "UPDATE files SET
               thumb_state = 1,
               width = CASE WHEN ?2 > 0 THEN ?2 ELSE width END,
               height = CASE WHEN ?3 > 0 THEN ?3 ELSE height END,
               duration_ms = CASE WHEN ?4 > 0 THEN ?4 ELSE duration_ms END,
               date_taken_secs = CASE WHEN ?5 > 0 THEN ?5 ELSE date_taken_secs END,
               orientation = CASE WHEN ?6 > 0 THEN ?6 ELSE orientation END,
               camera_model = COALESCE(?7, camera_model)
             WHERE id = ?1",
            params![
                file_id,
                orig_w as i64,
                orig_h as i64,
                duration_ms as i64,
                date_taken_secs,
                orientation as i64,
                camera_model,
            ],
        )?;
        Ok(())
    }

    pub fn mark_thumb_failed(&self, file_id: i64) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE files SET thumb_state = 2 WHERE id = ?1",
            params![file_id],
        )?;
        Ok(())
    }

    pub fn reset_failed_thumbnails(&self) -> rusqlite::Result<usize> {
        self.conn
            .execute("UPDATE files SET thumb_state = 0 WHERE thumb_state = 2", [])
    }

    /// Re-queue FFmpeg-decoded formats that may have been marked failed during a run without FFmpeg.
    pub fn reset_failed_ffmpeg_thumbnails(&self) -> rusqlite::Result<usize> {
        self.conn.execute(
            "UPDATE files SET thumb_state = 0
             WHERE thumb_state = 2
               AND (media_type = 1 OR lower(ext) IN ('heic','heif','heics','heifs','hif','avif','avifs','dng','raw','cr2','cr3','nef','arw','orf','rw2','raf','srw','pef','jxl'))",
            [],
        )
    }

    pub fn clear_thumbnail_cache(&self) -> rusqlite::Result<()> {
        self.conn.execute_batch(
            "DELETE FROM thumbnails;
             UPDATE files SET thumb_state = 0;",
        )?;
        Ok(())
    }

    pub fn vacuum(&self) -> rusqlite::Result<()> {
        self.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;")?;
        Ok(())
    }

    /// Return file IDs whose thumbnail has not yet been generated (up to `limit`).
    /// Strictly prioritizes:
    ///   0) HEIC/HEIF files in `priority_folder` and all of its subfolders
    ///   1) Any other image/video in `priority_folder` and all of its subfolders
    ///   2) HEIC/HEIF files anywhere in the library
    ///   3) All remaining missing image/video thumbnails (newest first)
    pub fn pending_thumb_ids_prioritized(
        &self,
        limit: usize,
        priority_folder: Option<&str>,
    ) -> Vec<(i64, String, MediaType, String)> {
        if let Some(pf) = priority_folder
            && !pf.trim().is_empty()
        {
            let norm = pf.replace('/', "\\").trim_end_matches('\\').to_string();
            let prefix_like = format!("{}\\%", norm);
            let mut stmt = match self.conn.prepare(
                "SELECT id, path, media_type, ext FROM files
                 WHERE thumb_state = 0
                 ORDER BY
                   CASE
                     WHEN (folder = ?1 COLLATE NOCASE OR folder LIKE ?2 COLLATE NOCASE)
                          AND lower(ext) IN ('heic','heif','heics','heifs','hif') THEN 0
                     WHEN (folder = ?1 COLLATE NOCASE OR folder LIKE ?2 COLLATE NOCASE) THEN 1
                     WHEN lower(ext) IN ('heic','heif','heics','heifs','hif') THEN 2
                     ELSE 3
                   END ASC,
                   mtime_secs DESC
                 LIMIT ?3",
            ) {
                Ok(s) => s,
                Err(_) => return Vec::new(),
            };
            return stmt
                .query_map(params![norm, prefix_like, limit as i64], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        MediaType::from_u8(r.get::<_, u8>(2)?),
                        r.get(3)?,
                    ))
                })
                .map(|it| it.filter_map(Result::ok).collect())
                .unwrap_or_default();
        }

        let mut stmt = match self.conn.prepare(
            "SELECT id, path, media_type, ext FROM files
             WHERE thumb_state = 0
             ORDER BY
               CASE
                 WHEN lower(ext) IN ('heic','heif','heics','heifs','hif') THEN 0
                 ELSE 1
               END ASC,
               mtime_secs DESC
             LIMIT ?1",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        stmt.query_map(params![limit as i64], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                MediaType::from_u8(r.get::<_, u8>(2)?),
                r.get(3)?,
            ))
        })
        .map(|it| it.filter_map(Result::ok).collect())
        .unwrap_or_default()
    }

    pub fn stats(&self) -> DbStats {
        let db_size_bytes = std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        let wal_path = format!("{}-wal", self.path.to_string_lossy());
        let wal_size_bytes = std::fs::metadata(wal_path).map(|m| m.len()).unwrap_or(0);

        let (total_files, photo_count, video_count, heic_count, favorite_count, ready, pending, failed) =
            self.conn
                .query_row(
                    "SELECT
                        COUNT(*),
                        SUM(CASE WHEN media_type = 0 THEN 1 ELSE 0 END),
                        SUM(CASE WHEN media_type = 1 THEN 1 ELSE 0 END),
                        SUM(CASE WHEN lower(ext) IN ('heic','heif','heics','heifs','hif') THEN 1 ELSE 0 END),
                        SUM(CASE WHEN is_favorite = 1 THEN 1 ELSE 0 END),
                        SUM(CASE WHEN thumb_state = 1 THEN 1 ELSE 0 END),
                        SUM(CASE WHEN thumb_state = 0 THEN 1 ELSE 0 END),
                        SUM(CASE WHEN thumb_state = 2 THEN 1 ELSE 0 END)
                     FROM files",
                    [],
                    |r| {
                        Ok((
                            r.get::<_, i64>(0).unwrap_or(0).max(0) as u64,
                            r.get::<_, Option<i64>>(1).unwrap_or(None).unwrap_or(0).max(0) as u64,
                            r.get::<_, Option<i64>>(2).unwrap_or(None).unwrap_or(0).max(0) as u64,
                            r.get::<_, Option<i64>>(3).unwrap_or(None).unwrap_or(0).max(0) as u64,
                            r.get::<_, Option<i64>>(4).unwrap_or(None).unwrap_or(0).max(0) as u64,
                            r.get::<_, Option<i64>>(5).unwrap_or(None).unwrap_or(0).max(0) as u64,
                            r.get::<_, Option<i64>>(6).unwrap_or(None).unwrap_or(0).max(0) as u64,
                            r.get::<_, Option<i64>>(7).unwrap_or(None).unwrap_or(0).max(0) as u64,
                        ))
                    },
                )
                .unwrap_or_default();

        let thumb_blob_bytes: u64 = self
            .conn
            .query_row(
                "SELECT COALESCE(SUM(length(jpeg_bytes)), 0) FROM thumbnails",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
            .max(0) as u64;

        DbStats {
            db_path: self.path.to_string_lossy().to_string(),
            db_size_bytes,
            wal_size_bytes,
            total_files,
            photo_count,
            video_count,
            heic_count,
            favorite_count,
            thumb_ready_count: ready,
            thumb_pending_count: pending,
            thumb_failed_count: failed,
            thumb_blob_bytes,
        }
    }
}
