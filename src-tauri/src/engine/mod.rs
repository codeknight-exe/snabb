pub mod probe;
pub mod segment;
pub mod writer;

use crate::db::Db;
use crate::models::{
    AddDownloadRequest, AppSettings, DownloadItem, DownloadStatus, ProbeResult, SegmentInfo,
};
use anyhow::{anyhow, Result};
use chrono::Utc;
use futures_util::StreamExt;
use reqwest::header::{HeaderValue, RANGE};
use reqwest::Client;
use segment::{split_initial_segments, try_steal_segment, SegmentRuntime};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use writer::{resolve_unique_path, PositionalWriter};

struct SpeedLimiter {
    limit_bps: AtomicU64,
    available_bytes: Mutex<(f64, Instant)>,
}

impl SpeedLimiter {
    fn new(limit_kbps: u64) -> Self {
        Self {
            limit_bps: AtomicU64::new(limit_kbps.saturating_mul(1024)),
            available_bytes: Mutex::new((0.0, Instant::now())),
        }
    }

    fn set_limit_kbps(&self, limit_kbps: u64) {
        self.limit_bps
            .store(limit_kbps.saturating_mul(1024), Ordering::Relaxed);
    }

    async fn consume(&self, bytes: u64) {
        let rate = self.limit_bps.load(Ordering::Relaxed);
        if rate == 0 || bytes == 0 {
            return;
        }
        loop {
            let sleep_for = {
                let mut guard = self.available_bytes.lock().unwrap();
                let now = Instant::now();
                let elapsed = now.duration_since(guard.1).as_secs_f64();
                guard.1 = now;
                let max_burst = rate as f64; // 1s burst
                guard.0 = (guard.0 + elapsed * rate as f64).min(max_burst);
                let needed = bytes as f64;
                if guard.0 >= needed {
                    guard.0 -= needed;
                    None
                } else {
                    let deficit = needed - guard.0;
                    let secs = deficit / rate as f64;
                    guard.0 = 0.0;
                    Some(Duration::from_secs_f64(secs.clamp(0.005, 0.25)))
                }
            };
            match sleep_for {
                None => return,
                Some(d) => tokio::time::sleep(d).await,
            }
        }
    }
}

struct ActiveTask {
    cancel: CancellationToken,
    speed_bps: Arc<AtomicU64>,
    active_conns: Arc<AtomicU32>,
    downloaded: Arc<AtomicU64>,
    segments: Arc<Mutex<Vec<Arc<SegmentRuntime>>>>,
}

#[derive(Clone)]
pub struct DownloadManager {
    client: Client,
    db: Db,
    app: AppHandle,
    default_save_dir: String,
    active: Arc<Mutex<HashMap<String, ActiveTask>>>,
    limiter: Arc<SpeedLimiter>,
}

