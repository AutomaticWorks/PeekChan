import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  AlertTriangle,
  ArrowUpCircle,
  Download,
  ExternalLink,
  Loader2,
  ShieldCheck,
  X,
} from "lucide-react";
import { tauriClient } from "../../shared/tauriClient";
import type {
  UpdateCheckResult,
  UpdateDownloadProgressPayload,
  UpdateInstallOutcome,
} from "../../shared/types";

function formatBytes(bytes: number): string {
  if (bytes <= 0) return "0 B";
  const mb = bytes / (1024 * 1024);
  if (mb >= 1) return `${mb.toFixed(1)} MB`;
  return `${Math.max(1, Math.round(bytes / 1024))} KB`;
}

function formatSpeed(bps: number): string {
  if (bps <= 0) return "";
  const mb = bps / (1024 * 1024);
  if (mb >= 1) return `${mb.toFixed(1)} MB/s`;
  return `${Math.round(bps / 1024)} KB/s`;
}

function formatReleaseDate(iso: string | null): string | null {
  if (!iso) return null;
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return null;
  return date.toLocaleDateString(undefined, {
    year: "numeric",
    month: "short",
    day: "numeric",
  });
}

interface UpdateModalProps {
  update: UpdateCheckResult;
  onLater: () => void;
  onCompleted: (outcome: UpdateInstallOutcome) => void;
  onToast: (text: string, kind?: "info" | "success" | "warning" | "error") => void;
}

