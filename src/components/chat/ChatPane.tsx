import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ArrowDown, BellOff, BellRing, Pin, PinOff } from "lucide-react";
import { api, errorMessage } from "../../lib/ipc";
import { dayKey, formatDay } from "../../lib/format";
import type { ConversationView, MessageRow } from "../../lib/types";
import { PRESENCE_LABEL, employeePresence, useChatStore } from "../../stores/chat";
import { useIdentityStore } from "../../stores/identity";
import { Button } from "../ui";
import { Avatar } from "./Avatar";
import { Composer } from "./Composer";
import { MessageBubble, type BubbleActions } from "./MessageBubble";

/** Messages of one sender closer together than this are drawn as a group. */
const GROUP_GAP_MS = 5 * 60_000;
const NEAR_BOTTOM_PX = 120;
const EMPTY: MessageRow[] = [];

export function ChatPane({ conversation }: { conversation: ConversationView }) {
  const id = conversation.conversation_id;
  const me = useIdentityStore((s) => s.status?.employee_id ?? "");
  const peers = useIdentityStore((s) => s.peers);
  const employees = useIdentityStore((s) => s.directory?.employees);
  const messages = useChatStore((s) => s.messages[id]) ?? EMPTY;
  const hasMore = useChatStore((s) => s.hasMore[id] ?? false);
  const typing = useChatStore((s) => s.typing[id]);
  const focusMessageId = useChatStore((s) => s.focusMessageId);
  const loadOlder = useChatStore((s) => s.loadOlder);
  const clearFocus = useChatStore((s) => s.clearFocus);
  const pruneTyping = useChatStore((s) => s.pruneTyping);
  const setError = useChatStore((s) => s.setError);

  const [replyTo, setReplyTo] = useState<MessageRow | null>(null);
  const [editing, setEditing] = useState<MessageRow | null>(null);
  const [confirmDelete, setConfirmDelete] = useState<MessageRow | null>(null);
  const [highlight, setHighlight] = useState<string | null>(null);
  const [atBottom, setAtBottom] = useState(true);

  const scroller = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const restore = useRef<{ height: number; top: number } | null>(null);
  const loadingOlder = useRef(false);

  const nameOf = useCallback(
    (employeeId: string) => {
      if (employeeId === me) return "You";
      return employees?.find((e) => e.employee_id === employeeId)?.display_name ?? employeeId;
    },
    [employees, me],
  );

  // A different conversation: forget per-conversation UI state, start at the bottom.
  useEffect(() => {
    setReplyTo(null);
    setEditing(null);
    setConfirmDelete(null);
    stick.current = true;
    setAtBottom(true);
  }, [id]);

  // Keep the view pinned to the newest message, or exactly where it was after
  // older messages were added above.
  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el) return;
    if (restore.current) {
      el.scrollTop = restore.current.top + (el.scrollHeight - restore.current.height);
      restore.current = null;
    } else if (stick.current) {
      el.scrollTop = el.scrollHeight;
    }
  }, [messages, id, typing]);

  const onScroll = () => {
    const el = scroller.current;
    if (!el) return;
    const fromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
    stick.current = fromBottom < NEAR_BOTTOM_PX;
    setAtBottom(stick.current);
    if (el.scrollTop < 80 && hasMore && !loadingOlder.current) {
      loadingOlder.current = true;
      restore.current = { height: el.scrollHeight, top: el.scrollTop };
      void loadOlder(id).finally(() => {
        loadingOlder.current = false;
      });
    }
  };

  const toBottom = () => {
    const el = scroller.current;
    if (el) el.scrollTo({ top: el.scrollHeight, behavior: "smooth" });
  };

  // Jump to a message (search result, starred item, reply quote).
  const jump = useCallback((messageId: string) => {
    const el = scroller.current?.querySelector<HTMLElement>(`[data-mid="${messageId}"]`);
    if (!el) return false;
    stick.current = false;
    el.scrollIntoView({ block: "center", behavior: "smooth" });
    setHighlight(messageId);
    window.setTimeout(() => setHighlight((h) => (h === messageId ? null : h)), 2200);
    return true;
  }, []);

  useEffect(() => {
    if (!focusMessageId || !messages.length) return;
    if (jump(focusMessageId)) clearFocus();
    else if (hasMore && !loadingOlder.current) {
      // Not in the loaded window yet: page back until it is.
      loadingOlder.current = true;
      void loadOlder(id).finally(() => {
        loadingOlder.current = false;
      });
    } else if (!hasMore) clearFocus();
  }, [focusMessageId, messages, hasMore, id, jump, loadOlder, clearFocus]);

  // Reading: the conversation is open and the window is in front.
  const unread = conversation.unread_count;
  useEffect(() => {
    const mark = () => {
      if (unread > 0 && document.hasFocus() && document.visibilityState === "visible") {
        void api.conversations.markRead(id).catch((e) => setError(errorMessage(e)));
      }
    };
    mark();
    window.addEventListener("focus", mark);
    return () => window.removeEventListener("focus", mark);
  }, [id, unread, setError]);

  // Typing indicators expire on their own if the "stopped" signal is lost.
  const typists = useMemo(
    () => Object.keys(typing ?? {}).filter((e) => e !== me),
    [typing, me],
  );
  useEffect(() => {
    if (!typists.length) return;
    const t = window.setInterval(pruneTyping, 1000);
    return () => window.clearInterval(t);
  }, [typists.length, pruneTyping]);

  const actions: BubbleActions = useMemo(
    () => ({
      onReply: (m) => {
        setEditing(null);
        setReplyTo(m);
      },
      onEdit: (m) => {
        setReplyTo(null);
        setEditing(m);
      },
      onDelete: (m) => setConfirmDelete(m),
      onReact: (m, emoji, remove) => {
        void api.messages.react(id, m.message_id, emoji, remove).catch((e) => setError(errorMessage(e)));
      },
      onStar: (m) => {
        void api.messages.star(m.message_id, !m.is_starred).catch((e) => setError(errorMessage(e)));
      },
      onJump: (messageId) => {
        jump(messageId);
      },
    }),
    [id, jump, setError],
  );

  const presence = employeePresence(peers, conversation.peer_employee);
  const subtitle =
    presence === "offline"
      ? "Offline: messages wait on this device until they are reachable"
      : PRESENCE_LABEL[presence];

  return (
    <section className="flex-1 min-w-0 flex flex-col relative">
      <header className="h-[64px] shrink-0 px-5 flex items-center gap-3 border-b border-base">
        <Avatar
          id={conversation.peer_employee ?? id}
          name={conversation.display_title}
          presence={conversation.kind === "dm" ? presence : undefined}
        />
        <div className="flex-1 min-w-0">
          <div className="text-[15px] font-semibold truncate">{conversation.display_title}</div>
          <div className="text-[12px] text-muted truncate">
            {conversation.peer_employee && <span className="text-faint">{conversation.peer_employee} · </span>}
            {subtitle}
          </div>
        </div>
        <button
          type="button"
          title={conversation.is_pinned ? "Unpin" : "Pin to the top (this device)"}
          onClick={() => void api.conversations.setPinned(id, !conversation.is_pinned).catch((e) => setError(errorMessage(e)))}
          className="h-9 w-9 rounded-xl grid place-items-center text-muted hover:text-[var(--text)] hover:bg-[var(--surface-2)]"
        >
          {conversation.is_pinned ? <PinOff size={18} /> : <Pin size={18} />}
        </button>
        <button
          type="button"
          title={conversation.is_muted ? "Unmute notifications" : "Mute notifications (this device)"}
          onClick={() => void api.conversations.setMuted(id, !conversation.is_muted).catch((e) => setError(errorMessage(e)))}
          className="h-9 w-9 rounded-xl grid place-items-center text-muted hover:text-[var(--text)] hover:bg-[var(--surface-2)]"
        >
          {conversation.is_muted ? <BellOff size={18} /> : <BellRing size={18} />}
        </button>
      </header>

      <div ref={scroller} onScroll={onScroll} className="flex-1 min-h-0 overflow-y-auto pb-3">
        {hasMore ? (
          <div className="py-3 text-center text-[12px] text-faint">Loading earlier messages…</div>
        ) : (
          <div className="py-4 text-center text-[12px] text-faint">
            {messages.length ? "Beginning of the conversation" : `No messages yet. Say hello to ${conversation.display_title}.`}
          </div>
        )}
        {messages.map((m, i) => {
          const prev = messages[i - 1];
          const newDay = !prev || dayKey(prev.created_ms) !== dayKey(m.created_ms);
          const compact =
            !newDay && !!prev && prev.sender_employee === m.sender_employee && m.created_ms - prev.created_ms < GROUP_GAP_MS;
          return (
            <div key={m.message_id}>
              {newDay && (
                <div className="mt-4 mb-1 flex justify-center">
                  <span className="px-3 py-0.5 rounded-full glass-2 text-[11.5px] text-muted">{formatDay(m.created_ms)}</span>
                </div>
              )}
              <MessageBubble
                m={m}
                mine={m.sender_employee === me}
                me={me}
                compact={compact}
                highlight={highlight === m.message_id}
                readByOthers={conversation.read_by_others}
                nameOf={nameOf}
                actions={actions}
              />
            </div>
          );
        })}
        {typists.length > 0 && (
          <div className="px-5 mt-3 flex items-center gap-2 text-[12.5px] text-muted">
            <span className="flex gap-1">
              {[0, 1, 2].map((d) => (
                <span
                  key={d}
                  className="h-1.5 w-1.5 rounded-full bg-[var(--text-faint)] animate-bounce"
                  style={{ animationDelay: `${d * 150}ms` }}
                />
              ))}
            </span>
            {typists.map(nameOf).join(", ")} {typists.length === 1 ? "is" : "are"} typing
          </div>
        )}
      </div>

      {!atBottom && (
        <button
          type="button"
          title="Newest messages"
          onClick={toBottom}
          className="absolute right-6 bottom-[104px] h-9 w-9 rounded-full bg-surface border border-[var(--border-strong)] shadow-[var(--shadow)] grid place-items-center text-muted hover:text-[var(--text)]"
        >
          <ArrowDown size={17} />
          {unread > 0 && (
            <span className="absolute -top-1.5 -right-1.5 h-4 min-w-4 px-1 rounded-full bg-brand-500 text-white text-[10px] font-semibold grid place-items-center">
              {unread}
            </span>
          )}
        </button>
      )}

      <Composer
        conversationId={id}
        replyTo={replyTo}
        editing={editing}
        nameOf={nameOf}
        onClearReply={() => setReplyTo(null)}
        onClearEdit={() => setEditing(null)}
        onSent={() => {
          stick.current = true;
        }}
      />

      {confirmDelete && (
        <div className="absolute inset-0 z-40 grid place-items-center bg-black/30" onClick={() => setConfirmDelete(null)}>
          <div
            className="w-[380px] rounded-2xl bg-surface border border-[var(--border-strong)] shadow-[var(--shadow)] p-5"
            onClick={(e) => e.stopPropagation()}
          >
            <h3 className="text-[15px] font-semibold">Delete this message for everyone?</h3>
            <p className="mt-1.5 text-[13px] text-muted">
              Its text is removed on every device as each one receives the deletion. A device that is offline keeps showing
              it until it reconnects.
            </p>
            <p className="mt-3 text-[13px] rounded-lg glass-2 px-3 py-2 truncate">{confirmDelete.text}</p>
            <div className="mt-4 flex justify-end gap-2">
              <Button variant="ghost" onClick={() => setConfirmDelete(null)}>
                Cancel
              </Button>
              <Button
                variant="danger"
                onClick={() => {
                  const m = confirmDelete;
                  setConfirmDelete(null);
                  void api.messages.delete(id, m.message_id).catch((e) => setError(errorMessage(e)));
                }}
              >
                Delete
              </Button>
            </div>
          </div>
        </div>
      )}
    </section>
  );
}