impl DownloadManager {
    pub fn new(db: Db, app: AppHandle, default_save_dir: String) -> Result<Self> {
        // True IDM-style acceleration: force HTTP/1.1 so every worker opens its own
        // independent TCP socket (separate congestion window + zero H2 head-of-line blocking),
        // and enable TCP_NODELAY so ACKs return immediately without Nagle delay.
        let client = Client::builder()
            .http1_only()
            .tcp_nodelay(true)
            .redirect(reqwest::redirect::Policy::limited(12))
            .connect_timeout(Duration::from_secs(20))
            .tcp_keepalive(Duration::from_secs(30))
            .pool_max_idle_per_host(64)
            .build()?;

        let settings = db.get_settings(&default_save_dir)?;
        let limiter = Arc::new(SpeedLimiter::new(settings.speed_limit_kbps));

        Ok(Self {
            client,
            db,
            app,
            default_save_dir,
            active: Arc::new(Mutex::new(HashMap::new())),
            limiter,
        })
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    pub fn default_save_dir(&self) -> &str {
        &self.default_save_dir
    }

    pub async fn probe(&self, req_url: &str, cookies: Option<&str>, referer: Option<&str>, user_agent: Option<&str>) -> Result<ProbeResult> {
        probe::probe_url(&self.client, req_url, cookies, referer, user_agent).await
    }

    pub fn get_settings(&self) -> Result<AppSettings> {
        self.db.get_settings(&self.default_save_dir)
    }

    pub fn update_settings(&self, settings: AppSettings) -> Result<AppSettings> {
        let mut clean = settings;
        clean.default_connections = clean.default_connections.clamp(1, 32);
        if clean.default_save_dir.trim().is_empty() {
            clean.default_save_dir = self.default_save_dir.clone();
        }
        self.db.save_settings(&clean)?;
        self.limiter.set_limit_kbps(clean.speed_limit_kbps);
        Ok(clean)
    }

    pub fn list_downloads(&self) -> Result<Vec<DownloadItem>> {
        let mut items = self.db.list_downloads()?;
        let active = self.active.lock().unwrap();
        for item in &mut items {
            if let Some(task) = active.get(&item.id) {
                item.speed_bps = task.speed_bps.load(Ordering::Relaxed);
                item.active_connections = task.active_conns.load(Ordering::Relaxed);
                item.downloaded_bytes = task.downloaded.load(Ordering::Relaxed);
                if let Some(total) = item.total_size {
                    let rem = total.saturating_sub(item.downloaded_bytes);
                    item.eta_seconds = if item.speed_bps > 0 {
                        Some(rem / item.speed_bps)
                    } else {
                        None
                    };
                }
                let segs = task.segments.lock().unwrap();
                if !segs.is_empty() {
                    item.segments = segs.iter().map(|s| s.to_info(&item.id)).collect();
                }
            }
        }
        Ok(items)
    }

    fn emit_update(&self, id: &str) {
        if let Ok(Some(mut item)) = self.db.get_download(id) {
            {
                let active = self.active.lock().unwrap();
                if let Some(task) = active.get(id) {
                    item.speed_bps = task.speed_bps.load(Ordering::Relaxed);
                    item.active_connections = task.active_conns.load(Ordering::Relaxed);
                    item.downloaded_bytes = task.downloaded.load(Ordering::Relaxed);
                    if let Some(total) = item.total_size {
                        let rem = total.saturating_sub(item.downloaded_bytes);
                        item.eta_seconds = if item.speed_bps > 0 {
                            Some(rem / item.speed_bps)
                        } else {
                            None
                        };
                    }
                    let segs = task.segments.lock().unwrap();
                    if !segs.is_empty() {
                        item.segments = segs.iter().map(|s| s.to_info(id)).collect();
                    }
                }
            }
            let _ = self.app.emit("download-updated", item);
        }
    }

    pub async fn add_download(&self, req: AddDownloadRequest) -> Result<DownloadItem> {
        let settings = self.get_settings()?;
        let url = req.url.trim().to_string();
        if url.is_empty() {
            return Err(anyhow!("URL cannot be empty"));
        }

        let id = Uuid::new_v4().to_string();
        let save_dir = req
            .save_dir
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| settings.default_save_dir.clone());
        fs::create_dir_all(&save_dir)?;

        let max_connections = req
            .max_connections
            .unwrap_or(settings.default_connections)
            .clamp(1, 32);

        let initial_name = req
            .filename
            .filter(|s| !s.trim().is_empty())
            .map(|s| probe::sanitize_filename(&s))
            .or_else(|| probe::extract_filename_from_url(&url).map(|s| probe::sanitize_filename(&s)))
            .unwrap_or_else(|| "download.bin".to_string());

        let save_path = resolve_unique_path(Path::new(&save_dir), &initial_name)
            .to_string_lossy()
            .to_string();

        let item = DownloadItem {
            id: id.clone(),
            url: url.clone(),
            final_url: None,
            filename: initial_name,
            save_dir,
            save_path,
            total_size: None,
            downloaded_bytes: 0,
            status: DownloadStatus::Queued,
            speed_bps: 0,
            eta_seconds: None,
            accept_ranges: false,
            max_connections,
            active_connections: 0,
            content_type: None,
            etag: None,
            cookies: req.cookies,
            referer: req.referer,
            user_agent: req.user_agent,
            error_message: None,
            created_at: Utc::now().timestamp_millis(),
            completed_at: None,
            segments: Vec::new(),
        };

        self.db.insert_download(&item)?;
        let _ = self.app.emit("download-added", &item);

        let start = req.start_immediately.unwrap_or(settings.start_on_add);
        if start {
            self.start_download(&id).await?;
        }
        Ok(self.db.get_download(&id)?.unwrap_or(item))
    }

