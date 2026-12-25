export type DownloadStatus =
  | "queued"
  | "probing"
  | "downloading"
  | "paused"
  | "completed"
  | "error";

export interface SegmentInfo {
  id: number;
  download_id: string;
  idx: number;
  start_byte: number;
  end_byte: number;
  downloaded_bytes: number;
  status: string;
}

export interface DownloadItem {
  id: string;
  url: string;
  final_url: string | null;
  filename: string;
  save_dir: string;
  save_path: string;
  total_size: number | null;
  downloaded_bytes: number;
  status: DownloadStatus;
  speed_bps: number;
  eta_seconds: number | null;
  accept_ranges: boolean;
  max_connections: number;
  active_connections: number;
  content_type: string | null;
  etag: string | null;
  cookies: string | null;
  referer: string | null;
  user_agent: string | null;
  error_message: string | null;
  created_at: number;
  completed_at: number | null;
  segments: SegmentInfo[];
}

export interface ProbeResult {
  url: string;
  final_url: string;
  filename: string;
  total_size: number | null;
  accept_ranges: boolean;
  content_type: string | null;
  etag: string | null;
}

export interface AddDownloadRequest {
  url: string;
  filename?: string;
  save_dir?: string;
  max_connections?: number;
  cookies?: string;
  referer?: string;
  user_agent?: string;
  start_immediately?: boolean;
}

export interface AppSettings {
  default_save_dir: string;
  default_connections: number;
  speed_limit_kbps: number;
  bridge_port: number;
  bridge_token: string;
  start_on_add: boolean;
}

export interface BridgeStatus {
  running: boolean;
  port: number;
  token: string;
}

export type FilterTab = "active" | "queued" | "completed" | "all";
