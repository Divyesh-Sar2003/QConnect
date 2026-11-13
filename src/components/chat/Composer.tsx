import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { CornerUpLeft, Paperclip, Pencil, SendHorizontal, Smile, X } from "lucide-react";
import { api, errorMessage } from "../../lib/ipc";
import type { MessageRow } from "../../lib/types";
import { useChatStore } from "../../stores/chat";
import { EmojiPicker } from "./EmojiPicker";

const MAX_CHARS = 8000;
/** While the user keeps typing, the signal is refreshed this often. */
const TYPING_REFRESH_MS = 3000;
/** No keystroke for this long ends the signal. */
const TYPING_IDLE_MS = 4000;

export function Composer({
  conversationId,
  replyTo,
  editing,
  nameOf,
  onClearReply,
  onClearEdit,
  onSent,
}: {
  conversationId: string;
  replyTo: MessageRow | null;
  editing: MessageRow | null;
  nameOf: (employeeId: string) => string;
  onClearReply: () => void;
  onClearEdit: () => void;
  onSent: () => void;
}) {
  const setError = useChatStore((s) => s.setError);
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [picker, setPicker] = useState(false);
  const area = useRef<HTMLTextAreaElement>(null);
  const typingSince = useRef(0);
  const idleTimer = useRef<number | undefined>(undefined);

  const stopTyping = useCallback(() => {
    window.clearTimeout(idleTimer.current);
    if (typingSince.current) {
      typingSince.current = 0;
      void api.conversations.setTyping(conversationId, false).catch(() => undefined);
    }
  }, [conversationId]);

  // Switching conversation or leaving the screen ends the signal and resets the draft.
  useEffect(() => {
    setText("");
    return stopTyping;
  }, [conversationId, stopTyping]);

  // Entering edit mode loads the message text.
  useEffect(() => {
    if (editing) {
      setText(editing.text ?? "");
      area.current?.focus();
    }
  }, [editing]);

  useEffect(() => {
    if (replyTo) area.current?.focus();
  }, [replyTo]);

  // Grow with the content up to a limit.
  useLayoutEffect(() => {
    const el = area.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 160)}px`;
  }, [text]);

  const noteTyping = (value: string) => {
    if (editing) return;
    if (!value.trim()) {
      stopTyping();
      return;
    }
    const now = Date.now();
    if (now - typingSince.current > TYPING_REFRESH_MS) {
      typingSince.current = now;
      void api.conversations.setTyping(conversationId, true).catch(() => undefined);
    }
    window.clearTimeout(idleTimer.current);
    idleTimer.current = window.setTimeout(stopTyping, TYPING_IDLE_MS);
  };

  const submit = async () => {
    const value = text.trim();
    if (!value || busy) return;
    setBusy(true);
    try {
      if (editing) {
        if (value !== (editing.text ?? "")) await api.messages.edit(conversationId, editing.message_id, value);
        onClearEdit();
      } else {
        await api.messages.send(conversationId, value, replyTo?.message_id ?? null);
        onClearReply();
        onSent();
      }
      setText("");
      stopTyping();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
      area.current?.focus();
    }
  };

  const insert = (emoji: string) => {
    const el = area.current;
    const start = el?.selectionStart ?? text.length;
    const end = el?.selectionEnd ?? text.length;
    const next = text.slice(0, start) + emoji + text.slice(end);
    setText(next);
    requestAnimationFrame(() => {
      el?.focus();
      el?.setSelectionRange(start + emoji.length, start + emoji.length);
    });
  };

  const over = text.length > MAX_CHARS;

  return (
    <div className="px-4 pb-4 pt-2">
      {(replyTo || editing) && (
        <div className="mb-2 flex items-center gap-2 rounded-xl glass-2 px-3 py-2 text-[12.5px]">
          {editing ? <Pencil size={14} className="text-brand-500" /> : <CornerUpLeft size={14} className="text-brand-500" />}
          <div className="flex-1 min-w-0">
            <div className="font-medium">
              {editing ? "Editing message" : `Replying to ${nameOf(replyTo?.sender_employee ?? "")}`}
            </div>
            <div className="truncate text-muted">{(editing ?? replyTo)?.text ?? ""}</div>
          </div>
          <button
            type="button"
            title="Cancel"
            onClick={() => {
              if (editing) {
                onClearEdit();
                setText("");
              } else onClearReply();
            }}
            className="h-7 w-7 rounded-md grid place-items-center text-muted hover:bg-[var(--surface-2)]"
          >
            <X size={15} />
          </button>
        </div>
      )}
      <div className="relative flex items-end gap-1.5 rounded-2xl bg-surface border border-[var(--border-strong)] px-2 py-1.5 focus-within:border-brand-400">
        <button
          type="button"
          disabled
          title="File sharing arrives in Phase 9"
          className="h-9 w-9 rounded-xl grid place-items-center text-faint opacity-60 cursor-not-allowed"
        >
          <Paperclip size={18} />
        </button>
        <textarea
          ref={area}
          rows={1}
          value={text}
          placeholder="Write a message"
          onChange={(e) => {
            setText(e.target.value);
            noteTyping(e.target.value);
          }}
          onBlur={stopTyping}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault();
              void submit();
            } else if (e.key === "Escape") {
              if (editing) {
                onClearEdit();
                setText("");
              } else if (replyTo) onClearReply();
            }
          }}
          // The surrounding box shows focus; the global focus ring would double it.
          style={{ outline: "none" }}
          className="flex-1 min-w-0 resize-none bg-transparent text-[14px] leading-[1.45] py-2 placeholder:text-[var(--text-faint)]"
        />
        <button
          type="button"
          title="Emoji"
          onClick={() => setPicker((p) => !p)}
          className="h-9 w-9 rounded-xl grid place-items-center text-muted hover:text-[var(--text)] hover:bg-[var(--surface-2)]"
        >
          <Smile size={18} />
        </button>
        <button
          type="button"
          title={editing ? "Save (Enter)" : "Send (Enter)"}
          disabled={!text.trim() || busy || over}
          onClick={() => void submit()}
          className="h-9 w-9 rounded-xl grid place-items-center bg-brand-500 text-white disabled:opacity-40 hover:bg-brand-600"
        >
          <SendHorizontal size={17} />
        </button>
        {picker && (
          <div className="absolute bottom-12 right-2 z-20">
            <EmojiPicker onClose={() => setPicker(false)} onPick={insert} />
          </div>
        )}
      </div>
      <div className="mt-1 px-2 flex justify-between text-[11px] text-faint">
        <span>Enter to send · Shift+Enter for a new line</span>
        {text.length > MAX_CHARS - 500 && (
          <span className={over ? "text-danger" : undefined}>
            {text.length} / {MAX_CHARS}
          </span>
        )}
      </div>
    </div>
  );
}
