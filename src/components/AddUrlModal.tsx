import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import {
  ChevronDown,
  ChevronUp,
  Clock,
  Download,
  FolderOpen,
  Layers,
  Loader2,
  Search,
  Shield,
  X,
  Zap,
} from "lucide-react";
import type { AddDownloadRequest, ProbeResult } from "../types";
import {
  DOWNLOAD_CATEGORIES,
  detectCategory,
  extractFilenameFromUrl,
  formatBytes,
  isHttpUrl,
  type DownloadCategory,
} from "../utils/format";

interface AddUrlModalProps {
  defaultSaveDir: string;
  defaultConnections: number;
  initialUrl?: string;
  onClose: () => void;
  onAdd: (request: AddDownloadRequest) => Promise<void>;
}

export function AddUrlModal({
  defaultSaveDir,
  defaultConnections,
  initialUrl,
  onClose,
  onAdd,
}: AddUrlModalProps) {
  const [mode, setMode] = useState<"single" | "batch">("single");
  const [url, setUrl] = useState(initialUrl ?? "");
  const [batchText, setBatchText] = useState("");
  const [filename, setFilename] = useState("");
  const [filenameTouched, setFilenameTouched] = useState(false);
  const [category, setCategory] = useState<DownloadCategory>("General");
  const [saveDir, setSaveDir] = useState(defaultSaveDir);
  const [connections, setConnections] = useState(defaultConnections);
  const [showAuth, setShowAuth] = useState(false);
  const [referer, setReferer] = useState("");
  const [cookies, setCookies] = useState("");
  const [userAgent, setUserAgent] = useState("");
  const [probing, setProbing] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [probeInfo, setProbeInfo] = useState<ProbeResult | null>(null);
  const [probeError, setProbeError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const probeTimerRef = useRef<number | null>(null);
  const lastProbedUrlRef = useRef<string>("");

  const isTauri =
    typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

  // IDM-style auto-paste URL from clipboard on modal open.
  useEffect(() => {
    let active = true;
    const readClipboard = async () => {
      try {
        const text = (await navigator.clipboard.readText()).trim();
        if (active && isHttpUrl(text)) {
          setUrl((prev) => (prev ? prev : text));
        }
      } catch {
        // Clipboard permission denied or empty — ignore silently.
      }
    };
    void readClipboard();
    return () => {
      active = false;
    };
  }, []);

  const runProbe = async (targetUrl: string, silent = false) => {
    const trimmed = targetUrl.trim();
    if (!isHttpUrl(trimmed)) {
      if (!silent) {
        setError("Enter a valid http:// or https:// URL first.");
      }
      return;
    }
    if (!isTauri) {
      if (!silent) {
        setProbeError("Desktop backend not connected (open the Snabb window, not browser).");
      }
      return;
    }
    lastProbedUrlRef.current = trimmed;
    setProbeError(null);
    setError(null);
    setProbing(true);
    try {
      const result = await invoke<ProbeResult>("probe_url", {
        url: trimmed,
        cookies: cookies.trim() || undefined,
        referer: referer.trim() || undefined,
        userAgent: userAgent.trim() || undefined,
      });
      setProbeInfo(result);
      if (!filenameTouched && result.filename) {
        setFilename(result.filename);
        setCategory(detectCategory(result.filename));
      }
    } catch (e) {
      setProbeInfo(null);
      setProbeError(String(e));
    } finally {
      setProbing(false);
    }
  };

  // Debounced auto-probe when a valid URL is pasted or typed (just like IDM).
  useEffect(() => {
    if (mode !== "single") return;
    const trimmed = url.trim();
    if (!trimmed) {
      setProbeInfo(null);
      setProbeError(null);
      lastProbedUrlRef.current = "";
      return;
    }

    if (!filenameTouched) {
      const guess = extractFilenameFromUrl(trimmed);
      if (guess) {
        setFilename(guess);
        setCategory(detectCategory(guess));
      }
    }

    if (!isHttpUrl(trimmed) || trimmed === lastProbedUrlRef.current || !isTauri) {
      return;
    }

    if (probeTimerRef.current !== null) {
      window.clearTimeout(probeTimerRef.current);
    }
    probeTimerRef.current = window.setTimeout(() => {
      void runProbe(trimmed, true);
    }, 450);

    return () => {
      if (probeTimerRef.current !== null) {
        window.clearTimeout(probeTimerRef.current);
      }
    };
  }, [url, mode, filenameTouched, isTauri]);

  const handlePickDir = async () => {
    if (!isTauri) {
      setError("Folder picker requires the Snabb desktop window.");
      return;
    }
    try {
      const selected = await open({
        directory: true,
        multiple: false,
        defaultPath: saveDir || undefined,
      });
      if (typeof selected === "string" && selected.trim()) {
        setSaveDir(selected);
      }
    } catch (e) {
      setError(String(e));
    }
  };

  const resolveCategoryDir = (baseDir: string, cat: DownloadCategory): string => {
    const clean = baseDir.trim().replace(/[\\/]+$/, "");
    if (!clean || cat === "General") return clean;
    const sep = clean.includes("\\") ? "\\" : "/";
    return `${clean}${sep}${cat}`;
  };

  const handleAction = async (startNow: boolean) => {
    setError(null);
    if (!isTauri) {
      setError(
        "Snabb desktop backend is not attached. Please use the Snabb app window (not localhost:1420 in a browser)."
      );
      return;
    }

    const targetDir = resolveCategoryDir(saveDir, category);

    if (mode === "batch") {
      const urls = batchText
        .split(/\r?\n/)
        .map((line) => line.trim())
        .filter((line) => isHttpUrl(line));
      if (urls.length === 0) {
        setError("Paste at least one valid http:// or https:// URL (one per line).");
        return;
      }
      setSubmitting(true);
      try {
        for (const u of urls) {
          await onAdd({
            url: u,
            save_dir: targetDir || undefined,
            max_connections: connections,
            cookies: cookies.trim() || undefined,
            referer: referer.trim() || undefined,
            user_agent: userAgent.trim() || undefined,
            start_immediately: startNow,
          });
        }
        onClose();
      } catch (e) {
        setError(String(e));
        setSubmitting(false);
      }
      return;
    }

    const trimmed = url.trim();
    if (!isHttpUrl(trimmed)) {
      setError("Please enter a valid http:// or https:// URL.");
      return;
    }
    setSubmitting(true);
    try {
      await onAdd({
        url: trimmed,
        filename: filename.trim() || undefined,
        save_dir: targetDir || undefined,
        max_connections: connections,
        cookies: cookies.trim() || undefined,
        referer: referer.trim() || undefined,
        user_agent: userAgent.trim() || undefined,
        start_immediately: startNow,
      });
      onClose();
    } catch (e) {
      setError(String(e));
      setSubmitting(false);
    }
  };

  const batchCount = batchText
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter((l) => isHttpUrl(l)).length;

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/65 p-4 backdrop-blur-sm"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="glass-panel animate-modal-in w-full max-w-xl rounded-2xl p-6 shadow-2xl">
        {/* Header */}
        <div className="flex items-start justify-between gap-4">
          <div>
            <h2 className="text-lg font-semibold tracking-[-0.025em] text-white">
              Download File Info
            </h2>
            <p className="mt-0.5 text-xs text-white/50">
              Auto-detects size, filename, and multi-connection range support
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="btn-press rounded-lg p-1.5 text-white/50 hover:bg-white/10 hover:text-white"
            aria-label="Close modal"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {/* Mode toggle: Single URL vs Batch */}
        <div className="mt-4 flex gap-1 rounded-xl bg-white/[0.04] p-1">
          <button
            type="button"
            onClick={() => setMode("single")}
            className={`btn-press flex flex-1 items-center justify-center gap-1.5 rounded-lg py-1.5 text-xs font-medium ${
              mode === "single"
                ? "bg-white/[0.12] text-white"
                : "text-white/55 hover:text-white/85"
            }`}
          >
            <Download className="h-3.5 w-3.5" />
            Single URL
          </button>
          <button
            type="button"
            onClick={() => setMode("batch")}
            className={`btn-press flex flex-1 items-center justify-center gap-1.5 rounded-lg py-1.5 text-xs font-medium ${
              mode === "batch"
                ? "bg-white/[0.12] text-white"
                : "text-white/55 hover:text-white/85"
            }`}
          >
            <Layers className="h-3.5 w-3.5" />
            Batch URLs
            {batchCount > 0 && (
              <span className="rounded bg-[#0A84FF]/25 px-1.5 text-[10px] tabular-nums text-[#64B5FF]">
                {batchCount}
              </span>
            )}
          </button>
        </div>

        <form
          onSubmit={(e) => {
            e.preventDefault();
            void handleAction(true);
          }}
          className="mt-4 space-y-3.5"
        >
          {mode === "single" ? (
            <>
              {/* URL input + Probe */}
              <div>
                <label className="mb-1.5 block text-xs font-medium text-white/70">
                  Address (URL)
                </label>
                <div className="flex gap-2">
                  <input
                    type="text"
                    autoFocus
                    placeholder="https://example.com/file.zip"
                    value={url}
                    onChange={(e) => {
                      setUrl(e.target.value);
                      setFilenameTouched(false);
                    }}
                    className="flex-1 rounded-xl border border-white/10 bg-black/40 px-3 py-2 text-sm text-white placeholder-white/30 outline-none transition focus:border-[#0A84FF]/70 focus:ring-2 focus:ring-[#0A84FF]/20"
                  />
                  <button
                    type="button"
                    onClick={() => void runProbe(url, false)}
                    disabled={probing || !url.trim()}
                    className="btn-press flex items-center gap-1.5 rounded-xl border border-white/10 bg-white/[0.06] px-3 py-2 text-xs font-medium text-white/90 hover:bg-white/[0.12] disabled:opacity-40"
                  >
                    {probing ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <Search className="h-3.5 w-3.5" />
                    )}
                    Check
                  </button>
                </div>
              </div>

              {/* Live probe metadata preview */}
              {probeInfo && (
                <div className="flex flex-wrap items-center gap-2 rounded-xl border border-[#0A84FF]/25 bg-[#0A84FF]/10 px-3 py-2 text-xs">
                  <span className="font-semibold tabular-nums text-white">
                    {formatBytes(probeInfo.total_size)}
                  </span>
                  <span className="text-white/30">•</span>
                  <span
                    className={
                      probeInfo.accept_ranges
                        ? "font-medium text-[#30D158]"
                        : "font-medium text-[#FF9F0A]"
                    }
                  >
                    {probeInfo.accept_ranges
                      ? "Resume & Multi-Segment: Yes"
                      : "Single-Stream Only"}
                  </span>
                  {probeInfo.content_type && (
                    <>
                      <span className="text-white/30">•</span>
                      <span className="text-white/60">
                        {probeInfo.content_type}
                      </span>
                    </>
                  )}
                </div>
              )}

              {probeError && !error && (
                <div className="rounded-xl border border-[#FF9F0A]/30 bg-[#FF9F0A]/10 px-3 py-2 text-[11px] text-[#FFD60A]">
                  Could not pre-check URL ({probeError}). You can still click Start Download to retry.
                </div>
              )}

              {/* Filename + Category */}
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                <div className="sm:col-span-2">
                  <label className="mb-1.5 block text-xs font-medium text-white/70">
                    File Name
                  </label>
                  <input
                    type="text"
                    placeholder="Auto-detected from server"
                    value={filename}
                    onChange={(e) => {
                      setFilename(e.target.value);
                      setFilenameTouched(true);
                    }}
                    className="w-full rounded-xl border border-white/10 bg-black/40 px-3 py-2 text-sm text-white placeholder-white/30 outline-none transition focus:border-[#0A84FF]/70 focus:ring-2 focus:ring-[#0A84FF]/20"
                  />
                </div>
                <div>
                  <label className="mb-1.5 block text-xs font-medium text-white/70">
                    Category
                  </label>
                  <select
                    value={category}
                    onChange={(e) =>
                      setCategory(e.target.value as DownloadCategory)
                    }
                    className="w-full rounded-xl border border-white/10 bg-[#141416] px-2.5 py-2 text-sm text-white outline-none transition focus:border-[#0A84FF]/70"
                  >
                    {DOWNLOAD_CATEGORIES.map((c) => (
                      <option key={c} value={c}>
                        {c}
                      </option>
                    ))}
                  </select>
                </div>
              </div>
            </>
          ) : (
            <div>
              <label className="mb-1.5 block text-xs font-medium text-white/70">
                URLs (one per line)
              </label>
              <textarea
                rows={4}
                autoFocus
                placeholder={"https://example.com/file1.zip\nhttps://example.com/file2.iso"}
                value={batchText}
                onChange={(e) => setBatchText(e.target.value)}
                className="w-full rounded-xl border border-white/10 bg-black/40 px-3 py-2 font-mono text-xs text-white placeholder-white/30 outline-none transition focus:border-[#0A84FF]/70 focus:ring-2 focus:ring-[#0A84FF]/20"
              />
            </div>
          )}

          {/* Save Directory */}
          <div>
            <label className="mb-1.5 block text-xs font-medium text-white/70">
              Save To
            </label>
            <div className="flex gap-2">
              <input
                type="text"
                placeholder="Default Downloads folder"
                value={resolveCategoryDir(saveDir, category)}
                onChange={(e) => {
                  setSaveDir(e.target.value);
                  setCategory("General");
                }}
                className="flex-1 rounded-xl border border-white/10 bg-black/40 px-3 py-2 text-xs text-white/80 outline-none transition focus:border-[#0A84FF]/70"
              />
              <button
                type="button"
                onClick={handlePickDir}
                className="btn-press flex items-center gap-1.5 rounded-xl border border-white/10 bg-white/[0.06] px-3 py-2 text-xs font-medium text-white/90 hover:bg-white/[0.12]"
              >
                <FolderOpen className="h-3.5 w-3.5" />
                Browse
              </button>
            </div>
          </div>

          {/* Connections slider */}
          <div className="flex items-center justify-between gap-4 rounded-xl border border-white/[0.06] bg-white/[0.03] px-3 py-2.5">
            <div className="flex items-center gap-2">
              <Zap className="h-3.5 w-3.5 text-[#0A84FF]" />
              <span className="text-xs font-medium text-white/80">
                Max Connections
              </span>
            </div>
            <div className="flex items-center gap-3">
              <input
                type="range"
                min={1}
                max={32}
                value={connections}
                onChange={(e) => setConnections(Number(e.target.value))}
                className="w-32 accent-[#0A84FF]"
              />
              <span className="w-6 text-right text-xs font-semibold tabular-nums text-white">
                {connections}
              </span>
            </div>
          </div>

          {/* Collapsible Authorization / Headers (IDM style) */}
          <div className="rounded-xl border border-white/[0.06] bg-white/[0.02]">
            <button
              type="button"
              onClick={() => setShowAuth((prev) => !prev)}
              className="flex w-full items-center justify-between px-3 py-2 text-xs font-medium text-white/65 hover:text-white/90"
            >
              <span className="flex items-center gap-1.5">
                <Shield className="h-3.5 w-3.5 text-white/45" />
                Headers & Authorization (optional)
              </span>
              {showAuth ? (
                <ChevronUp className="h-3.5 w-3.5" />
              ) : (
                <ChevronDown className="h-3.5 w-3.5" />
              )}
            </button>
            {showAuth && (
              <div className="space-y-2 border-t border-white/[0.06] p-3">
                <input
                  type="text"
                  placeholder="Referer (e.g. https://site.com/page)"
                  value={referer}
                  onChange={(e) => setReferer(e.target.value)}
                  className="w-full rounded-lg border border-white/10 bg-black/40 px-2.5 py-1.5 text-xs text-white placeholder-white/30 outline-none focus:border-[#0A84FF]/70"
                />
                <input
                  type="text"
                  placeholder="Cookies (name=value; ...)"
                  value={cookies}
                  onChange={(e) => setCookies(e.target.value)}
                  className="w-full rounded-lg border border-white/10 bg-black/40 px-2.5 py-1.5 text-xs text-white placeholder-white/30 outline-none focus:border-[#0A84FF]/70"
                />
                <input
                  type="text"
                  placeholder="Custom User-Agent"
                  value={userAgent}
                  onChange={(e) => setUserAgent(e.target.value)}
                  className="w-full rounded-lg border border-white/10 bg-black/40 px-2.5 py-1.5 text-xs text-white placeholder-white/30 outline-none focus:border-[#0A84FF]/70"
                />
              </div>
            )}
          </div>

          {error && (
            <div className="rounded-xl border border-[#FF453A]/30 bg-[#FF453A]/10 px-3 py-2 text-xs text-[#FF6961]">
              {error}
            </div>
          )}

          {/* IDM-style action buttons */}
          <div className="flex items-center justify-end gap-2 pt-2">
            <button
              type="button"
              onClick={onClose}
              className="btn-press rounded-xl border border-white/10 bg-white/[0.05] px-3.5 py-2 text-xs font-medium text-white/75 hover:bg-white/[0.1]"
            >
              Cancel
            </button>
            <button
              type="button"
              disabled={submitting}
              onClick={() => void handleAction(false)}
              className="btn-press flex items-center gap-1.5 rounded-xl border border-white/10 bg-white/[0.08] px-3.5 py-2 text-xs font-medium text-white hover:bg-white/[0.14] disabled:opacity-40"
            >
              <Clock className="h-3.5 w-3.5" />
              Download Later
            </button>
            <button
              type="submit"
              disabled={submitting}
              className="btn-press flex items-center gap-1.5 rounded-xl bg-[#0A84FF] px-4 py-2 text-xs font-semibold text-white hover:bg-[#2997FF] disabled:opacity-40"
            >
              {submitting ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Download className="h-3.5 w-3.5" />
              )}
              Start Download
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