    pub async fn start_download(&self, id: &str) -> Result<()> {
        if self.active.lock().unwrap().contains_key(id) {
            return Ok(());
        }

        let item = self
            .db
            .get_download(id)?
            .ok_or_else(|| anyhow!("Download not found"))?;
        if item.status == DownloadStatus::Completed {
            return Ok(());
        }

        let cancel = CancellationToken::new();
        let speed_bps = Arc::new(AtomicU64::new(0));
        let active_conns = Arc::new(AtomicU32::new(0));
        let downloaded = Arc::new(AtomicU64::new(item.downloaded_bytes));
        let segments_rt = Arc::new(Mutex::new(Vec::<Arc<SegmentRuntime>>::new()));

        self.active.lock().unwrap().insert(
            id.to_string(),
            ActiveTask {
                cancel: cancel.clone(),
                speed_bps: speed_bps.clone(),
                active_conns: active_conns.clone(),
                downloaded: downloaded.clone(),
                segments: segments_rt.clone(),
            },
        );

        let manager = self.clone();
        let dl_id = id.to_string();
        tokio::spawn(async move {
            let res = manager
                .run_download_task(
                    &dl_id,
                    cancel.clone(),
                    speed_bps,
                    active_conns,
                    downloaded,
                    segments_rt,
                )
                .await;

            // Remove from active map before emitting terminal status.
            manager.active.lock().unwrap().remove(&dl_id);

            match res {
                Ok(true) => {
                    let _ = manager.db.update_status(
                        &dl_id,
                        DownloadStatus::Completed,
                        None,
                        Some(Utc::now().timestamp_millis()),
                    );
                }
                Ok(false) => {
                    // Cancelled / paused by user.
                    let _ = manager
                        .db
                        .update_status(&dl_id, DownloadStatus::Paused, None, None);
                }
                Err(e) => {
                    let _ = manager.db.update_status(
                        &dl_id,
                        DownloadStatus::Error,
                        Some(&e.to_string()),
                        None,
                    );
                }
            }
            manager.emit_update(&dl_id);
        });

        Ok(())
    }

    pub fn pause_download(&self, id: &str) -> Result<()> {
        if let Some(task) = self.active.lock().unwrap().get(id) {
            task.cancel.cancel();
        } else {
            self.db.update_status(id, DownloadStatus::Paused, None, None)?;
            self.emit_update(id);
        }
        Ok(())
    }

    pub fn pause_all(&self) {
        let active = self.active.lock().unwrap();
        for task in active.values() {
            task.cancel.cancel();
        }
    }

    pub async fn resume_download(&self, id: &str) -> Result<()> {
        self.start_download(id).await
    }

    pub fn delete_download(&self, id: &str, remove_file: bool) -> Result<()> {
        if let Some(task) = self.active.lock().unwrap().remove(id) {
            task.cancel.cancel();
        }
        if let Some(path) = self.db.delete_download(id)?
            && remove_file
        {
            let _ = fs::remove_file(path);
        }
        let _ = self.app.emit("download-removed", id);
        Ok(())
    }

