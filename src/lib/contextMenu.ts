/**
 * Pure helpers of the application's right-click menu (enhancement F1). Kept free of
 * the DOM so that they can be tested with `node --test`.
 */

/** The two entries, in the order they are shown. There are no others. */
export const MENU_ITEMS = ["back", "refresh"] as const;
export type MenuItem = (typeof MENU_ITEMS)[number];

export const MENU_LABELS: Record<MenuItem, string> = { back: "Back", refresh: "Refresh" };

/**
 * Whether the application has an earlier screen to go back to.
 *
 * The router numbers its own history entries (`idx`, from 0) in `history.state`.
 * Anything else — no state, a foreign state, the first entry — means there is no
 * earlier screen of ours, and Back must not leave the application.
 */
export function canGoBack(historyState: unknown): boolean {
  if (typeof historyState !== "object" || historyState === null) return false;
  const idx = (historyState as { idx?: unknown }).idx;
  return typeof idx === "number" && Number.isFinite(idx) && idx > 0;
}

export interface Size {
  width: number;
  height: number;
}

/**
 * Top-left corner for a menu opened at (x, y): at the pointer when it fits, otherwise
 * moved left / up so that it stays wholly inside the window with a small margin.
 */
export function menuPosition(x: number, y: number, menu: Size, viewport: Size, margin = 6): { left: number; top: number } {
  const maxLeft = Math.max(margin, viewport.width - menu.width - margin);
  const maxTop = Math.max(margin, viewport.height - menu.height - margin);
  return {
    left: Math.min(Math.max(margin, x), maxLeft),
    top: Math.min(Math.max(margin, y), maxTop),
  };
}

/** Next entry for the arrow keys, skipping disabled ones; `null` if none is enabled. */
export function nextEnabled(current: number, step: 1 | -1, enabled: boolean[]): number | null {
  const n = enabled.length;
  for (let i = 1; i <= n; i++) {
    const at = (((current + step * i) % n) + n) % n;
    if (enabled[at]) return at;
  }
  return null;
}
