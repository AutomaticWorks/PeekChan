import React from "react";
import { AlertTriangle, RotateCcw, Settings } from "lucide-react";

interface ErrorBoundaryProps {
  children: React.ReactNode;
  variant?: "dashboard" | "overlay";
  onOpenSettings?: () => void;
}

interface ErrorBoundaryState {
  hasError: boolean;
  message: string;
}

export class ErrorBoundary extends React.Component<
  ErrorBoundaryProps,
  ErrorBoundaryState
> {
  constructor(props: ErrorBoundaryProps) {
    super(props);
    this.state = { hasError: false, message: "" };
  }

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    return {
      hasError: true,
      message: error?.message || "An unexpected UI error occurred.",
    };
  }

  componentDidCatch(error: Error, info: React.ErrorInfo): void {
    console.error("[PeekChan ErrorBoundary]", error, info.componentStack);
  }

  private handleReload = () => {
    this.setState({ hasError: false, message: "" });
    window.location.reload();
  };

  render() {
    if (!this.state.hasError) {
      return this.props.children;
    }

    if (this.props.variant === "overlay") {
      return (
        <div className="flex h-full w-full items-end justify-end p-3">
          <div className="pc-overlay-card-strong max-w-[300px] rounded-xl p-3.5 text-xs text-ink">
            <div className="flex items-center gap-2 font-semibold text-danger-text">
              <AlertTriangle className="h-4 w-4 shrink-0" />
              <span>PeekChan Overlay Recovered</span>
            </div>
            <p className="mt-1.5 text-[11px] leading-relaxed text-ink-secondary">
              {this.state.message}
            </p>
            <div className="mt-3 flex items-center gap-2">
              <button
                type="button"
                onClick={this.handleReload}
                className="inline-flex flex-1 items-center justify-center gap-1.5 rounded-lg border border-accent-border bg-accent-soft px-2.5 py-1.5 text-[11px] font-medium text-accent-text transition hover:bg-accent hover:text-accent-fg"
              >
                <RotateCcw className="h-3 w-3" />
                <span>Reload</span>
              </button>
              {this.props.onOpenSettings && (
                <button
                  type="button"
                  onClick={this.props.onOpenSettings}
                  className="inline-flex flex-1 items-center justify-center gap-1.5 rounded-lg border border-line bg-surface-subtle px-2.5 py-1.5 text-[11px] font-medium text-ink-secondary transition hover:bg-surface-hover hover:text-ink"
                >
                  <Settings className="h-3 w-3" />
                  <span>Config</span>
                </button>
              )}
            </div>
          </div>
        </div>
      );
    }

    return (
      <div className="flex h-full w-full items-center justify-center bg-canvas p-6 text-ink">
        <div className="w-full max-w-md rounded-xl border border-line bg-surface p-6 shadow-sm">
          <div className="flex items-center gap-3">
            <div className="flex h-9 w-9 items-center justify-center rounded-lg border border-danger-border bg-danger-soft text-danger-text">
              <AlertTriangle className="h-4 w-4" />
            </div>
            <div>
              <h2 className="text-sm font-semibold text-ink">
                Something went wrong in PeekChan
              </h2>
              <p className="text-xs text-ink-secondary">
                Your configuration and character packs are safe.
              </p>
            </div>
          </div>
          <p className="mt-4 rounded-lg border border-line bg-surface-subtle p-3 font-mono text-xs break-words text-danger-text">
            {this.state.message}
          </p>
          <div className="mt-5 flex justify-end">
            <button
              type="button"
              onClick={this.handleReload}
              className="inline-flex items-center gap-2 rounded-lg bg-accent px-4 py-2 text-xs font-medium text-accent-fg transition hover:bg-accent-hover"
            >
              <RotateCcw className="h-3.5 w-3.5" />
              <span>Reload Dashboard</span>
            </button>
          </div>
        </div>
      </div>
    );
  }
}