    async fn run_download_task(
        &self,
        id: &str,
        cancel: CancellationToken,
        speed_bps: Arc<AtomicU64>,
        active_conns: Arc<AtomicU32>,
        downloaded_counter: Arc<AtomicU64>,
        segments_holder: Arc<Mutex<Vec<Arc<SegmentRuntime>>>>,
    ) -> Result<bool> {
        let mut item = self
            .db
            .get_download(id)?
            .ok_or_else(|| anyhow!("Download missing from database"))?;

        // Probe if we haven't probed yet (or total_size is still unknown).
        if item.final_url.is_none() {
            self.db.update_status(id, DownloadStatus::Probing, None, None)?;
            self.emit_update(id);

            let probed = probe::probe_url(
                &self.client,
                &item.url,
                item.cookies.as_deref(),
                item.referer.as_deref(),
                item.user_agent.as_deref(),
            )
            .await?;

            // Keep user-supplied filename if explicitly changed, otherwise use probed filename.
            let filename = probed.filename.clone();
            let save_path = resolve_unique_path(Path::new(&item.save_dir), &filename)
                .to_string_lossy()
                .to_string();

            self.db.update_download_meta(
                id,
                &probed.final_url,
                &filename,
                &save_path,
                probed.total_size,
                probed.accept_ranges,
                probed.content_type.as_deref(),
                probed.etag.as_deref(),
            )?;

            item.final_url = Some(probed.final_url);
            item.filename = filename;
            item.save_path = save_path;
            item.total_size = probed.total_size;
            item.accept_ranges = probed.accept_ranges;
            item.content_type = probed.content_type;
            item.etag = probed.etag;
        }

        self.db
            .update_status(id, DownloadStatus::Downloading, None, None)?;
        self.emit_update(id);

        let target_url = item.final_url.clone().unwrap_or_else(|| item.url.clone());

        // Fallback to single-stream download when server does not support Range requests or size is unknown.
        if !item.accept_ranges || item.total_size.is_none() {
            return self
                .run_single_stream(
                    id,
                    &target_url,
                    &item,
                    cancel,
                    speed_bps,
                    active_conns,
                    downloaded_counter,
                )
                .await;
        }

        let total_size = item.total_size.unwrap();
        let writer = PositionalWriter::open_preallocated(Path::new(&item.save_path), total_size)?;

        // Load saved segments (resume) or split fresh segments.
        let initial_segments: Vec<SegmentInfo> = if !item.segments.is_empty() {
            item.segments.clone()
        } else {
            let fresh = split_initial_segments(id, total_size, item.max_connections);
            self.db.replace_segments(id, &fresh)?;
            fresh
        };

        let rt_list: Vec<Arc<SegmentRuntime>> =
            initial_segments.iter().map(SegmentRuntime::from_info).collect();
        let already_downloaded: u64 = rt_list.iter().map(|s| s.downloaded()).sum();
        downloaded_counter.store(already_downloaded, Ordering::Relaxed);
        *segments_holder.lock().unwrap() = rt_list.clone();

        if already_downloaded >= total_size {
            let _ = writer.sync_async().await;
            return Ok(true);
        }

        let pending_queue = Arc::new(Mutex::new(
            rt_list
                .iter()
                .filter(|s| !s.is_finished())
                .cloned()
                .collect::<Vec<_>>(),
        ));
        let notify = Arc::new(Notify::new());
        let failed = Arc::new(AtomicBool::new(false));
        let first_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

        let worker_count = (item.max_connections.clamp(1, 32) as usize)
            .min((total_size / segment::MIN_INITIAL_SEGMENT_BYTES).max(1) as usize);

        // Background reporter: computes smooth 3s rolling speed, emits UI every 250ms,
        // and persists disk-flushed segment offsets to SQLite every 1s on a blocking thread.
        let reporter_cancel = cancel.clone();
        let reporter_mgr = self.clone();
        let reporter_id = id.to_string();
        let reporter_base_item = item.clone();
        let reporter_speed = speed_bps.clone();
        let reporter_conns = active_conns.clone();
        let reporter_dl = downloaded_counter.clone();
        let reporter_segs = segments_holder.clone();
        let reporter_handle = tokio::spawn(async move {
            use std::collections::VecDeque;
            let mut samples: VecDeque<(Instant, u64)> = VecDeque::with_capacity(16);
            samples.push_back((Instant::now(), reporter_dl.load(Ordering::Relaxed)));
            let mut tick_count: u64 = 0;
            let mut interval = tokio::time::interval(Duration::from_millis(250));
            loop {
                tokio::select! {
                    _ = reporter_cancel.cancelled() => break,
                    _ = interval.tick() => {
                        tick_count += 1;
                        let now = Instant::now();
                        let cur_bytes = reporter_dl.load(Ordering::Relaxed);
                        samples.push_back((now, cur_bytes));
                        let window = Duration::from_secs(3);
                        while samples.len() > 2 {
                            if now.duration_since(samples.front().unwrap().0) > window {
                                samples.pop_front();
                            } else {
                                break;
                            }
                        }
                        if let Some((oldest_t, oldest_b)) = samples.front() {
                            let dt = now.duration_since(*oldest_t).as_secs_f64();
                            if dt >= 0.25 {
                                let bps = ((cur_bytes.saturating_sub(*oldest_b)) as f64 / dt) as u64;
                                reporter_speed.store(bps, Ordering::Relaxed);
                            }
                        }

                        let seg_snapshot: Vec<SegmentInfo> = {
                            let guard = reporter_segs.lock().unwrap();
                            guard.iter().map(|s| s.to_info(&reporter_id)).collect()
                        };

                        // Build live UI event directly from memory (zero SQLite read contention).
                        let mut live_item = reporter_base_item.clone();
                        live_item.status = DownloadStatus::Downloading;
                        live_item.speed_bps = reporter_speed.load(Ordering::Relaxed);
                        live_item.active_connections = reporter_conns.load(Ordering::Relaxed);
                        live_item.downloaded_bytes = cur_bytes;
                        if let Some(total) = live_item.total_size {
                            let rem = total.saturating_sub(cur_bytes);
                            live_item.eta_seconds = if live_item.speed_bps > 0 {
                                Some(rem / live_item.speed_bps)
                            } else {
                                None
                            };
                        }
                        live_item.segments = seg_snapshot.clone();
                        let _ = reporter_mgr.app.emit("download-updated", live_item);

                        // Persist exact flushed offsets to SQLite off the async runtime every ~1s.
                        if tick_count % 4 == 0 {
                            let db = reporter_mgr.db.clone();
                            let dl_id = reporter_id.clone();
                            let flushed_total: u64 = seg_snapshot.iter().map(|s| s.downloaded_bytes).sum();
                            let _ = tokio::task::spawn_blocking(move || {
                                let _ = db.persist_progress(&dl_id, flushed_total, &seg_snapshot);
                            });
                        }
                    }
                }
            }
        });

        // Spawn N concurrent segment workers with dynamic work-stealing.
        let mut handles = Vec::with_capacity(worker_count);
        for _ in 0..worker_count {
            let client = self.client.clone();
            let url = target_url.clone();
            let cookies = item.cookies.clone();
            let referer = item.referer.clone();
            let user_agent = item.user_agent.clone();
            let writer = writer.clone();
            let cancel = cancel.clone();
            let queue = pending_queue.clone();
            let all_segments = segments_holder.clone();
            let dl_counter = downloaded_counter.clone();
            let conns = active_conns.clone();
            let limiter = self.limiter.clone();
            let failed_flag = failed.clone();
            let err_slot = first_error.clone();
            let notify = notify.clone();

            handles.push(tokio::spawn(async move {
                loop {
                    if cancel.is_cancelled() || failed_flag.load(Ordering::Relaxed) {
                        break;
                    }

                    // Pull next pending segment, or dynamically steal half of the largest active segment.
                    // Allow up to 256 total segment splits so imbalanced mirrors never stop stealing early.
                    let seg = {
                        let mut q = queue.lock().unwrap();
                        q.pop()
                    }
                    .or_else(|| try_steal_segment(&all_segments, 256));

                    let Some(seg) = seg else {
                        break;
                    };

                    if seg.is_finished() {
                        seg.set_status("completed");
                        continue;
                    }

                    seg.set_status("downloading");
                    conns.fetch_add(1, Ordering::Relaxed);
                    let res = download_segment_with_retry(
                        &client,
                        &url,
                        cookies.as_deref(),
                        referer.as_deref(),
                        user_agent.as_deref(),
                        &seg,
                        &writer,
                        &cancel,
                        &dl_counter,
                        &limiter,
                    )
                    .await;
                    conns.fetch_sub(1, Ordering::Relaxed);

                    match res {
                        Ok(true) => {
                            seg.set_status("completed");
                            notify.notify_waiters();
                        }
                        Ok(false) => {
                            seg.set_status("paused");
                            break;
                        }
                        Err(e) => {
                            seg.set_status("error");
                            failed_flag.store(true, Ordering::Relaxed);
                            let mut slot = err_slot.lock().unwrap();
                            if slot.is_none() {
                                *slot = Some(e.to_string());
                            }
                            cancel.cancel();
                            break;
                        }
                    }
                }
            }));
        }

        for h in handles {
            let _ = h.await;
        }
        reporter_handle.abort();

        // Persist final segment snapshot before returning.
        let final_snapshot: Vec<SegmentInfo> = {
            let guard = segments_holder.lock().unwrap();
            guard.iter().map(|s| s.to_info(id)).collect()
        };
        let total_done: u64 = final_snapshot.iter().map(|s| s.downloaded_bytes).sum();
        downloaded_counter.store(total_done, Ordering::Relaxed);
        let _ = self.db.persist_progress(id, total_done, &final_snapshot);
        let _ = writer.sync_async().await;

        if let Some(err_msg) = first_error.lock().unwrap().take() {
            return Err(anyhow!(err_msg));
        }
        if cancel.is_cancelled() {
            return Ok(false);
        }
        Ok(total_done >= total_size)
    }

