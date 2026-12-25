use crate::models::SegmentInfo;
use std::sync::{Arc, Mutex};

/// Minimum chunk size for initial multi-segment splitting (256 KiB).
pub const MIN_INITIAL_SEGMENT_BYTES: u64 = 256 * 1024;
/// Minimum remaining size required before an active segment can be split in half for work-stealing (4 MiB).
/// Prevents tiny micro-splits whose TCP slow-start overhead hurts throughput during the final 30%.
pub const MIN_STEAL_REMAINING_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug)]
struct SegmentState {
    end_byte: u64,
    /// Bytes already reserved/written starting at `start_byte`.
    downloaded_bytes: u64,
    status: String,
}

#[derive(Debug)]
pub struct SegmentRuntime {
    pub idx: i64,
    pub start_byte: u64,
    state: Mutex<SegmentState>,
}

impl SegmentRuntime {
    pub fn from_info(info: &SegmentInfo) -> Arc<Self> {
        let completed = info.end_byte >= info.start_byte
            && info.downloaded_bytes >= (info.end_byte - info.start_byte + 1);
        Arc::new(Self {
            idx: info.idx,
            start_byte: info.start_byte,
            state: Mutex::new(SegmentState {
                end_byte: info.end_byte,
                downloaded_bytes: info.downloaded_bytes,
                status: if completed {
                    "completed".to_string()
                } else {
                    "pending".to_string()
                },
            }),
        })
    }

    pub fn to_info(&self, download_id: &str) -> SegmentInfo {
        let st = self.state.lock().unwrap();
        SegmentInfo {
            id: 0,
            download_id: download_id.to_string(),
            idx: self.idx,
            start_byte: self.start_byte,
            end_byte: st.end_byte,
            downloaded_bytes: st.downloaded_bytes,
            status: st.status.clone(),
        }
    }

    pub fn current_range(&self) -> (u64, u64) {
        let st = self.state.lock().unwrap();
        (self.start_byte.saturating_add(st.downloaded_bytes), st.end_byte)
    }

    pub fn downloaded(&self) -> u64 {
        self.state.lock().unwrap().downloaded_bytes
    }

    pub fn set_status(&self, s: &str) {
        self.state.lock().unwrap().status = s.to_string();
    }

    pub fn get_status(&self) -> String {
        self.state.lock().unwrap().status.clone()
    }

    /// Atomically reserves up to `chunk_len` bytes starting at the current cursor.
    /// Returns `(write_offset, clamped_len)` so a concurrent `try_steal_segment` can never
    /// assign bytes that this worker is already about to write.
    pub fn reserve_write(&self, chunk_len: usize) -> Option<(u64, usize)> {
        let mut st = self.state.lock().unwrap();
        let cur = self.start_byte.saturating_add(st.downloaded_bytes);
        if cur > st.end_byte {
            return None;
        }
        let max_allowed = (st.end_byte - cur + 1).min(chunk_len as u64) as usize;
        if max_allowed == 0 {
            return None;
        }
        st.downloaded_bytes = st.downloaded_bytes.saturating_add(max_allowed as u64);
        Some((cur, max_allowed))
    }

    /// Rolls back a reservation if the disk write fails.
    pub fn rollback_write(&self, len: usize) {
        let mut st = self.state.lock().unwrap();
        st.downloaded_bytes = st.downloaded_bytes.saturating_sub(len as u64);
    }

    pub fn is_finished(&self) -> bool {
        let st = self.state.lock().unwrap();
        self.start_byte.saturating_add(st.downloaded_bytes) > st.end_byte
    }

    pub fn remaining(&self) -> u64 {
        let st = self.state.lock().unwrap();
        let cur = self.start_byte.saturating_add(st.downloaded_bytes);
        if cur > st.end_byte {
            0
        } else {
            st.end_byte - cur + 1
        }
    }
}

/// Splits a file of `total_size` bytes into up to `max_connections` contiguous inclusive ranges.
pub fn split_initial_segments(
    download_id: &str,
    total_size: u64,
    max_connections: u32,
) -> Vec<SegmentInfo> {
    if total_size == 0 {
        return Vec::new();
    }
    let max_conn = max_connections.clamp(1, 32) as u64;
    let by_size = (total_size / MIN_INITIAL_SEGMENT_BYTES).max(1);
    let count = max_conn.min(by_size);
    let base = total_size / count;
    let remainder = total_size % count;

    let mut segments = Vec::with_capacity(count as usize);
    let mut cursor = 0u64;
    for i in 0..count {
        let extra = if i < remainder { 1 } else { 0 };
        let len = base + extra;
        let end = cursor + len - 1;
        segments.push(SegmentInfo {
            id: 0,
            download_id: download_id.to_string(),
            idx: i as i64,
            start_byte: cursor,
            end_byte: end,
            downloaded_bytes: 0,
            status: "pending".to_string(),
        });
        cursor = end + 1;
    }
    segments
}

/// Dynamic work-stealing: finds the active segment with the largest remaining byte range.
/// If its remaining range is >= `MIN_STEAL_REMAINING_BYTES`, splits it in half atomically,
/// shrinks the victim's `end_byte`, and returns a new `SegmentRuntime` for the idle worker.
pub fn try_steal_segment(
    segments: &Arc<Mutex<Vec<Arc<SegmentRuntime>>>>,
    max_total_segments: usize,
) -> Option<Arc<SegmentRuntime>> {
    let mut guard = segments.lock().unwrap();
    // Cap total historical segment records (not active ones) so finished workers
    // can ALWAYS steal half of the slowest remaining segments right up to 100%.
    if guard.len() >= max_total_segments {
        return None;
    }

    let mut best_pos: Option<usize> = None;
    let mut best_remaining = 0u64;

    for (pos, seg) in guard.iter().enumerate() {
        let st = seg.state.lock().unwrap();
        if st.status != "downloading" && st.status != "pending" {
            continue;
        }
        let cur = seg.start_byte.saturating_add(st.downloaded_bytes);
        let rem = if cur > st.end_byte {
            0
        } else {
            st.end_byte - cur + 1
        };
        if rem > best_remaining {
            best_remaining = rem;
            best_pos = Some(pos);
        }
    }

    let pos = best_pos?;
    if best_remaining < MIN_STEAL_REMAINING_BYTES {
        return None;
    }

    let victim = guard[pos].clone();
    let stolen_range = {
        let mut st = victim.state.lock().unwrap();
        let cur = victim.start_byte.saturating_add(st.downloaded_bytes);
        if cur >= st.end_byte {
            None
        } else {
            let mid = cur + (st.end_byte - cur) / 2;
            if mid >= st.end_byte || (st.end_byte - mid) < (MIN_STEAL_REMAINING_BYTES / 4) {
                None
            } else {
                let old_end = st.end_byte;
                st.end_byte = mid;
                Some((mid + 1, old_end))
            }
        }
    }?;

    let next_idx = guard.iter().map(|s| s.idx).max().unwrap_or(-1) + 1;
    let stolen = Arc::new(SegmentRuntime {
        idx: next_idx,
        start_byte: stolen_range.0,
        state: Mutex::new(SegmentState {
            end_byte: stolen_range.1,
            downloaded_bytes: 0,
            status: "downloading".to_string(),
        }),
    });
    guard.push(stolen.clone());
    Some(stolen)
}
