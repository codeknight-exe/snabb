use crate::models::{AppSettings, DownloadItem, DownloadStatus, SegmentInfo};
use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).context("Failed to create DB directory")?;
        }
        let conn = Connection::open(path).context("Failed to open SQLite database")?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS downloads (
                id TEXT PRIMARY KEY,
                url TEXT NOT NULL,
                final_url TEXT,
                filename TEXT NOT NULL,
                save_dir TEXT NOT NULL,
                save_path TEXT NOT NULL,
                total_size INTEGER,
                downloaded_bytes INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL,
                accept_ranges INTEGER NOT NULL DEFAULT 0,
                max_connections INTEGER NOT NULL DEFAULT 8,
                content_type TEXT,
                etag TEXT,
                cookies TEXT,
                referer TEXT,
                user_agent TEXT,
                error_message TEXT,
                created_at INTEGER NOT NULL,
                completed_at INTEGER
            );

            CREATE TABLE IF NOT EXISTS segments (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                download_id TEXT NOT NULL,
                idx INTEGER NOT NULL,
                start_byte INTEGER NOT NULL,
                end_byte INTEGER NOT NULL,
                downloaded_bytes INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL DEFAULT 'pending',
                UNIQUE(download_id, idx),
                FOREIGN KEY (download_id) REFERENCES downloads(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_segments_download_id ON segments(download_id);
            ",
        )
        .context("Failed to initialize SQLite schema")?;

        // Crash recovery: flip any in-flight downloads back to paused so resume works cleanly.
        conn.execute(
            "UPDATE downloads SET status = 'paused' WHERE status IN ('downloading', 'probing')",
            [],
        )?;
        conn.execute(
            "UPDATE segments SET status = 'paused' WHERE status = 'downloading'",
            [],
        )?;

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn insert_download(&self, item: &DownloadItem) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO downloads (
                id, url, final_url, filename, save_dir, save_path, total_size,
                downloaded_bytes, status, accept_ranges, max_connections,
                content_type, etag, cookies, referer, user_agent, error_message,
                created_at, completed_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
            params![
                item.id,
                item.url,
                item.final_url,
                item.filename,
                item.save_dir,
                item.save_path,
                item.total_size.map(|v| v as i64),
                item.downloaded_bytes as i64,
                item.status.as_str(),
                if item.accept_ranges { 1 } else { 0 },
                item.max_connections as i64,
                item.content_type,
                item.etag,
                item.cookies,
                item.referer,
                item.user_agent,
                item.error_message,
                item.created_at,
                item.completed_at,
            ],
        )?;
        Ok(())
    }

    pub fn update_download_meta(
        &self,
        id: &str,
        final_url: &str,
        filename: &str,
        save_path: &str,
        total_size: Option<u64>,
        accept_ranges: bool,
        content_type: Option<&str>,
        etag: Option<&str>,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE downloads SET
                final_url = ?2, filename = ?3, save_path = ?4, total_size = ?5,
                accept_ranges = ?6, content_type = ?7, etag = ?8
             WHERE id = ?1",
            params![
                id,
                final_url,
                filename,
                save_path,
                total_size.map(|v| v as i64),
                if accept_ranges { 1 } else { 0 },
                content_type,
                etag,
            ],
        )?;
        Ok(())
    }

    pub fn update_status(
        &self,
        id: &str,
        status: DownloadStatus,
        error_message: Option<&str>,
        completed_at: Option<i64>,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE downloads SET status = ?2, error_message = ?3, completed_at = COALESCE(?4, completed_at) WHERE id = ?1",
            params![id, status.as_str(), error_message, completed_at],
        )?;
        Ok(())
    }

    pub fn update_downloaded_bytes(&self, id: &str, bytes: u64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE downloads SET downloaded_bytes = ?2 WHERE id = ?1",
            params![id, bytes as i64],
        )?;
        Ok(())
    }

    pub fn replace_segments(&self, download_id: &str, segments: &[SegmentInfo]) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM segments WHERE download_id = ?1", params![download_id])?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO segments (download_id, idx, start_byte, end_byte, downloaded_bytes, status)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for seg in segments {
                stmt.execute(params![
                    download_id,
                    seg.idx,
                    seg.start_byte as i64,
                    seg.end_byte as i64,
                    seg.downloaded_bytes as i64,
                    seg.status,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn persist_progress(&self, download_id: &str, total_downloaded: u64, segments: &[SegmentInfo]) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE downloads SET downloaded_bytes = ?2 WHERE id = ?1",
            params![download_id, total_downloaded as i64],
        )?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO segments (download_id, idx, start_byte, end_byte, downloaded_bytes, status)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(download_id, idx) DO UPDATE SET
                   start_byte = excluded.start_byte,
                   end_byte = excluded.end_byte,
                   downloaded_bytes = excluded.downloaded_bytes,
                   status = excluded.status",
            )?;
            for seg in segments {
                stmt.execute(params![
                    download_id,
                    seg.idx,
                    seg.start_byte as i64,
                    seg.end_byte as i64,
                    seg.downloaded_bytes as i64,
                    seg.status,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn delete_download(&self, id: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().unwrap();
        let save_path: Option<String> = conn
            .query_row("SELECT save_path FROM downloads WHERE id = ?1", params![id], |r| r.get(0))
            .optional()?;
        conn.execute("DELETE FROM downloads WHERE id = ?1", params![id])?;
        Ok(save_path)
    }

    pub fn get_download(&self, id: &str) -> Result<Option<DownloadItem>> {
        let conn = self.conn.lock().unwrap();
        let mut item = conn
            .query_row(
                "SELECT id, url, final_url, filename, save_dir, save_path, total_size,
                        downloaded_bytes, status, accept_ranges, max_connections,
                        content_type, etag, cookies, referer, user_agent, error_message,
                        created_at, completed_at
                 FROM downloads WHERE id = ?1",
                params![id],
                row_to_download,
            )
            .optional()?;
        if let Some(ref mut dl) = item {
            dl.segments = load_segments(&conn, &dl.id)?;
        }
        Ok(item)
    }

    pub fn list_downloads(&self) -> Result<Vec<DownloadItem>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, url, final_url, filename, save_dir, save_path, total_size,
                    downloaded_bytes, status, accept_ranges, max_connections,
                    content_type, etag, cookies, referer, user_agent, error_message,
                    created_at, completed_at
             FROM downloads
             ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], row_to_download)?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        for item in &mut items {
            item.segments = load_segments(&conn, &item.id)?;
        }
        Ok(items)
    }

    pub fn get_settings(&self, default_save_dir: &str) -> Result<AppSettings> {
        let conn = self.conn.lock().unwrap();
        let get = |key: &str| -> Result<Option<String>> {
            Ok(conn
                .query_row("SELECT value FROM settings WHERE key = ?1", params![key], |r| r.get(0))
                .optional()?)
        };

        let saved_dir = get("default_save_dir")?.unwrap_or_else(|| default_save_dir.to_string());
        let default_connections = get("default_connections")?
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(8)
            .clamp(1, 32);
        let speed_limit_kbps = get("speed_limit_kbps")?
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        let bridge_port = get("bridge_port")?
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(17892);
        let bridge_token = match get("bridge_token")? {
            Some(t) if !t.is_empty() => t,
            _ => {
                let token = uuid::Uuid::new_v4().to_string().replace('-', "");
                conn.execute(
                    "INSERT INTO settings (key, value) VALUES ('bridge_token', ?1)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![&token],
                )?;
                token
            }
        };
        let start_on_add = get("start_on_add")?
            .map(|v| v == "true" || v == "1")
            .unwrap_or(true);

        Ok(AppSettings {
            default_save_dir: saved_dir,
            default_connections,
            speed_limit_kbps,
            bridge_port,
            bridge_token,
            start_on_add,
        })
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let pairs = [
            ("default_save_dir", settings.default_save_dir.clone()),
            ("default_connections", settings.default_connections.clamp(1, 32).to_string()),
            ("speed_limit_kbps", settings.speed_limit_kbps.to_string()),
            ("bridge_port", settings.bridge_port.to_string()),
            ("bridge_token", settings.bridge_token.clone()),
            ("start_on_add", if settings.start_on_add { "true" } else { "false" }.to_string()),
        ];
        for (k, v) in pairs {
            tx.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![k, v],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

fn row_to_download(row: &rusqlite::Row<'_>) -> rusqlite::Result<DownloadItem> {
    let total_size: Option<i64> = row.get(6)?;
    let downloaded_bytes: i64 = row.get(7)?;
    let status_str: String = row.get(8)?;
    let accept_ranges: i64 = row.get(9)?;
    let max_connections: i64 = row.get(10)?;

    Ok(DownloadItem {
        id: row.get(0)?,
        url: row.get(1)?,
        final_url: row.get(2)?,
        filename: row.get(3)?,
        save_dir: row.get(4)?,
        save_path: row.get(5)?,
        total_size: total_size.map(|v| v.max(0) as u64),
        downloaded_bytes: downloaded_bytes.max(0) as u64,
        status: DownloadStatus::from_str_lossy(&status_str),
        speed_bps: 0,
        eta_seconds: None,
        accept_ranges: accept_ranges != 0,
        max_connections: (max_connections.max(1) as u32).min(32),
        active_connections: 0,
        content_type: row.get(11)?,
        etag: row.get(12)?,
        cookies: row.get(13)?,
        referer: row.get(14)?,
        user_agent: row.get(15)?,
        error_message: row.get(16)?,
        created_at: row.get(17)?,
        completed_at: row.get(18)?,
        segments: Vec::new(),
    })
}

fn load_segments(conn: &Connection, download_id: &str) -> Result<Vec<SegmentInfo>> {
    let mut stmt = conn.prepare(
        "SELECT id, download_id, idx, start_byte, end_byte, downloaded_bytes, status
         FROM segments
         WHERE download_id = ?1
         ORDER BY idx ASC",
    )?;
    let rows = stmt.query_map(params![download_id], |r| {
        Ok(SegmentInfo {
            id: r.get(0)?,
            download_id: r.get(1)?,
            idx: r.get(2)?,
            start_byte: r.get::<_, i64>(3)?.max(0) as u64,
            end_byte: r.get::<_, i64>(4)?.max(0) as u64,
            downloaded_bytes: r.get::<_, i64>(5)?.max(0) as u64,
            status: r.get(6)?,
        })
    })?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}
