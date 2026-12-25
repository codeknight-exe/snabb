import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import {
  Activity,
  ChevronDown,
  ChevronUp,
  ClipboardCheck,
  Download,
  FolderOpen,
  Pause,
  Play,
  Plus,
  RotateCcw,
  Settings,
  Trash2,
  Zap,
} from "lucide-react";
import { AddUrlModal } from "./components/AddUrlModal";
import { SegmentVisualizer } from "./components/SegmentVisualizer";
import { SettingsModal } from "./components/SettingsModal";
import type {
  AddDownloadRequest,
  AppSettings,
  DownloadItem,
  FilterTab,
} from "./types";
import {
  formatBytes,
  formatEta,
  formatPercent,
  formatSpeed,
} from "./utils/format";

const TABS: { id: FilterTab; label: string }[] = [
  { id: "active", label: "Active" },
  { id: "queued", label: "Queued" },
  { id: "completed", label: "Completed" },
  { id: "all", label: "All" },
];

export default function App() {
  const [downloads, setDownloads] = useState<DownloadItem[]>([]);
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [tab, setTab] = useState<FilterTab>("active");
  const [expandedIds, setExpandedIds] = useState<Record<string, boolean>>({});
  const [showAdd, setShowAdd] = useState(false);
  const [pendingUrl, setPendingUrl] = useState<string | undefined>(undefined);
  const [clipboardMonitor, setClipboardMonitor] = useState<boolean>(() => {
    try {
      return localStorage.getItem("boltget.clipboardMonitor") !== "false";
    } catch {
      return true;
    }
  });
  const lastClipboardRef = useRef<string>("");
  const [showSettings, setShowSettings] = useState(false);
  const [loading, setLoading] = useState(true);
  const [errorBanner, setErrorBanner] = useState<string | null>(null);

  const loadInitial = useCallback(async () => {
    try {
      const [list, cfg] = await Promise.all([
        invoke<DownloadItem[]>("list_downloads"),
        invoke<AppSettings>("get_settings"),
      ]);
      setDownloads(list);
      setSettings(cfg);
      setErrorBanner(null);
    } catch (e) {
      setErrorBanner(String(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadInitial();

    let cancelled = false;
    const unlisteners: UnlistenFn[] = [];

    const setup = async () => {
      const u1 = await listen<DownloadItem>("download-added", (ev) => {
        if (cancelled) return;
        setDownloads((prev) => {
          const exists = prev.some((d) => d.id === ev.payload.id);
          return exists ? prev : [ev.payload, ...prev];
        });
      });
      const u2 = await listen<DownloadItem>("download-updated", (ev) => {
        if (cancelled) return;
        setDownloads((prev) => {
          const idx = prev.findIndex((d) => d.id === ev.payload.id);
          if (idx === -1) return [ev.payload, ...prev];
          const copy = [...prev];
          copy[idx] = ev.payload;
          return copy;
        });
      });
      const u3 = await listen<string>("download-removed", (ev) => {
        if (cancelled) return;
        setDownloads((prev) => prev.filter((d) => d.id !== ev.payload));
      });
      unlisteners.push(u1, u2, u3);
    };
    void setup();

    return () => {
      cancelled = true;
      for (const u of unlisteners) {
        u();
      }
    };
  }, [loadInitial]);

  // Zero-extension Clipboard Download Monitor: detects copied direct download links
  // from ANY browser (Chrome, Brave, Edge, Firefox, etc.) and opens Download File Info.
  useEffect(() => {
    if (!clipboardMonitor) return;
    if (typeof window === "undefined" || !("__TAURI_INTERNALS__" in window)) {
      return;
    }

    const DOWNLOAD_EXT_RE =
      /\.(zip|7z|rar|tar|gz|bz2|xz|iso|img|exe|msi|dmg|pkg|deb|rpm|appimage|apk|mp4|mkv|avi|mov|webm|m4v|mp3|wav|flac|aac|ogg|pdf|docx|xlsx|pptx|epub|bin)(?:$|\?|#)/i;

    let cancelled = false;
    const poll = async () => {
      if (cancelled || showAdd) return;
      try {
        const raw = (await navigator.clipboard.readText()).trim();
        if (!raw || raw === lastClipboardRef.current) return;
        if (!/^https?:\/\/\S+$/i.test(raw)) return;
        if (!DOWNLOAD_EXT_RE.test(raw)) return;
        lastClipboardRef.current = raw;

        const alreadyExists = downloads.some(
          (d) => d.url === raw || d.final_url === raw
        );
        if (alreadyExists) return;

        setPendingUrl(raw);
        setShowAdd(true);
        try {
          const win = getCurrentWindow();
          await win.show();
          await win.setFocus();
        } catch {
          // ignore if window API is unavailable
        }
      } catch {
        // Clipboard empty or unfocused — ignore quietly.
      }
    };

    const id = window.setInterval(() => {
      void poll();
    }, 1200);

    return () => {
      cancelled = true;
      window.clearInterval(id);
    };
  }, [clipboardMonitor, showAdd, downloads]);

  const counts = useMemo(() => {
    let active = 0;
    let queued = 0;
    let completed = 0;
    for (const d of downloads) {
      if (
        d.status === "downloading" ||
        d.status === "probing" ||
        d.status === "paused" ||
        d.status === "error"
      ) {
        active += 1;
      }
      if (d.status === "queued") queued += 1;
      if (d.status === "completed") completed += 1;
    }
    return { active, queued, completed, all: downloads.length };
  }, [downloads]);

  const filtered = useMemo(() => {
    switch (tab) {
      case "active":
        return downloads.filter(
          (d) =>
            d.status === "downloading" ||
            d.status === "probing" ||
            d.status === "paused" ||
            d.status === "error"
        );
      case "queued":
        return downloads.filter((d) => d.status === "queued");
      case "completed":
        return downloads.filter((d) => d.status === "completed");
      default:
        return downloads;
    }
  }, [downloads, tab]);

  const totalSpeedBps = useMemo(
    () =>
      downloads.reduce(
        (acc, d) => (d.status === "downloading" ? acc + d.speed_bps : acc),
        0
      ),
    [downloads]
  );

  const totalActiveConns = useMemo(
    () =>
      downloads.reduce(
        (acc, d) =>
          d.status === "downloading" ? acc + d.active_connections : acc,
        0
      ),
    [downloads]
  );

  const handleAdd = async (request: AddDownloadRequest) => {
    await invoke<DownloadItem>("add_download", { request });
    if (request.start_immediately === false) {
      setTab("queued");
    } else {
      setTab("active");
    }
  };

  const handlePause = async (id: string) => {
    await invoke("pause_download", { id });
  };

  const handleResume = async (id: string) => {
    await invoke("resume_download", { id });
  };

  const handlePauseAll = async () => {
    await invoke("pause_all_downloads");
  };

  const handleDelete = async (id: string, removeFile = false) => {
    await invoke("delete_download", { id, removeFile });
  };

  const handleReveal = async (savePath: string) => {
    try {
      await revealItemInDir(savePath);
    } catch (e) {
      setErrorBanner(String(e));
    }
  };

  const handleSaveSettings = async (next: AppSettings) => {
    const saved = await invoke<AppSettings>("update_settings", {
      settings: next,
    });
    setSettings(saved);
  };

  const toggleExpand = (id: string) => {
    setExpandedIds((prev) => ({ ...prev, [id]: !prev[id] }));
  };

  return (
    <div className="flex h-full flex-col bg-[#0D0D0F] text-[#F5F5F7]">
      {/* Top Bar */}
      <header className="glass-panel flex items-center justify-between border-x-0 border-t-0 px-6 py-3.5">
        <div className="flex items-center gap-3">
          <div className="flex h-8 w-8 items-center justify-center rounded-xl bg-[#0A84FF]/15 text-[#0A84FF] ring-1 ring-[#0A84FF]/30">
            <Zap className="h-4 w-4 fill-current" />
          </div>
          <div>
            <h1 className="text-[15px] font-semibold tracking-[-0.025em] text-white">
              Snabb
            </h1>
            <p className="text-[11px] text-white/45">
              Multi-connection engine
            </p>
          </div>
        </div>

        {/* Live Telemetry */}
        <div className="hidden items-center gap-4 rounded-xl border border-white/[0.07] bg-white/[0.03] px-3.5 py-1.5 text-xs sm:flex">
          <div className="flex items-center gap-1.5">
            <Activity className="h-3.5 w-3.5 text-[#0A84FF]" />
            <span className="font-medium tabular-nums text-white">
              {formatSpeed(totalSpeedBps)}
            </span>
          </div>
          <span className="h-3 w-px bg-white/10" />
          <div className="text-white/55 tabular-nums">
            <span className="font-medium text-white/90">{totalActiveConns}</span>{" "}
            active chunks
          </div>
          {settings && settings.speed_limit_kbps > 0 && (
            <>
              <span className="h-3 w-px bg-white/10" />
              <div className="text-[#FF9F0A] tabular-nums">
                Limit {settings.speed_limit_kbps} KB/s
              </div>
            </>
          )}
        </div>

        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={() => {
              setClipboardMonitor((prev) => {
                const next = !prev;
                try {
                  localStorage.setItem("boltget.clipboardMonitor", String(next));
                } catch {
                  // ignore storage errors
                }
                return next;
              });
            }}
            className={`btn-press flex items-center gap-1.5 rounded-xl border px-3 py-1.5 text-xs font-medium ${
              clipboardMonitor
                ? "border-[#0A84FF]/35 bg-[#0A84FF]/15 text-[#64B5FF]"
                : "border-white/10 bg-white/[0.05] text-white/55 hover:bg-white/[0.1]"
            }`}
            title="Auto-detect copied download links from any browser"
          >
            <ClipboardCheck className="h-3.5 w-3.5" />
            {clipboardMonitor ? "Clipboard On" : "Clipboard Off"}
          </button>
          <button
            type="button"
            onClick={handlePauseAll}
            disabled={totalActiveConns === 0}
            className="btn-press flex items-center gap-1.5 rounded-xl border border-white/10 bg-white/[0.05] px-3 py-1.5 text-xs font-medium text-white/80 hover:bg-white/[0.1] disabled:opacity-35"
            title="Pause all active downloads"
          >
            <Pause className="h-3.5 w-3.5" />
            Pause All
          </button>
          <button
            type="button"
            onClick={() => setShowSettings(true)}
            className="btn-press rounded-xl border border-white/10 bg-white/[0.05] p-2 text-white/75 hover:bg-white/[0.1] hover:text-white"
            aria-label="Settings"
          >
            <Settings className="h-4 w-4" />
          </button>
          <button
            type="button"
            onClick={() => setShowAdd(true)}
            className="btn-press flex items-center gap-1.5 rounded-xl bg-[#0A84FF] px-3.5 py-2 text-xs font-semibold text-white hover:bg-[#2997FF]"
          >
            <Plus className="h-3.5 w-3.5 stroke-[2.5]" />
            Add URL
          </button>
        </div>
      </header>

      {/* Filter Tabs */}
      <nav className="flex items-center justify-between border-b border-white/[0.07] px-6 py-2.5">
        <div className="flex items-center gap-1 rounded-xl bg-white/[0.04] p-1">
          {TABS.map((t) => {
            const isSelected = tab === t.id;
            const count = counts[t.id];
            return (
              <button
                key={t.id}
                type="button"
                onClick={() => setTab(t.id)}
                className={`btn-press flex items-center gap-2 rounded-lg px-3 py-1.5 text-xs font-medium ${
                  isSelected
                    ? "bg-white/[0.12] text-white shadow-sm"
                    : "text-white/55 hover:text-white/85"
                }`}
              >
                {t.label}
                <span
                  className={`rounded-md px-1.5 py-0.5 text-[10px] tabular-nums ${
                    isSelected
                      ? "bg-[#0A84FF]/25 text-[#64B5FF]"
                      : "bg-white/[0.06] text-white/45"
                  }`}
                >
                  {count}
                </span>
              </button>
            );
          })}
        </div>

        <span className="text-[11px] text-white/35">
          Close window minimizes to system tray
        </span>
      </nav>

      {errorBanner && (
        <div className="mx-6 mt-3 flex items-center justify-between rounded-xl border border-[#FF453A]/30 bg-[#FF453A]/10 px-4 py-2 text-xs text-[#FF6961]">
          <span>{errorBanner}</span>
          <button
            type="button"
            onClick={() => setErrorBanner(null)}
            className="text-white/60 hover:text-white"
          >
            Dismiss
          </button>
        </div>
      )}

      {/* Download List */}
      <main className="flex-1 overflow-y-auto px-6 py-4">
        {loading ? (
          <div className="space-y-3">
            {[0, 1, 2].map((i) => (
              <div
                key={i}
                className="glass-panel h-24 animate-pulse rounded-2xl bg-white/[0.03]"
              />
            ))}
          </div>
        ) : filtered.length === 0 ? (
          <div className="flex h-full flex-col items-center justify-center text-center">
            <div className="flex h-12 w-12 items-center justify-center rounded-2xl border border-white/[0.08] bg-white/[0.04] text-white/40">
              <Download className="h-5 w-5" />
            </div>
            <h3 className="mt-4 text-sm font-medium text-white/85">
              No {tab === "all" ? "" : tab} downloads
            </h3>
            <p className="mt-1 max-w-xs text-xs text-white/45">
              Paste a direct download link with Add URL, or copy one from any browser with Clipboard On.
            </p>
            <button
              type="button"
              onClick={() => setShowAdd(true)}
              className="btn-press mt-4 flex items-center gap-1.5 rounded-xl bg-[#0A84FF]/15 px-3.5 py-2 text-xs font-medium text-[#64B5FF] ring-1 ring-[#0A84FF]/30 hover:bg-[#0A84FF]/25"
            >
              <Plus className="h-3.5 w-3.5" />
              Add URL
            </button>
          </div>
        ) : (
          <div className="space-y-3">
            {filtered.map((item) => {
              const pct = formatPercent(item.downloaded_bytes, item.total_size);
              const isExpanded =
                expandedIds[item.id] ?? item.status === "downloading";
              const isActive =
                item.status === "downloading" || item.status === "probing";

              const statusColor =
                item.status === "completed"
                  ? "text-[#30D158] bg-[#30D158]/15"
                  : item.status === "downloading"
                    ? "text-[#64B5FF] bg-[#0A84FF]/15"
                    : item.status === "probing"
                      ? "text-[#64B5FF] bg-[#0A84FF]/15"
                      : item.status === "paused"
                        ? "text-[#FF9F0A] bg-[#FF9F0A]/15"
                        : item.status === "error"
                          ? "text-[#FF6961] bg-[#FF453A]/15"
                          : "text-white/60 bg-white/10";

              return (
                <article
                  key={item.id}
                  className="glass-panel rounded-2xl p-4 transition-colors hover:border-white/[0.13]"
                >
                  <div className="flex items-start justify-between gap-4">
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2.5">
                        <h3
                          className="truncate text-[14px] font-medium tracking-[-0.015em] text-white"
                          title={item.filename}
                        >
                          {item.filename}
                        </h3>
                        <span
                          className={`shrink-0 rounded-full px-2 py-0.5 text-[10px] font-semibold uppercase tracking-wider ${statusColor}`}
                        >
                          {item.status}
                        </span>
                      </div>

                      <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] tabular-nums text-white/50">
                        <span>
                          {formatBytes(item.downloaded_bytes)} /{" "}
                          {item.total_size ? formatBytes(item.total_size) : "Unknown"}
                        </span>
                        {item.total_size && (
                          <span className="font-medium text-white/75">
                            {pct.toFixed(1)}%
                          </span>
                        )}
                        {item.status === "downloading" && (
                          <>
                            <span className="text-[#64B5FF]">
                              {formatSpeed(item.speed_bps)}
                            </span>
                            <span>ETA {formatEta(item.eta_seconds)}</span>
                          </>
                        )}
                        <span>
                          {item.accept_ranges
                            ? `${item.active_connections}/${item.max_connections} conns`
                            : "1 stream"}
                        </span>
                      </div>

                      {item.error_message && (
                        <p className="mt-1.5 text-[11px] text-[#FF6961]">
                          {item.error_message}
                        </p>
                      )}
                    </div>

                    {/* Row actions */}
                    <div className="flex shrink-0 items-center gap-1">
                      {isActive ? (
                        <button
                          type="button"
                          onClick={() => void handlePause(item.id)}
                          className="btn-press rounded-lg border border-white/10 bg-white/[0.05] p-1.5 text-white/80 hover:bg-white/[0.12]"
                          title="Pause"
                        >
                          <Pause className="h-3.5 w-3.5" />
                        </button>
                      ) : item.status === "completed" ? (
                        <button
                          type="button"
                          onClick={() => void handleReveal(item.save_path)}
                          className="btn-press rounded-lg border border-white/10 bg-white/[0.05] p-1.5 text-white/80 hover:bg-white/[0.12]"
                          title="Show in folder"
                        >
                          <FolderOpen className="h-3.5 w-3.5" />
                        </button>
                      ) : (
                        <button
                          type="button"
                          onClick={() => void handleResume(item.id)}
                          className="btn-press rounded-lg border border-white/10 bg-[#0A84FF]/15 p-1.5 text-[#64B5FF] hover:bg-[#0A84FF]/25"
                          title={item.status === "error" ? "Retry" : "Resume"}
                        >
                          {item.status === "error" ? (
                            <RotateCcw className="h-3.5 w-3.5" />
                          ) : (
                            <Play className="h-3.5 w-3.5" />
                          )}
                        </button>
                      )}

                      <button
                        type="button"
                        onClick={() => toggleExpand(item.id)}
                        className="btn-press rounded-lg border border-white/10 bg-white/[0.05] p-1.5 text-white/65 hover:bg-white/[0.12] hover:text-white"
                        title="Toggle segment visualizer"
                      >
                        {isExpanded ? (
                          <ChevronUp className="h-3.5 w-3.5" />
                        ) : (
                          <ChevronDown className="h-3.5 w-3.5" />
                        )}
                      </button>

                      <button
                        type="button"
                        onClick={() => void handleDelete(item.id, false)}
                        className="btn-press rounded-lg border border-white/10 bg-white/[0.05] p-1.5 text-white/55 hover:border-[#FF453A]/40 hover:bg-[#FF453A]/15 hover:text-[#FF6961]"
                        title="Remove from list"
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </button>
                    </div>
                  </div>

                  {/* Main progress bar */}
                  <div className="mt-3 h-1.5 w-full overflow-hidden rounded-full bg-white/[0.07]">
                    <div
                      className="h-full origin-left rounded-full transition-transform duration-200 ease-out"
                      style={{
                        transform: `scaleX(${
                          item.status === "completed" ? 1 : pct / 100
                        })`,
                        backgroundColor:
                          item.status === "completed"
                            ? "#30D158"
                            : item.status === "error"
                              ? "#FF453A"
                              : item.status === "paused"
                                ? "#FF9F0A"
                                : "#0A84FF",
                      }}
                    />
                  </div>

                  {/* Expandable per-segment visualizer */}
                  {isExpanded && (
                    <SegmentVisualizer
                      segments={item.segments}
                      totalSize={item.total_size}
                      acceptRanges={item.accept_ranges}
                    />
                  )}
                </article>
              );
            })}
          </div>
        )}
      </main>

      {showAdd && (
        <AddUrlModal
          defaultSaveDir={settings?.default_save_dir ?? ""}
          defaultConnections={settings?.default_connections ?? 8}
          initialUrl={pendingUrl}
          onClose={() => {
            setShowAdd(false);
            setPendingUrl(undefined);
          }}
          onAdd={handleAdd}
        />
      )}

      {showSettings && settings && (
        <SettingsModal
          settings={settings}
          onClose={() => setShowSettings(false)}
          onSave={handleSaveSettings}
        />
      )}
    </div>
  );
}
