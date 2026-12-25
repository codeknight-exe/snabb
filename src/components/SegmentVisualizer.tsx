import type { SegmentInfo } from "../types";
import { formatBytes } from "../utils/format";

interface SegmentVisualizerProps {
  segments: SegmentInfo[];
  totalSize: number | null;
  acceptRanges: boolean;
}

export function SegmentVisualizer({
  segments,
  totalSize,
  acceptRanges,
}: SegmentVisualizerProps) {
  if (!acceptRanges || !totalSize || segments.length === 0) {
    return (
      <div className="mt-3 rounded-lg border border-white/[0.06] bg-black/30 px-3 py-2 text-xs text-white/50">
        Single-stream download (server does not advertise byte-range support or total size is unknown).
      </div>
    );
  }

  const ordered = [...segments].sort((a, b) => a.start_byte - b.start_byte);

  return (
    <div className="mt-3 space-y-2.5 rounded-xl border border-white/[0.06] bg-black/30 p-3">
      {/* Unified proportional map of the entire file */}
      <div className="relative h-3 w-full overflow-hidden rounded-full bg-white/[0.06]">
        {ordered.map((seg) => {
          const segLen = Math.max(1, seg.end_byte - seg.start_byte + 1);
          const leftPct = (seg.start_byte / totalSize) * 100;
          const widthPct = (segLen / totalSize) * 100;
          const fillPct = Math.min(100, (seg.downloaded_bytes / segLen) * 100);
          const isError = seg.status === "error";
          const isDone = seg.status === "completed" || fillPct >= 99.99;

          return (
            <div
              key={`${seg.idx}-${seg.start_byte}`}
              className="absolute top-0 bottom-0 border-r border-[#0D0D0F]/80 last:border-r-0"
              style={{ left: `${leftPct}%`, width: `${widthPct}%` }}
              title={`Chunk #${seg.idx + 1}: ${formatBytes(seg.downloaded_bytes)} / ${formatBytes(segLen)} (${seg.status})`}
            >
              <div
                className="h-full origin-left transition-transform duration-200 ease-out"
                style={{
                  transform: `scaleX(${fillPct / 100})`,
                  backgroundColor: isError
                    ? "#FF453A"
                    : isDone
                      ? "#30D158"
                      : "#0A84FF",
                }}
              />
            </div>
          );
        })}
      </div>

      {/* Per-segment breakdown grid */}
      <div className="grid grid-cols-2 gap-1.5 sm:grid-cols-4">
        {ordered.map((seg) => {
          const segLen = Math.max(1, seg.end_byte - seg.start_byte + 1);
          const pct = Math.min(100, (seg.downloaded_bytes / segLen) * 100);
          const dotColor =
            seg.status === "completed" || pct >= 99.99
              ? "bg-[#30D158]"
              : seg.status === "downloading"
                ? "bg-[#0A84FF]"
                : seg.status === "error"
                  ? "bg-[#FF453A]"
                  : "bg-white/30";

          return (
            <div
              key={`card-${seg.idx}-${seg.start_byte}`}
              className="rounded-lg border border-white/[0.06] bg-white/[0.03] px-2 py-1.5"
            >
              <div className="flex items-center justify-between text-[11px]">
                <span className="flex items-center gap-1.5 font-medium text-white/80">
                  <span className={`h-1.5 w-1.5 rounded-full ${dotColor}`} />
                  #{seg.idx + 1}
                </span>
                <span className="tabular-nums text-white/50">
                  {pct.toFixed(0)}%
                </span>
              </div>
              <div className="mt-1 h-1 w-full overflow-hidden rounded-full bg-white/[0.07]">
                <div
                  className="h-full origin-left bg-[#0A84FF] transition-transform duration-200 ease-out"
                  style={{
                    transform: `scaleX(${pct / 100})`,
                    backgroundColor:
                      seg.status === "completed" || pct >= 99.99
                        ? "#30D158"
                        : seg.status === "error"
                          ? "#FF453A"
                          : "#0A84FF",
                  }}
                />
              </div>
              <div className="mt-1 flex items-center justify-between text-[10px] tabular-nums text-white/40">
                <span>{formatBytes(seg.downloaded_bytes)}</span>
                <span>{formatBytes(segLen)}</span>
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}
