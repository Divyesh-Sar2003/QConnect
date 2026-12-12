import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { clsx } from "clsx";
import { Bookmark, BookmarkMinus, ClipboardCopy, Copy, CornerUpLeft, Forward, MailOpen, Pencil, Trash2 } from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { menuPosition, nextEnabled } from "../../lib/contextMenu";
import type { MessageMenuEntry, MessageMenuItem } from "../../lib/messageMenu";

const ICONS: Record<MessageMenuItem, LucideIcon> = {
  reply: CornerUpLeft,
  forward: Forward,
  edit: Pencil,
  unread: MailOpen,
  save: Bookmark,
  copy_message: ClipboardCopy,
  copy_text: Copy,
  delete: Trash2,
};

/**
 * The menu of one message (round H, stage 4): opened by a right click on the
 * message or by its "More" button. It takes the place of the application's Back /
 * Refresh menu there; the two are never open together (a pointer press outside
 * closes whichever is open, and the message stops its right click from reaching the
 * application menu).
 *
 * Escape closes it, the arrow keys, Home and End move, Enter and Space activate. An
 * entry that cannot be used stays in its place, greyed, and says why as its tooltip.
 */
export function MessageMenu({
  at,
  entries,
  saved,
  onPick,
  onClose,
}: {
  /** Where it was asked for, in window coordinates. */
  at: { x: number; y: number };
  entries: MessageMenuEntry[];
  /** The message is in Saved Messages: the entry then takes it out. */
  saved: boolean;
  onPick: (item: MessageMenuItem) => void;
  onClose: () => void;
}) {
  const menu = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);
  const [focused, setFocused] = useState(-1);
  // What had the focus, to give it back when the menu is closed from the keyboard.
  const from = useRef<HTMLElement | null>(document.activeElement instanceof HTMLElement ? document.activeElement : null);
  const enabledList = entries.map((e) => e.enabled);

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
      if (!menu.current?.contains(e.target as Node)) onClose();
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
      aria-label="Message menu"
      data-testid="message-menu"
      tabIndex={-1}
      onKeyDown={onKey}
      // A right click on the menu itself neither moves it nor opens the other one.
      onContextMenu={(e) => {
        e.preventDefault();
        e.stopPropagation();
      }}
      style={{ left: pos?.left ?? 0, top: pos?.top ?? 0, visibility: pos ? "visible" : "hidden" }}
      className="fixed z-[1000] min-w-[232px] rounded-xl p-1 border border-[var(--border-strong)] shadow-[var(--shadow)] outline-none select-none"
    >
      <div className="absolute inset-0 -z-10 rounded-xl" style={{ background: "var(--surface-solid)" }} />
      {entries.map((entry, i) => {
        const Icon = entry.id === "save" && saved ? BookmarkMinus : ICONS[entry.id];
        return (
          <button
            key={entry.id}
            type="button"
            role="menuitem"
            aria-disabled={!entry.enabled}
            title={entry.reason ?? undefined}
            tabIndex={focused === i ? 0 : -1}
            onClick={() => entry.enabled && onPick(entry.id)}
            onMouseEnter={() => entry.enabled && setFocused(i)}
            className={clsx(
              "w-full h-9 px-3 flex items-center gap-2.5 rounded-lg text-[13px] text-left outline-none",
              !entry.enabled
                ? "text-[var(--text-faint)] cursor-default"
                : entry.id === "delete"
                  ? "text-danger hover:bg-danger/10 focus:bg-danger/10"
                  : "text-[var(--text)] hover:bg-brand-500/10 focus:bg-brand-500/10",
              // Deleting is set apart from the rest.
              entry.id === "delete" && "mt-1",
            )}
          >
            <Icon size={15} strokeWidth={1.9} />
            {entry.label}
          </button>
        );
      })}
    </div>,
    document.body,
  );
}
