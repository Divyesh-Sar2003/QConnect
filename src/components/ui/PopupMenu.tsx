import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { ReactNode } from "react";
import { createPortal } from "react-dom";
import { clsx } from "clsx";
import { menuPosition, nextEnabled } from "../../lib/contextMenu";

export interface PopupMenuEntry {
  id: string;
  label: string;
  icon?: ReactNode;
  /** Shown apart from the others, in the colour of a deletion. */
  danger?: boolean;
  /** Absent: it can be used. */
  enabled?: boolean;
  /** Why it cannot be used, as its tooltip. */
  reason?: string | null;
}

/**
 * A menu at a place in the window (round H, stage 7), built the way the menu of a
 * message is (`MessageMenu`, stage 4) so that the two behave alike: it is placed
 * wholly inside the window, a pointer press or a scroll outside it closes it, as do
 * a resize, the window losing focus and a change of screen. Escape closes it and
 * gives the focus back, the arrow keys, Home and End move, Enter and Space
 * activate.
 *
 * It takes the place of the application's Back / Refresh menu where it is opened:
 * whoever opens it stops that right click from reaching the application menu, and
 * a press outside closes whichever of the two is open, so they are never open
 * together.
 */
export function PopupMenu({
  at,
  entries,
  label,
  testId,
  onPick,
  onClose,
}: {
  /** Where it was asked for, in window coordinates. */
  at: { x: number; y: number };
  entries: PopupMenuEntry[];
  /** What a screen reader calls the menu. */
  label: string;
  testId?: string;
  onPick: (id: string) => void;
  onClose: () => void;
}) {
  const menu = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);
  const [focused, setFocused] = useState(-1);
  // What had the focus, to give it back when the menu is closed from the keyboard.
  const from = useRef<HTMLElement | null>(document.activeElement instanceof HTMLElement ? document.activeElement : null);
  const enabledList = entries.map((e) => e.enabled !== false);

  useLayoutEffect(() => {
    if (!menu.current) return;
    const r = menu.current.getBoundingClientRect();
    setPos(
      menuPosition(at.x, at.y, { width: r.width, height: r.height }, { width: window.innerWidth, height: window.innerHeight }),
    );
    const first = nextEnabled(-1, 1, enabledList);
    setFocused(first ?? -1);
    if (first == null) menu.current.focus({ preventScroll: true });
    // Only when it opens at a new place.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [at.x, at.y]);

  useEffect(() => {
    if (focused < 0) return;
    menu.current?.querySelectorAll<HTMLButtonElement>("[role=menuitem]")[focused]?.focus({ preventScroll: true });
  }, [focused]);

  // Anything that makes the position meaningless closes it.
  useEffect(() => {
    const away = (e: Event) => {
      if (menu.current?.contains(e.target as Node)) return;
      // The button that opens a menu closes or moves it itself: closing here too
      // would have its click open the menu again.
      if (e.type === "pointerdown" && e.target instanceof Element && e.target.closest("[data-popup-toggle]")) return;
      onClose();
    };
    window.addEventListener("pointerdown", away, true);
    window.addEventListener("wheel", away, true);
    window.addEventListener("resize", onClose);
    window.addEventListener("blur", onClose);
    window.addEventListener("hashchange", onClose);
    return () => {
      window.removeEventListener("pointerdown", away, true);
      window.removeEventListener("wheel", away, true);
      window.removeEventListener("resize", onClose);
      window.removeEventListener("blur", onClose);
      window.removeEventListener("hashchange", onClose);
    };
  }, [onClose]);

  const closeToFocus = () => {
    onClose();
    if (from.current?.isConnected) from.current.focus({ preventScroll: true });
  };

  const onKey = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      // Not the conversation behind it as well.
      e.stopPropagation();
      e.nativeEvent.stopImmediatePropagation();
      closeToFocus();
    } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const next = nextEnabled(focused, e.key === "ArrowDown" ? 1 : -1, enabledList);
      if (next != null) setFocused(next);
    } else if (e.key === "Home" || e.key === "End") {
      e.preventDefault();
      const next = nextEnabled(e.key === "Home" ? -1 : 0, e.key === "Home" ? 1 : -1, enabledList);
      if (next != null) setFocused(next);
    } else if (e.key === "Tab") {
      e.preventDefault();
      closeToFocus();
    }
  };

  // Outside the panes: they blur what is behind them, which would make a fixed
  // position relative to the pane instead of the window.
  return createPortal(
    <div
      ref={menu}
      role="menu"
      aria-label={label}
      data-testid={testId}
      tabIndex={-1}
      onKeyDown={onKey}
      // A right click on the menu itself neither moves it nor opens the other one.
      onContextMenu={(e) => {
        e.preventDefault();
        e.stopPropagation();
      }}
      style={{ left: pos?.left ?? 0, top: pos?.top ?? 0, visibility: pos ? "visible" : "hidden" }}
      className="fixed z-[1000] min-w-[200px] rounded-xl p-1 border border-[var(--border-strong)] shadow-[var(--shadow)] outline-none select-none"
    >
      <div className="absolute inset-0 -z-10 rounded-xl" style={{ background: "var(--surface-solid)" }} />
      {entries.map((entry, i) => {
        const enabled = entry.enabled !== false;
        return (
          <button
            key={entry.id}
            type="button"
            role="menuitem"
            aria-disabled={!enabled}
            title={entry.reason ?? undefined}
            tabIndex={focused === i ? 0 : -1}
            onClick={() => enabled && onPick(entry.id)}
            onMouseEnter={() => enabled && setFocused(i)}
            className={clsx(
              "w-full h-9 px-3 flex items-center gap-2.5 rounded-lg text-[13px] text-left outline-none",
              !enabled
                ? "text-[var(--text-faint)] cursor-default"
                : entry.danger
                  ? "text-danger hover:bg-danger/10 focus:bg-danger/10"
                  : "text-[var(--text)] hover:bg-brand-500/10 focus:bg-brand-500/10",
              // Deleting is set apart from the rest.
              entry.danger && i > 0 && "mt-1",
            )}
          >
            {entry.icon}
            {entry.label}
          </button>
        );
      })}
    </div>,
    document.body,
  );
}
