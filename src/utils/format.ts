export function formatBytes(bytes: number | null | undefined): string {
  if (bytes == null || !Number.isFinite(bytes) || bytes < 0) return "—";
  if (bytes === 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const idx = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const value = bytes / Math.pow(1024, idx);
  return `${value >= 100 || idx === 0 ? value.toFixed(0) : value.toFixed(1)} ${units[idx]}`;
}

export function formatSpeed(bps: number): string {
  if (!Number.isFinite(bps) || bps <= 0) return "0 B/s";
  return `${formatBytes(bps)}/s`;
}

export function formatEta(seconds: number | null | undefined): string {
  if (seconds == null || !Number.isFinite(seconds) || seconds < 0) return "—";
  if (seconds < 1) return "<1s";
  const s = Math.floor(seconds);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const rem = s % 60;
  if (h > 0) return `${h}h ${m}m`;
  if (m > 0) return `${m}m ${rem}s`;
  return `${rem}s`;
}

export function formatPercent(downloaded: number, total: number | null): number {
  if (!total || total <= 0) return 0;
  return Math.min(100, Math.max(0, (downloaded / total) * 100));
}

export function sanitizeFilenameDisplay(name: string): string {
  const cleaned = name.replace(/[^\p{L}\p{N}._\- ()\[\]]/gu, "_").trim();
  return cleaned || "download.bin";
}

export type DownloadCategory =
  | "Compressed"
  | "Documents"
  | "Music"
  | "Programs"
  | "Video"
  | "General";

export const DOWNLOAD_CATEGORIES: DownloadCategory[] = [
  "General",
  "Compressed",
  "Documents",
  "Music",
  "Programs",
  "Video",
];

export function detectCategory(filename: string): DownloadCategory {
  const dot = filename.lastIndexOf(".");
  if (dot === -1) return "General";
  const ext = filename.slice(dot + 1).toLowerCase();
  if (["zip", "rar", "7z", "tar", "gz", "bz2", "xz", "iso"].includes(ext)) {
    return "Compressed";
  }
  if (["pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "csv", "epub"].includes(ext)) {
    return "Documents";
  }
  if (["mp3", "wav", "flac", "aac", "ogg", "m4a", "opus"].includes(ext)) {
    return "Music";
  }
  if (["exe", "msi", "dmg", "pkg", "deb", "rpm", "appimage", "apk"].includes(ext)) {
    return "Programs";
  }
  if (["mp4", "mkv", "avi", "mov", "webm", "wmv", "flv", "m4v"].includes(ext)) {
    return "Video";
  }
  return "General";
}

export function extractFilenameFromUrl(urlStr: string): string {
  try {
    const u = new URL(urlStr);
    const parts = u.pathname.split("/").filter(Boolean);
    const last = parts[parts.length - 1];
    if (!last) return "";
    return decodeURIComponent(last);
  } catch {
    return "";
  }
}

export function isHttpUrl(value: string): boolean {
  try {
    const u = new URL(value.trim());
    return u.protocol === "http:" || u.protocol === "https:";
  } catch {
    return false;
  }
}
