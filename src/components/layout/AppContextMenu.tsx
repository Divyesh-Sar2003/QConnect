import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { ArrowLeft, RotateCw } from "lucide-react";
import { clsx } from "clsx";
import { MENU_ITEMS, MENU_LABELS, canGoBack, menuPosition, nextEnabled } from "../../lib/contextMenu";
import type { MenuItem } from "../../lib/contextMenu";
import { refreshApp } from "../../lib/refresh";

const ICONS = { back: ArrowLeft, refresh: RotateCw } as const;

interface OpenAt {
  x: number;
  y: number;
  /** What had the focus, to give it back when the menu closes. */
  from: HTMLElement | null;
}

/**
 * The application's right-click menu (enhancement F1): Back and Refresh.
 *
 * Mounted once, above everything. It cancels the WebView's own menu on every screen,
 * including text boxes and images, and shows these two entries instead. The
 * exceptions are a message in a conversation and a row of the chat list, which open
 * their own menus (`MessageMenu`, `PopupMenu`; round H) and keep this one closed:
 * they prevent the event's default, which is how this menu knows. The menu key
 * and Shift+F10 open it too. Left clicks, typing and keyboard shortcuts are not
 * touched: the only event handled while the menu is closed is `contextmenu`.
 *
 * `ready` is false while the startup screen is shown: there is no screen to go back
 * to and no core to ask yet, so both entries are disabled there.
 */
export function AppContextMenu({ ready }: { ready: boolean }) {
  const [at, setAt] = useState<OpenAt | null>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);
  const [focused, setFocused] = useState(-1);
  const [note, setNote] = useState<string | null>(null);
  const menu = useRef<HTMLDivElement>(null);
  const noteTimer = useRef<number | undefined>(undefined);

  const enabled: Record<MenuItem, boolean> = {
    back: ready && at != null && canGoBack(window.history.state),
    refresh: ready,
  };
  const enabledList = MENU_ITEMS.map((i) => enabled[i]);

  const close = useCallback((restoreFocus: boolean) => {
    setAt((cur) => {
      if (cur && restoreFocus && cur.from?.isConnected) cur.from.focus({ preventScroll: true });
      return null;
    });
    setPos(null);
    setFocused(-1);
  }, []);

  // Replace the WebView's menu everywhere.
  useEffect(() => {
    const onContext = (e: MouseEvent) => {
      // A message or a chat row has its own menu and has taken this right click for
      // it: the two menus are never shown together.
      if (e.defaultPrevented) return;
      e.preventDefault();
      const from = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      let { clientX: x, clientY: y } = e;
      // Opened from the keyboard: there is no pointer position, use the focused element.
      if (e.button !== 2 && x === 0 && y === 0 && from) {
        const r = from.getBoundingClientRect();
        x = r.left + Math.min(r.width / 2, 24);
        y = r.top + Math.min(r.height, 24);
      }
      setPos(null);
      setFocused(-1);
      setAt({ x, y, from });
    };
    window.addEventListener("contextmenu", onContext);
    return () => window.removeEventListener("contextmenu", onContext);
  }, []);

  // Place it once its size is known, and move the focus into it.
  useLayoutEffect(() => {
    if (!at || !menu.current) return;
    const r = menu.current.getBoundingClientRect();
    setPos(
      menuPosition(at.x, at.y, { width: r.width, height: r.height }, { width: window.innerWidth, height: window.innerHeight }),
    );
    const first = nextEnabled(-1, 1, enabledList);
    setFocused(first ?? -1);
    if (first == null) menu.current.focus({ preventScroll: true });
    // Only when the menu opens at a new place.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [at]);

  useEffect(() => {
    if (focused < 0) return;
    menu.current?.querySelectorAll<HTMLButtonElement>("[role=menuitem]")[focused]?.focus({ preventScroll: true });
  }, [focused]);

  // Anything that makes the position meaningless closes it.
  useEffect(() => {
    if (!at) return;
    const away = (e: Event) => {
      if (!menu.current?.contains(e.target as Node)) close(false);
    };
    const gone = () => close(false);
    window.addEventListener("pointerdown", away, true);
    window.addEventListener("wheel", away, true);
    window.addEventListener("resize", gone);
    window.addEventListener("blur", gone);
    window.addEventListener("hashchange", gone);
    return () => {
      window.removeEventListener("pointerdown", away, true);
      window.removeEventListener("wheel", away, true);
      window.removeEventListener("resize", gone);
      window.removeEventListener("blur", gone);
      window.removeEventListener("hashchange", gone);
    };
  }, [at, close]);

  useEffect(() => () => window.clearTimeout(noteTimer.current), []);

  const say = (text: string) => {
    setNote(text);
    window.clearTimeout(noteTimer.current);
    noteTimer.current = window.setTimeout(() => setNote(null), 1800);
  };

  const run = (item: MenuItem) => {
    if (!enabled[item]) return;
    if (item === "back") {
      close(false);
      // The router follows the history; it was checked that an earlier entry of ours exists.
      window.history.back();
    } else {
      close(true);
      say("Refreshing…");
      void refreshApp().then(() => say("Refreshed"));
    }
  };

  const onKey = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      close(true);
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
      close(true);
    }
  };

  return (
    <>
      {at && (
        <div
          ref={menu}
          role="menu"
          aria-label="Application menu"
          data-testid="app-context-menu"
          tabIndex={-1}
          onKeyDown={onKey}
          // A right click on the menu itself must not move it.
          onContextMenu={(e) => {
            e.preventDefault();
            e.stopPropagation();
          }}
          style={{ left: pos?.left ?? 0, top: pos?.top ?? 0, visibility: pos ? "visible" : "hidden" }}
          className="fixed z-[1000] min-w-[168px] rounded-xl p-1 border border-[var(--border-strong)] shadow-[var(--shadow)] outline-none select-none"
        >
          {/* Solid, so that what is underneath never shows through the two entries. */}
          <div className="absolute inset-0 -z-10 rounded-xl" style={{ background: "var(--surface-solid)" }} />
          {MENU_ITEMS.map((item, i) => {
            const Icon = ICONS[item];
            return (
              <button
                key={item}
                type="button"
                role="menuitem"
                aria-disabled={!enabled[item]}
                tabIndex={focused === i ? 0 : -1}
                onClick={() => run(item)}
                onMouseEnter={() => enabled[item] && setFocused(i)}
                className={clsx(
                  "w-full h-9 px-3 flex items-center gap-2.5 rounded-lg text-[13px] text-left outline-none",
                  enabled[item]
                    ? "text-[var(--text)] hover:bg-brand-500/10 focus:bg-brand-500/10"
                    : "text-[var(--text-faint)] cursor-default",
                )}
              >
                <Icon size={15} strokeWidth={1.9} />
                {MENU_LABELS[item]}
              </button>
            );
          })}
        </div>
      )}
      <div
        role="status"
        aria-live="polite"
        data-testid="refresh-note"
        className={clsx(
          "fixed left-1/2 -translate-x-1/2 bottom-12 z-[999] pointer-events-none rounded-full px-3.5 py-1.5 text-[12.5px] border border-[var(--border-strong)] shadow-[var(--shadow)] transition-opacity duration-200",
          note ? "opacity-100" : "opacity-0",
        )}
        style={{ background: "var(--surface-solid)" }}
      >
        {note ?? ""}
      </div>
    </>
  );
}
