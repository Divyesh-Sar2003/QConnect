import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { clsx } from "clsx";
import { AtSign, File as FileIcon, Megaphone, MessageSquare, Hash, Reply, SmilePlus, Users, X } from "lucide-react";
import type { LucideIcon } from "lucide-react";
import type { NotificationContent } from "../lib/types";
import "./toast.css";

const SHOW_EVENT = "toast://show";
/** How long a card stays when nobody touches it. */
const STAY_MS = 6500;
/** Length of the slide out; the same number is in toast.css. */
const LEAVE_MS = 240;
/** More than this at once and the oldest makes room. */
const MAX_CARDS = 3;

interface Card extends NotificationContent {
  id: number;
  leaving: boolean;
}

const LOOK: Record<string, { icon: LucideIcon; tone: string }> = {
  direct: { icon: MessageSquare, tone: "toast-tone-direct" },
  group: { icon: Users, tone: "toast-tone-group" },
  channel: { icon: Hash, tone: "toast-tone-channel" },
  broadcast: { icon: Megaphone, tone: "toast-tone-broadcast" },
  mention: { icon: AtSign, tone: "toast-tone-mention" },
  reply: { icon: Reply, tone: "toast-tone-mention" },
  reaction: { icon: SmilePlus, tone: "toast-tone-reaction" },
  file: { icon: FileIcon, tone: "toast-tone-file" },
};

/**
 * The page of the notification popup window (`src-tauri/src/toast.rs`).
 *
 * It shows what the shell hands it and nothing else: it asks the core for nothing,
 * so it holds no conversation data beyond the cards on it. A card slides in from
 * the bottom, stays a few seconds (longer while the pointer is on it) and slides
 * out. A click opens the conversation in the main window.
 */
export function ToastApp() {
  const [cards, setCards] = useState<Card[]>([]);
  const root = useRef<HTMLDivElement>(null);
  const nextId = useRef(1);
  const timers = useRef(new Map<number, ReturnType<typeof setTimeout>>());

  const remove = useCallback((id: number) => {
    const t = timers.current.get(id);
    if (t) clearTimeout(t);
    timers.current.delete(id);
    setCards((list) => list.map((c) => (c.id === id ? { ...c, leaving: true } : c)));
    setTimeout(() => setCards((list) => list.filter((c) => c.id !== id)), LEAVE_MS);
  }, []);

  const arm = useCallback(
    (id: number) => {
      const old = timers.current.get(id);
      if (old) clearTimeout(old);
      timers.current.set(
        id,
        setTimeout(() => remove(id), STAY_MS),
      );
    },
    [remove],
  );

  const hold = (id: number) => {
    const t = timers.current.get(id);
    if (t) clearTimeout(t);
    timers.current.delete(id);
  };

  useEffect(() => {
    const unlisten = listen<NotificationContent>(SHOW_EVENT, ({ payload }) => {
      const id = nextId.current++;
      setCards((list) => {
        const kept = list.filter((c) => !c.leaving);
        // Room for the new one: the oldest go.
        for (const gone of kept.slice(0, Math.max(0, kept.length - (MAX_CARDS - 1)))) {
          const t = timers.current.get(gone.id);
          if (t) clearTimeout(t);
          timers.current.delete(gone.id);
        }
        return [...kept.slice(-(MAX_CARDS - 1)), { ...payload, id, leaving: false }];
      });
      arm(id);
    });
    // Only now is anything listening: the shell hands over what came before.
    void unlisten.then(() => invoke("toast_ready"));
    return () => {
      void unlisten.then((f) => f());
    };
  }, [arm]);

  // The window is as tall as its cards, and hidden without any.
  useLayoutEffect(() => {
    const height = cards.length === 0 ? 0 : (root.current?.offsetHeight ?? 0);
    void invoke("toast_layout", { height });
  }, [cards]);

  const open = (c: Card) => {
    void invoke("notification_open", {
      conversationId: c.conversation_id,
      messageId: c.message_id,
      source: c.source,
    });
    remove(c.id);
  };

  return (
    <div ref={root} className="toast-stack" data-testid="toast-stack">
      {cards.map((c) => {
        const look = LOOK[c.category] ?? LOOK.direct;
        const Icon = look.icon;
        return (
          <div
            key={c.id}
            role="alert"
            data-testid="toast-card"
            data-category={c.category}
            className={clsx("toast-card", c.leaving && "toast-leaving")}
            onMouseEnter={() => hold(c.id)}
            onMouseLeave={() => !c.leaving && arm(c.id)}
            onClick={() => open(c)}
          >
            <span className={clsx("toast-icon", look.tone)} aria-hidden>
              <Icon size={17} strokeWidth={2} />
            </span>
            <span className="toast-text">
              <span className="toast-meta">
                <span className={clsx("toast-category", look.tone)}>{c.category_label}</span>
                {c.place && <span className="toast-place">{c.place}</span>}
              </span>
              <span className="toast-sender">{c.category === "reaction" ? c.title : c.sender}</span>
              {c.body && <span className="toast-body">{previewOf(c)}</span>}
            </span>
            <button
              type="button"
              className="toast-close"
              aria-label="Dismiss"
              onClick={(e) => {
                e.stopPropagation();
                remove(c.id);
              }}
            >
              <X size={14} />
            </button>
          </div>
        );
      })}
    </div>
  );
}

/** The preview without the "Sender: " the system notification needs and the card does not. */
function previewOf(c: NotificationContent): string {
  const prefix = `${c.sender}: `;
  return c.body.startsWith(prefix) ? c.body.slice(prefix.length) : c.body;
}
