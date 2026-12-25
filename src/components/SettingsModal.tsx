import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { Check, Copy, FolderOpen, X } from "lucide-react";
import type { AppSettings } from "../types";

interface SettingsModalProps {
  settings: AppSettings;
  onClose: () => void;
  onSave: (next: AppSettings) => Promise<void>;
}

export function SettingsModal({ settings, onClose, onSave }: SettingsModalProps) {
  const [draft, setDraft] = useState<AppSettings>({ ...settings });
  const [copied, setCopied] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handlePickDir = async () => {
    try {
      const selected = await open({
        directory: true,
        multiple: false,
        defaultPath: draft.default_save_dir || undefined,
      });
      if (typeof selected === "string" && selected.trim()) {
        setDraft((prev) => ({ ...prev, default_save_dir: selected }));
      }
    } catch (e) {
      setError(String(e));
    }
  };

  const handleCopyToken = async () => {
    try {
      await navigator.clipboard.writeText(draft.bridge_token);
      setCopied(true);
      setTimeout(() => setCopied(false), 1800);
    } catch {
      setError("Could not copy token to clipboard.");
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    setError(null);
    try {
      await onSave(draft);
      onClose();
    } catch (e) {
      setError(String(e));
      setSaving(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4 backdrop-blur-sm"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="glass-panel animate-modal-in w-full max-w-lg rounded-2xl p-6 shadow-2xl">
        <div className="flex items-center justify-between">
          <div>
            <h2 className="text-lg font-semibold tracking-[-0.025em] text-white">
              Settings
            </h2>
            <p className="mt-0.5 text-xs text-white/50">
              Engine defaults, bandwidth limit, and browser bridge
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="btn-press rounded-lg p-1.5 text-white/50 hover:bg-white/10 hover:text-white"
            aria-label="Close settings"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <form onSubmit={handleSubmit} className="mt-5 space-y-4">
          <div>
            <label className="mb-1.5 block text-xs font-medium text-white/70">
              Default Download Folder
            </label>
            <div className="flex gap-2">
              <input
                type="text"
                value={draft.default_save_dir}
                onChange={(e) =>
                  setDraft({ ...draft, default_save_dir: e.target.value })
                }
                className="flex-1 rounded-xl border border-white/10 bg-black/40 px-3 py-2 text-xs text-white/85 outline-none focus:border-[#0A84FF]/70"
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

          <div className="grid grid-cols-2 gap-3">
            <div className="rounded-xl border border-white/[0.06] bg-white/[0.03] p-3">
              <label className="block text-xs font-medium text-white/70">
                Default Connections
              </label>
              <div className="mt-2 flex items-center gap-2">
                <input
                  type="range"
                  min={1}
                  max={32}
                  value={draft.default_connections}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      default_connections: Number(e.target.value),
                    })
                  }
                  className="flex-1 accent-[#0A84FF]"
                />
                <span className="w-6 text-right text-xs font-semibold tabular-nums text-white">
                  {draft.default_connections}
                </span>
              </div>
            </div>

            <div className="rounded-xl border border-white/[0.06] bg-white/[0.03] p-3">
              <label className="block text-xs font-medium text-white/70">
                Speed Limit (KB/s)
              </label>
              <input
                type="number"
                min={0}
                step={128}
                value={draft.speed_limit_kbps}
                onChange={(e) =>
                  setDraft({
                    ...draft,
                    speed_limit_kbps: Math.max(0, Number(e.target.value) || 0),
                  })
                }
                placeholder="0 = Unlimited"
                className="mt-2 w-full rounded-lg border border-white/10 bg-black/40 px-2.5 py-1 text-xs tabular-nums text-white outline-none focus:border-[#0A84FF]/70"
              />
              <span className="mt-1 block text-[10px] text-white/40">
                0 = unlimited
              </span>
            </div>
          </div>

          {/* Browser extension bridge details */}
          <div className="rounded-xl border border-white/[0.08] bg-black/30 p-3.5">
            <div className="flex items-center justify-between">
              <span className="text-xs font-semibold text-white/90">
                Browser Extension Bridge
              </span>
              <span className="rounded-full bg-[#30D158]/15 px-2 py-0.5 text-[10px] font-medium tabular-nums text-[#30D158]">
                127.0.0.1:{draft.bridge_port}
              </span>
            </div>
            <p className="mt-1 text-[11px] text-white/45">
              Load the unpacked <code className="text-white/70">extension/</code> folder in Chrome/Edge/Brave and paste this token into the Snabb extension popup.
            </p>
            <div className="mt-2.5 flex items-center gap-2">
              <input
                type="text"
                readOnly
                value={draft.bridge_token}
                className="flex-1 rounded-lg border border-white/10 bg-black/50 px-2.5 py-1.5 font-mono text-[11px] text-white/75 outline-none"
              />
              <button
                type="button"
                onClick={handleCopyToken}
                className="btn-press flex items-center gap-1 rounded-lg border border-white/10 bg-white/[0.07] px-2.5 py-1.5 text-[11px] font-medium text-white hover:bg-white/[0.14]"
              >
                {copied ? (
                  <>
                    <Check className="h-3 w-3 text-[#30D158]" />
                    Copied
                  </>
                ) : (
                  <>
                    <Copy className="h-3 w-3" />
                    Copy
                  </>
                )}
              </button>
            </div>
          </div>

          {error && (
            <div className="rounded-xl border border-[#FF453A]/30 bg-[#FF453A]/10 px-3 py-2 text-xs text-[#FF6961]">
              {error}
            </div>
          )}

          <div className="flex justify-end gap-2 pt-2">
            <button
              type="button"
              onClick={onClose}
              className="btn-press rounded-xl border border-white/10 bg-white/[0.05] px-4 py-2 text-xs font-medium text-white/80 hover:bg-white/[0.1]"
            >
              Cancel
            </button>
            <button
              type="submit"
              disabled={saving}
              className="btn-press rounded-xl bg-[#0A84FF] px-4 py-2 text-xs font-semibold text-white hover:bg-[#2997FF] disabled:opacity-40"
            >
              {saving ? "Saving..." : "Save Changes"}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