export function UpdateModal({
  update,
  onLater,
  onCompleted,
  onToast,
}: UpdateModalProps) {
  const [installing, setInstalling] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const [progress, setProgress] = useState<UpdateDownloadProgressPayload | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [exiting, setExiting] = useState(false);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;

    void tauriClient
      .onUpdateProgress((payload) => {
        if (!disposed && mountedRef.current) {
          setProgress(payload);
        }
      })
      .then((fn) => {
        if (disposed) {
          fn();
        } else {
          unlisten = fn;
        }
      })
      .catch(() => {});

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !installing && !exiting) {
        onLater();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [installing, exiting, onLater]);

  const handleUpdateNow = async () => {
    if (installing || exiting) return;
    setInstalling(true);
    setCancelling(false);
    setError(null);
    setProgress(null);

    try {
      const outcome = await tauriClient.installUpdate();
      if (!mountedRef.current) return;
      if (outcome.will_exit) {
        setExiting(true);
        onToast(outcome.message, "info");
      } else {
        setInstalling(false);
        onCompleted(outcome);
      }
    } catch (err) {
      if (!mountedRef.current) return;
      const msg = String(err);
      setInstalling(false);
      setCancelling(false);
      if (msg.toLowerCase().includes("cancelled")) {
        setProgress(null);
        onToast("Update download cancelled.", "info");
      } else {
        setError(msg);
      }
    }
  };

  const handleCancelDownload = async () => {
    if (!installing || cancelling) return;
    setCancelling(true);
    try {
      await tauriClient.cancelUpdateDownload();
    } catch {
      if (mountedRef.current) setCancelling(false);
    }
  };

  const handleOpenReleasePage = async () => {
    try {
      await tauriClient.openUpdateReleaseUrl();
      onToast("Opened PeekChan release page in your browser.", "info");
    } catch (err) {
      onToast(`Could not open release page: ${String(err)}`, "error");
    }
  };

  const publishedLabel = formatReleaseDate(update.published_at);
  const isBusy = installing || exiting;

  return createPortal(
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/55 p-4 backdrop-blur-xs"
      onClick={() => {
        if (!isBusy) onLater();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby="update-modal-title"
        onClick={(e) => e.stopPropagation()}
        className="w-full max-w-lg space-y-4 rounded-xl border border-line-strong bg-surface p-5 text-ink shadow-xl"
      >
        {/* Header */}
        <div className="flex items-start justify-between gap-3">
          <div className="flex items-start gap-3">
            <div className="rounded-lg border border-accent-border bg-accent-soft p-2 text-accent-text">
              <ArrowUpCircle className="h-5 w-5" />
            </div>
            <div>
              <h3 id="update-modal-title" className="text-sm font-semibold text-ink">
                Update Available
              </h3>
              <div className="mt-1 flex flex-wrap items-center gap-1.5 text-xs text-ink-muted">
                <span className="rounded border border-line bg-surface-subtle px-1.5 py-0.5 font-mono text-[11px] text-ink-secondary">
                  v{update.current_version}
                </span>
                <span>&rarr;</span>
                <span className="rounded border border-accent-border bg-accent-soft px-1.5 py-0.5 font-mono text-[11px] font-medium text-accent-text">
                  v{update.latest_version}
                </span>
                {publishedLabel && (
                  <>
                    <span>&middot;</span>
                    <span>{publishedLabel}</span>
                  </>
                )}
              </div>
            </div>
          </div>

          {!isBusy && (
            <button
              type="button"
              onClick={onLater}
              aria-label="Close update dialog"
              className="rounded-md p-1 text-ink-muted transition hover:bg-surface-hover hover:text-ink"
            >
              <X className="h-4 w-4" />
            </button>
          )}
        </div>

        {/* Prompt copy */}
        <p className="text-xs leading-relaxed text-ink-secondary">
          A new version of PeekChan ({update.release_name}) is ready. Would you like to update now
          or remind yourself later?
        </p>

        {/* Release Notes */}
        {update.release_notes && (
          <div className="space-y-1.5">
            <p className="text-[11px] font-medium text-ink-muted">Release Notes</p>
            <div className="max-h-48 overflow-y-auto rounded-lg border border-line bg-surface-subtle p-3 text-xs leading-relaxed whitespace-pre-wrap text-ink-secondary">
              {update.release_notes}
            </div>
          </div>
        )}

        {/* Installer / Platform info */}
        {update.can_auto_install && update.asset_name ? (
          <div className="flex items-center gap-2 rounded-lg border border-line bg-surface-subtle px-3 py-2 text-[11px] text-ink-secondary">
            <ShieldCheck className="h-3.5 w-3.5 shrink-0 text-ok-text" />
            <span className="min-w-0 flex-1 truncate">
              <span className="font-mono text-ink">{update.asset_name}</span>
              {update.asset_size_bytes ? ` (${formatBytes(update.asset_size_bytes)})` : ""}
              {" — verified via HTTPS & SHA-256 before launch"}
            </span>
          </div>
        ) : (
          <div className="flex items-center gap-2 rounded-lg border border-line bg-surface-subtle px-3 py-2 text-[11px] text-ink-secondary">
            <ExternalLink className="h-3.5 w-3.5 shrink-0 text-accent-text" />
            <span>
              No direct installer package was found for this platform. Clicking{" "}
              <strong className="font-medium text-ink">Update Now</strong> opens the official
              GitHub Release page.
            </span>
          </div>
        )}

        {/* Live Progress */}
        {isBusy && (
          <div className="space-y-2 rounded-lg border border-line bg-surface-subtle p-3">
            <div className="flex items-center justify-between gap-2 text-xs">
              <span className="flex min-w-0 items-center gap-2 text-ink">
                <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin text-accent-text" />
                <span className="truncate">
                  {progress?.message || "Preparing update..."}
                </span>
              </span>
              {progress && progress.status === "downloading" && (
                <span className="shrink-0 font-mono text-[11px] text-ink-muted">
                  {progress.percent > 0 ? `${progress.percent.toFixed(0)}%` : ""}
                  {progress.speed_bps > 0 ? ` · ${formatSpeed(progress.speed_bps)}` : ""}
                </span>
              )}
            </div>

            <div className="h-1.5 w-full overflow-hidden rounded-full bg-line">
              <div
                className="h-full rounded-full bg-accent transition-all duration-150"
                style={{
                  width: `${Math.min(100, Math.max(progress ? 4 : 8, progress?.percent ?? 8))}%`,
                }}
              />
            </div>

            {progress && progress.downloaded_bytes > 0 && (
              <p className="font-mono text-[10px] text-ink-muted">
                {formatBytes(progress.downloaded_bytes)}
                {progress.total_bytes ? ` / ${formatBytes(progress.total_bytes)}` : ""}
              </p>
            )}
          </div>
        )}

        {/* Error banner */}
        {error && (
          <div className="flex items-start gap-2.5 rounded-lg border border-danger-border bg-danger-soft p-3 text-xs text-danger-text">
            <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />
            <div className="min-w-0 flex-1 space-y-1.5">
              <p className="leading-snug break-words">{error}</p>
              <button
                type="button"
                onClick={() => void handleOpenReleasePage()}
                className="inline-flex items-center gap-1 font-medium underline underline-offset-2 hover:opacity-80"
              >
                <span>Download manually from GitHub Releases</span>
                <ExternalLink className="h-3 w-3" />
              </button>
            </div>
          </div>
        )}

        {/* Footer Actions */}
        <div className="flex items-center justify-between gap-2 pt-1">
          <button
            type="button"
            onClick={() => void handleOpenReleasePage()}
            disabled={exiting}
            className="inline-flex items-center gap-1.5 rounded-lg px-2 py-1.5 text-xs font-medium text-ink-muted transition hover:bg-surface-hover hover:text-ink disabled:opacity-40"
          >
            <ExternalLink className="h-3.5 w-3.5" />
            <span>View on GitHub</span>
          </button>

          <div className="flex items-center gap-2">
            {installing && !exiting ? (
              <button
                type="button"
                onClick={() => void handleCancelDownload()}
                disabled={cancelling}
                className="rounded-lg border border-line-strong bg-surface-subtle px-3.5 py-1.5 text-xs font-medium text-ink-secondary transition hover:bg-surface-hover hover:text-ink disabled:opacity-50"
              >
                {cancelling ? "Cancelling..." : "Cancel Download"}
              </button>
            ) : (
              <>
                <button
                  type="button"
                  onClick={onLater}
                  disabled={exiting}
                  className="rounded-lg border border-line-strong bg-surface-subtle px-3.5 py-1.5 text-xs font-medium text-ink-secondary transition hover:bg-surface-hover hover:text-ink disabled:opacity-40"
                >
                  Later
                </button>
                <button
                  type="button"
                  onClick={() => void handleUpdateNow()}
                  disabled={exiting}
                  className="inline-flex items-center gap-1.5 rounded-lg bg-accent px-4 py-1.5 text-xs font-medium text-accent-fg shadow-[inset_0_1px_0_rgba(255,255,255,0.14)] transition hover:bg-accent-hover disabled:opacity-50"
                >
                  {update.can_auto_install ? (
                    <Download className="h-3.5 w-3.5" />
                  ) : (
                    <ExternalLink className="h-3.5 w-3.5" />
                  )}
                  <span>{error ? "Retry Update" : "Update Now"}</span>
                </button>
              </>
            )}
          </div>
        </div>
      </div>
    </div>,
    document.body,
  );
}
