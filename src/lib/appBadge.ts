/**
 * The unread count on the application's icon: the red number on the task bar
 * button (Windows), the dock (macOS) or the launcher (Linux), and on the tray
 * icon. Kept free of the DOM so that it can be tested with `node --test`.
 */

/** What is written in the red circle: nothing for zero, "9+" beyond nine. */
export function overlayText(count: number | null | undefined): string | null {
  if (!count || !Number.isFinite(count) || count <= 0) return null;
  const n = Math.floor(count);
  return n > 9 ? "9+" : String(n);
}

/** The tray tooltip. */
export function badgeTooltip(appName: string, count: number): string {
  const n = Math.max(0, Math.floor(count || 0));
  if (n === 0) return appName;
  return `${appName} (${n} unread)`;
}

/**
 * What the icon counts: unread messages in conversations that are not muted, and
 * unread broadcasts. Never negative, never a fraction.
 */
export function badgeTotal(unreadChats: number, unreadBroadcasts: number): number {
  const clean = (v: number) => (Number.isFinite(v) && v > 0 ? Math.floor(v) : 0);
  return clean(unreadChats) + clean(unreadBroadcasts);
}
