import React from "react";
import ReactDOM from "react-dom/client";
import "./overlay.css";
import { OverlayApp } from "./OverlayApp";
import { ErrorBoundary } from "../shared/ErrorBoundary";
import { tauriClient } from "../shared/tauriClient";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <ErrorBoundary
      variant="overlay"
      onOpenSettings={() => {
        void tauriClient.exitOverlay().catch(() => {});
      }}
    >
      <OverlayApp />
    </ErrorBoundary>
  </React.StrictMode>,
);
