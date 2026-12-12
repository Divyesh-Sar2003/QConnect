import { listTimeKind } from "./chatList.ts";

export function formatUptime(secs: number): string {
  if (secs < 60) return `${secs}s`;
  const m = Math.floor(secs / 60);
  if (m < 60) return `${m}m`;
  const h = Math.floor(m / 60);
  if (h < 24) return `${h}h ${m % 60}m`;
  const d = Math.floor(h / 24);
  return `${d}d ${h % 24}h`;
}

export function plural(n: number, one: string, many = `${one}s`): string {
  return `${n} ${n === 1 ? one : many}`;
}

export function cidrFromIp(ip: string | null, prefix: number | null): string {
  if (!ip || prefix == null) return "";
  return `${ip}/${prefix}`;
}

/** "just now", "12 s ago", "3 min ago", "2 h ago", or a date for older times. */
export function timeAgo(ms: number, now = Date.now()): string {
  if (!ms) return "never";
  const s = Math.max(0, Math.floor((now - ms) / 1000));
  if (s < 5) return "just now";
  if (s < 60) return `${s} s ago`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m} min ago`;
  const h = Math.floor(m / 60);
  if (h < 24) return `${h} h ago`;
  return new Date(ms).toLocaleString();
}

/** "14:05" */
export function formatTime(ms: number): string {
  return new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

function sameDay(a: Date, b: Date): boolean {
  return a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();
}

/** "Today", "Yesterday", or a full date: the separator between days in a chat. */
export function formatDay(ms: number, now = Date.now()): string {
  const d = new Date(ms);
  const today = new Date(now);
  if (sameDay(d, today)) return "Today";
  if (sameDay(d, new Date(now - 86_400_000))) return "Yesterday";
  return d.toLocaleDateString([], { weekday: "long", day: "numeric", month: "long", year: "numeric" });
}

/**
 * Time for today, the weekday for the six days before, otherwise a short date (with
 * the year when it is another year): the list's right column. Which of them is
 * decided by `listTimeKind`.
 */
export function formatListTime(ms: number | null, now = Date.now()): string {
  const kind = listTimeKind(ms, now);
  if (kind === "none" || !ms) return "";
  const d = new Date(ms);
  if (kind === "time") return formatTime(ms);
  if (kind === "weekday") return d.toLocaleDateString([], { weekday: "short" });
  if (kind === "date") return d.toLocaleDateString([], { day: "numeric", month: "short" });
  return d.toLocaleDateString([], { day: "numeric", month: "short", year: "2-digit" });
}

export function dayKey(ms: number): string {
  const d = new Date(ms);
  return `${d.getFullYear()}-${d.getMonth()}-${d.getDate()}`;
}

export function initials(name: string): string {
  const parts = name.trim().split(/\s+/).filter(Boolean);
  if (!parts.length) return "?";
  const first = [...parts[0]][0] ?? "";
  const last = parts.length > 1 ? ([...parts[parts.length - 1]][0] ?? "") : "";
  return (first + last).toUpperCase();
}

/** "812 B", "1.4 MB", "2.1 GB" */
export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v >= 100 ? v.toFixed(0) : v.toFixed(1)} ${units[i]}`;
}

export function formatClock(ms: number): string {
  if (!ms) return "—";
  return new Date(ms).toLocaleTimeString();
}

/**
 * Shown where a message names someone the directory no longer lists. The employee ID
 * is never shown outside Administration (module F3), so it cannot stand in.
 */
export const UNKNOWN_EMPLOYEE = "Former employee";
