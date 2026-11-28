/** Pure helpers of the settings lock (module F2); the lock itself is in the Rust core. */
import type { SettingsLockStatus } from "./types";

/** The guarded screens may be shown. */
export function isOpen(s: SettingsLockStatus | null): boolean {
  return s != null && (!s.required || s.unlocked);
}

/** Seconds of the session left now, counted down from the last status. */
export function secondsLeft(s: SettingsLockStatus | null, receivedAt: number, now: number): number {
  if (!s || !s.unlocked) return 0;
  return Math.max(0, s.seconds_left - Math.floor((now - receivedAt) / 1000));
}

/** "4:07" */
export function formatLeft(secs: number): string {
  const m = Math.floor(secs / 60);
  const s = secs % 60;
  return `${m}:${s.toString().padStart(2, "0")}`;
}
