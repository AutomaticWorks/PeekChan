import React from "react";
import ReactDOM from "react-dom/client";
import "./dashboard.css";
import { App } from "./App";
import { ErrorBoundary } from "../shared/ErrorBoundary";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <ErrorBoundary variant="dashboard">
      <App />
    </ErrorBoundary>
  </React.StrictMode>,
);