    async fn run_single_stream(
        &self,
        id: &str,
        target_url: &str,
        item: &DownloadItem,
        cancel: CancellationToken,
        speed_bps: Arc<AtomicU64>,
        active_conns: Arc<AtomicU32>,
        downloaded_counter: Arc<AtomicU64>,
    ) -> Result<bool> {
        let headers = probe::build_request_headers(
            item.cookies.as_deref(),
            item.referer.as_deref(),
            item.user_agent.as_deref(),
        );
        let resp = self.client.get(target_url).headers(headers).send().await?;
        if !resp.status().is_success() {
            return Err(anyhow!("Server returned HTTP {}", resp.status()));
        }

        let path = PathBuf::from(&item.save_path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&path)?;

        downloaded_counter.store(0, Ordering::Relaxed);
        active_conns.store(1, Ordering::Relaxed);

        let mut stream = resp.bytes_stream();
        let mut total = 0u64;
        let mut last_bytes = 0u64;
        let mut last_emit = Instant::now();
        let mut last_db = Instant::now();

        loop {
            tokio::select! {
                _ = cancel.cancelled() => {
                    active_conns.store(0, Ordering::Relaxed);
                    let _ = self.db.update_downloaded_bytes(id, total);
                    let _ = file.flush();
                    return Ok(false);
                }
                chunk = stream.next() => {
                    match chunk {
                        Some(Ok(bytes)) => {
                            self.limiter.consume(bytes.len() as u64).await;
                            file.write_all(&bytes)?;
                            total += bytes.len() as u64;
                            downloaded_counter.store(total, Ordering::Relaxed);

                            let now = Instant::now();
                            if now.duration_since(last_emit) >= Duration::from_millis(250) {
                                let dt = now.duration_since(last_emit).as_secs_f64();
                                let bps = ((total - last_bytes) as f64 / dt) as u64;
                                speed_bps.store(bps, Ordering::Relaxed);
                                last_bytes = total;
                                last_emit = now;
                                if now.duration_since(last_db) >= Duration::from_millis(500) {
                                    let _ = self.db.update_downloaded_bytes(id, total);
                                    last_db = now;
                                }
                                self.emit_update(id);
                            }
                        }
                        Some(Err(e)) => {
                            active_conns.store(0, Ordering::Relaxed);
                            let _ = self.db.update_downloaded_bytes(id, total);
                            return Err(e.into());
                        }
                        None => break,
                    }
                }
            }
        }

        let _ = file.sync_data();
        active_conns.store(0, Ordering::Relaxed);
        let _ = self.db.update_downloaded_bytes(id, total);
        Ok(true)
    }
}

