import React from "react";
import ReactDOM from "react-dom/client";
import { getCurrentWindow } from "@tauri-apps/api/window";
import App from "./App";
import { isTauri } from "./lib/ipc";
import { ToastApp } from "./toast/ToastApp";
import "./index.css";

// One bundle, two windows: the application, and the notification popup
// (`src-tauri/src/toast.rs`), which shows its cards and nothing of the application.
const isToast = isTauri() && getCurrentWindow().label === "toast";
if (isToast) document.documentElement.classList.add("toast-window");

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>{isToast ? <ToastApp /> : <App />}</React.StrictMode>,
);
