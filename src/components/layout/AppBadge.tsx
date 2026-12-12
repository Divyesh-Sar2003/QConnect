import { useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import logo from "../../assets/qc-logo.png";
import { totalUnread, useChatStore } from "../../stores/chat";
import { unreadBroadcasts, useBroadcastStore } from "../../stores/broadcasts";
import { badgeTooltip, badgeTotal, overlayText } from "../../lib/appBadge";
import { APP_TITLE } from "../../lib/flavor";
import { isTauri } from "../../lib/ipc";

/** A PNG of what `draw` paints on a square canvas, as bytes for the shell. */
async function png(size: number, draw: (ctx: CanvasRenderingContext2D) => void): Promise<number[] | null> {
  const canvas = document.createElement("canvas");
  canvas.width = size;
  canvas.height = size;
  const ctx = canvas.getContext("2d");
  if (!ctx) return null;
  draw(ctx);
  const blob = await new Promise<Blob | null>((res) => canvas.toBlob(res, "image/png"));
  if (!blob) return null;
  return Array.from(new Uint8Array(await blob.arrayBuffer()));
}

/** A red circle with the count in it. */
function circle(ctx: CanvasRenderingContext2D, cx: number, cy: number, r: number, text: string) {
  ctx.beginPath();
  ctx.arc(cx, cy, r, 0, Math.PI * 2);
  ctx.fillStyle = "#e5484d";
  ctx.fill();
  ctx.fillStyle = "#ffffff";
  ctx.font = `700 ${Math.round(r * (text.length > 1 ? 1.05 : 1.35))}px "Segoe UI", system-ui, sans-serif`;
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  ctx.fillText(text, cx, cy + r * 0.06);
}

let logoImage: Promise<HTMLImageElement> | null = null;
function loadLogo(): Promise<HTMLImageElement> {
  logoImage ??= new Promise((res, rej) => {
    const img = new Image();
    img.onload = () => res(img);
    img.onerror = rej;
    img.src = logo;
  });
  return logoImage;
}

/**
 * Keeps the unread count on the application's icon: the red number on the task bar
 * button (the dock on macOS, the launcher on Linux) and on the tray icon, so that
 * unread messages are seen without opening the window. Nothing while nothing is
 * unread. The pictures are drawn here and handed to the shell (`app_badge`).
 */
export function AppBadge() {
  const chats = useChatStore((s) => totalUnread(s.conversations));
  const broadcasts = useBroadcastStore((s) => unreadBroadcasts(s.broadcasts));
  const total = badgeTotal(chats, broadcasts);

  useEffect(() => {
    if (!isTauri()) return;
    let cancelled = false;
    // A burst of arriving messages is one update.
    const t = setTimeout(() => {
      void (async () => {
        const text = overlayText(total);
        let taskbar: number[] | null = null;
        let tray: number[] | null = null;
        if (text) {
          taskbar = await png(32, (ctx) => circle(ctx, 16, 16, 15, text));
          try {
            const img = await loadLogo();
            tray = await png(64, (ctx) => {
              ctx.drawImage(img, 0, 0, 64, 64);
              // A ring of nothing around the circle keeps it apart from the logo.
              ctx.globalCompositeOperation = "destination-out";
              ctx.beginPath();
              ctx.arc(45, 19, 21, 0, Math.PI * 2);
              ctx.fill();
              ctx.globalCompositeOperation = "source-over";
              circle(ctx, 45, 19, 18, text);
            });
          } catch {
            tray = null;
          }
        }
        if (cancelled) return;
        await invoke("app_badge", { count: total, taskbar, tray, tooltip: badgeTooltip(APP_TITLE, total) }).catch(
          () => undefined,
        );
      })();
    }, 250);
    return () => {
      cancelled = true;
      clearTimeout(t);
    };
  }, [total]);

  return null;
}