#[allow(clippy::too_many_arguments)]
async fn download_segment_with_retry(
    client: &Client,
    url: &str,
    cookies: Option<&str>,
    referer: Option<&str>,
    user_agent: Option<&str>,
    seg: &Arc<SegmentRuntime>,
    writer: &PositionalWriter,
    cancel: &CancellationToken,
    dl_counter: &Arc<AtomicU64>,
    limiter: &Arc<SpeedLimiter>,
) -> Result<bool> {
    const MAX_RETRIES: u32 = 5;
    let mut attempt = 0u32;

    loop {
        if cancel.is_cancelled() {
            return Ok(false);
        }
        if seg.is_finished() {
            return Ok(true);
        }

        let (start, end) = seg.current_range();
        let mut headers = probe::build_request_headers(cookies, referer, user_agent);
        let range_val = format!("bytes={start}-{end}");
        headers.insert(RANGE, HeaderValue::from_str(&range_val)?);

        let send_res = client.get(url).headers(headers).send().await;
        let resp = match send_res {
            Ok(r) => r,
            Err(e) => {
                attempt += 1;
                if attempt > MAX_RETRIES {
                    return Err(e.into());
                }
                let backoff = Duration::from_millis(500 * (1u64 << (attempt - 1).min(4)));
                tokio::select! {
                    _ = cancel.cancelled() => return Ok(false),
                    _ = tokio::time::sleep(backoff) => continue,
                }
            }
        };

        let status = resp.status();
        if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            if seg.is_finished() {
                return Ok(true);
            }
            return Err(anyhow!("Server returned 416 Range Not Satisfiable for {range_val}"));
        }
        if !status.is_success() && status != reqwest::StatusCode::PARTIAL_CONTENT {
            attempt += 1;
            if attempt > MAX_RETRIES || status.is_client_error() && status != reqwest::StatusCode::TOO_MANY_REQUESTS {
                return Err(anyhow!("HTTP {} while fetching {range_val}", status));
            }
            let backoff = Duration::from_millis(500 * (1u64 << (attempt - 1).min(4)));
            tokio::select! {
                _ = cancel.cancelled() => return Ok(false),
                _ = tokio::time::sleep(backoff) => continue,
            }
        }

        let mut stream = resp.bytes_stream();
        let stream_err: Option<anyhow::Error>;

        // Buffer contiguous writes in RAM (1 MiB) and flush on Tokio's blocking pool via `spawn_blocking`
        // so Windows NTFS page-cache flushes NEVER stall async network threads or collapse TCP windows.
        const WRITE_BUF_CAP: usize = 1024 * 1024;
        let mut write_buf: Vec<u8> = Vec::with_capacity(WRITE_BUF_CAP);
        let mut buf_offset: u64 = 0;

        async fn flush_buf_async(
            writer: &PositionalWriter,
            seg: &Arc<SegmentRuntime>,
            dl_counter: &Arc<AtomicU64>,
            buf: &mut Vec<u8>,
            off: u64,
        ) -> Result<()> {
            if buf.is_empty() {
                return Ok(());
            }
            let payload = std::mem::take(buf);
            let len = payload.len();
            if let Err(e) = writer.write_async(off, payload).await {
                seg.rollback_write(len);
                dl_counter.fetch_sub(len as u64, Ordering::Relaxed);
                return Err(e);
            }
            Ok(())
        }

        const READ_STALL_TIMEOUT: Duration = Duration::from_secs(10);

        loop {
            if seg.is_finished() {
                flush_buf_async(&writer, seg, dl_counter, &mut write_buf, buf_offset).await?;
                return Ok(true);
            }
            tokio::select! {
                _ = cancel.cancelled() => {
                    flush_buf_async(&writer, seg, dl_counter, &mut write_buf, buf_offset).await?;
                    return Ok(false);
                }
                timed = tokio::time::timeout(READ_STALL_TIMEOUT, stream.next()) => {
                    let item = match timed {
                        Ok(it) => it,
                        Err(_) => {
                            flush_buf_async(&writer, seg, dl_counter, &mut write_buf, buf_offset).await?;
                            stream_err = Some(anyhow!("Connection stalled (no data for 10s)"));
                            break;
                        }
                    };
                    match item {
                        Some(Ok(bytes)) => {
                            let Some((offset, take_len)) = seg.reserve_write(bytes.len()) else {
                                flush_buf_async(&writer, seg, dl_counter, &mut write_buf, buf_offset).await?;
                                return Ok(true);
                            };
                            limiter.consume(take_len as u64).await;
                            dl_counter.fetch_add(take_len as u64, Ordering::Relaxed);
                            let slice = &bytes[..take_len];

                            if !write_buf.is_empty() && offset != buf_offset + write_buf.len() as u64 {
                                flush_buf_async(&writer, seg, dl_counter, &mut write_buf, buf_offset).await?;
                            }
                            if write_buf.is_empty() {
                                buf_offset = offset;
                            }
                            write_buf.extend_from_slice(slice);

                            if write_buf.len() >= WRITE_BUF_CAP {
                                flush_buf_async(&writer, seg, dl_counter, &mut write_buf, buf_offset).await?;
                                write_buf.reserve(WRITE_BUF_CAP);
                            }
                            if take_len < bytes.len() {
                                // Hit the (possibly stolen) end_byte boundary cleanly.
                                flush_buf_async(&writer, seg, dl_counter, &mut write_buf, buf_offset).await?;
                                return Ok(true);
                            }
                            attempt = 0;
                        }
                        Some(Err(e)) => {
                            flush_buf_async(&writer, seg, dl_counter, &mut write_buf, buf_offset).await?;
                            stream_err = Some(e.into());
                            break;
                        }
                        None => {
                            flush_buf_async(&writer, seg, dl_counter, &mut write_buf, buf_offset).await?;
                            if seg.is_finished() {
                                return Ok(true);
                            }
                            stream_err = Some(anyhow!("Connection closed early"));
                            break;
                        }
                    }
                }
            }
        }

        if let Some(e) = stream_err {
            attempt += 1;
            if attempt > MAX_RETRIES {
                return Err(e);
            }
            let backoff = Duration::from_millis(500 * (1u64 << (attempt - 1).min(4)));
            tokio::select! {
                _ = cancel.cancelled() => return Ok(false),
                _ = tokio::time::sleep(backoff) => continue,
            }
        }
    }
}
