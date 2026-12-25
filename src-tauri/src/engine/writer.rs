use anyhow::{Context, Result};
use std::fs::{File, OpenOptions};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};

#[cfg(windows)]
use std::os::windows::fs::FileExt;
#[cfg(windows)]
use std::os::windows::io::AsRawHandle;

#[cfg(not(windows))]
use std::io::{Seek, SeekFrom, Write};

/// Bounded disk-cache queue depth (64 × 1 MiB = 64 MiB, matching aria2c --disk-cache=64M).
const WRITER_QUEUE_DEPTH: usize = 64;

enum WriteCmd {
    Write {
        offset: u64,
        data: Vec<u8>,
    },
    Sync {
        reply: oneshot::Sender<Result<()>>,
    },
}

/// High-throughput single-writer-thread positional file writer.
/// Eliminates Windows NTFS `FO_SYNCHRONOUS_IO` / MFT lock contention across 32 concurrent
/// download workers while keeping a bounded 64 MiB RAM disk cache.
#[derive(Clone)]
pub struct PositionalWriter {
    tx: mpsc::Sender<WriteCmd>,
    _error_slot: Arc<std::sync::Mutex<Option<String>>>,
}

impl PositionalWriter {
    pub fn open_preallocated(path: &Path, total_size: u64) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).context("Failed to create download directory")?;
        }
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(path)
            .with_context(|| format!("Failed to open output file: {}", path.display()))?;

        // Enable NTFS sparse mode before setting EOF so writing at high offsets (e.g. 3.5 GB)
        // never triggers synchronous multi-GB zero-filling of Valid Data Length (VDL).
        #[cfg(windows)]
        mark_file_sparse(&file);

        let current_len = file.metadata()?.len();
        if current_len < total_size {
            file.set_len(total_size)
                .with_context(|| format!("Failed to pre-allocate {} bytes", total_size))?;
        }

        let (tx, mut rx) = mpsc::channel::<WriteCmd>(WRITER_QUEUE_DEPTH);
        let error_slot = Arc::new(std::sync::Mutex::new(None::<String>));
        let err_clone = error_slot.clone();

        std::thread::Builder::new()
            .name("boltget-writer".to_string())
            .spawn(move || {
                #[cfg(not(windows))]
                let mut file = file;

                while let Some(cmd) = rx.blocking_recv() {
                    match cmd {
                        WriteCmd::Write { offset, data } => {
                            if let Err(e) = write_all_at_inner(&file, offset, &data) {
                                let mut slot = err_clone.lock().unwrap();
                                if slot.is_none() {
                                    *slot = Some(e.to_string());
                                }
                            }
                        }
                        WriteCmd::Sync { reply } => {
                            let res = if let Some(msg) = err_clone.lock().unwrap().clone() {
                                Err(anyhow::anyhow!(msg))
                            } else {
                                file.sync_data().map_err(Into::into)
                            };
                            let _ = reply.send(res);
                        }
                    }
                }
                let _ = file.sync_data();
            })
            .context("Failed to spawn dedicated disk writer thread")?;

        Ok(Self {
            tx,
            _error_slot: error_slot,
        })
    }

    /// Enqueues a contiguous chunk for the dedicated writer thread.
    /// Returns immediately unless the 64 MiB disk cache is completely full.
    pub async fn write_async(&self, offset: u64, data: Vec<u8>) -> Result<()> {
        if let Some(msg) = self._error_slot.lock().unwrap().clone() {
            anyhow::bail!("Disk writer error: {msg}");
        }
        self.tx
            .send(WriteCmd::Write { offset, data })
            .await
            .map_err(|_| anyhow::anyhow!("Disk writer thread exited unexpectedly"))?;
        Ok(())
    }

    /// Flushes every previously enqueued write to disk and calls `sync_data()`.
    pub async fn sync_async(&self) -> Result<()> {
        let (reply_tx, reply_rx) = oneshot::channel();
        if self.tx.send(WriteCmd::Sync { reply: reply_tx }).await.is_err() {
            if let Some(msg) = self._error_slot.lock().unwrap().clone() {
                anyhow::bail!("Disk writer error: {msg}");
            }
            return Ok(());
        }
        reply_rx
            .await
            .map_err(|_| anyhow::anyhow!("Disk writer dropped sync reply"))?
    }
}

fn write_all_at_inner(file: &File, mut offset: u64, mut buf: &[u8]) -> Result<()> {
    #[cfg(windows)]
    {
        while !buf.is_empty() {
            let written = file
                .seek_write(buf, offset)
                .context("Failed writing segment bytes to disk")?;
            if written == 0 {
                anyhow::bail!("Disk write returned 0 bytes");
            }
            offset += written as u64;
            buf = &buf[written..];
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let mut f = file;
        f.seek(SeekFrom::Start(offset))?;
        f.write_all(buf)?;
        Ok(())
    }
}

#[cfg(windows)]
fn mark_file_sparse(file: &File) {
    // FSCTL_SET_SPARSE = 0x000900C4
    const FSCTL_SET_SPARSE: u32 = 0x0009_00C4;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn DeviceIoControl(
            h_device: *mut std::ffi::c_void,
            dw_io_control_code: u32,
            lp_in_buffer: *mut std::ffi::c_void,
            n_in_buffer_size: u32,
            lp_out_buffer: *mut std::ffi::c_void,
            n_out_buffer_size: u32,
            lp_bytes_returned: *mut u32,
            lp_overlapped: *mut std::ffi::c_void,
        ) -> i32;
    }
    let mut returned: u32 = 0;
    unsafe {
        let _ = DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_SET_SPARSE,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        );
    }
}

/// Generates a unique file path if a file with the same name already exists (when not resuming).
pub fn resolve_unique_path(dir: &Path, filename: &str) -> std::path::PathBuf {
    let candidate = dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }
    let stem = candidate
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("download");
    let ext = candidate.extension().and_then(|s| s.to_str());

    for i in 1..10_000 {
        let next_name = match ext {
            Some(e) if !e.is_empty() => format!("{stem} ({i}).{e}"),
            _ => format!("{stem} ({i})"),
        };
        let p = dir.join(next_name);
        if !p.exists() {
            return p;
        }
    }
    dir.join(format!("{}-{}", uuid::Uuid::new_v4(), filename))
}
