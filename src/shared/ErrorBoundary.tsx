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
          <div className="max-w-[300px] rounded-2xl border border-rose-400/40 bg-slate-950/95 p-3.5 text-xs text-slate-100 shadow-2xl backdrop-blur-xl">
            <div className="flex items-center gap-2 font-semibold text-rose-300">
              <AlertTriangle className="h-4 w-4 shrink-0" />
              <span>PeekChan Overlay Recovered</span>
            </div>
            <p className="mt-1.5 text-[11px] leading-relaxed text-slate-300">
              {this.state.message}
            </p>
            <div className="mt-3 flex items-center gap-2">
              <button
                type="button"
                onClick={this.handleReload}
                className="inline-flex flex-1 items-center justify-center gap-1.5 rounded-xl bg-sky-500/20 px-2.5 py-1.5 text-[11px] font-semibold text-sky-300 ring-1 ring-sky-400/35 hover:bg-sky-500/30"
              >
                <RotateCcw className="h-3 w-3" />
                <span>Reload</span>
              </button>
              {this.props.onOpenSettings && (
                <button
                  type="button"
                  onClick={this.props.onOpenSettings}
                  className="inline-flex flex-1 items-center justify-center gap-1.5 rounded-xl bg-slate-800 px-2.5 py-1.5 text-[11px] font-semibold text-slate-200 hover:bg-slate-700"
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
      <div className="flex h-full w-full items-center justify-center bg-slate-950 p-6 text-slate-100">
        <div className="w-full max-w-md rounded-3xl border border-rose-500/30 bg-slate-900/90 p-6 shadow-2xl">
          <div className="flex items-center gap-3 text-rose-400">
            <div className="flex h-10 w-10 items-center justify-center rounded-2xl bg-rose-500/15">
              <AlertTriangle className="h-5 w-5" />
            </div>
            <div>
              <h2 className="text-base font-bold text-slate-100">
                Something went wrong in PeekChan
              </h2>
              <p className="text-xs text-slate-400">
                Your configuration and character packs are safe.
              </p>
            </div>
          </div>
          <p className="mt-4 rounded-xl border border-slate-800 bg-slate-950/80 p-3 font-mono text-xs break-words text-rose-200">
            {this.state.message}
          </p>
          <div className="mt-5 flex justify-end">
            <button
              type="button"
              onClick={this.handleReload}
              className="inline-flex items-center gap-2 rounded-xl bg-sky-500 px-4 py-2 text-xs font-semibold text-white shadow-lg shadow-sky-500/20 hover:bg-sky-400"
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
