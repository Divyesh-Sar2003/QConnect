import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { CornerUpLeft, Paperclip, Pencil, SendHorizontal, Smile, X } from "lucide-react";
import { api, errorMessage } from "../../lib/ipc";
import type { GroupMemberView, MessageRow } from "../../lib/types";
import { Avatar } from "./Avatar";
import { useChatStore } from "../../stores/chat";
import { EmojiPicker } from "./EmojiPicker";

const MAX_CHARS = 8000;
/** While the user keeps typing, the signal is refreshed this often. */
const TYPING_REFRESH_MS = 3000;
/** No keystroke for this long ends the signal. */
const TYPING_IDLE_MS = 4000;
const NOBODY: GroupMemberView[] = [];

/** The "@word" being typed just before the caret, if any. */
function mentionQuery(text: string, caret: number): { start: number; query: string } | null {
  const m = /(^|\s)@([^\s@]{0,30})$/.exec(text.slice(0, caret));
  if (!m) return null;
  return { start: caret - m[2].length - 1, query: m[2].toLowerCase() };
}

export function Composer({
  conversationId,
  replyTo,
  editing,
  nameOf,
  mentionable = NOBODY,
  onClearReply,
  onClearEdit,
  onSent,
}: {
  /** Group members that can be mentioned with "@" (empty in a direct conversation). */
  mentionable?: GroupMemberView[];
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
  const [caret, setCaret] = useState(0);
  const [choice, setChoice] = useState(0);
  const [dismissed, setDismissed] = useState(false);
  const area = useRef<HTMLTextAreaElement>(null);

  // "@" suggestions: members whose name or id matches what follows the "@".
  const query = mentionable.length && !dismissed ? mentionQuery(text, caret) : null;
  const suggestions = query
    ? mentionable
        .filter(
          (m) =>
            m.display_name.toLowerCase().includes(query.query) || m.employee_id.toLowerCase().includes(query.query),
        )
        .slice(0, 6)
    : [];
  const picking = suggestions.length > 0;

  const pickMention = (m: GroupMemberView) => {
    if (!query) return;
    const insertText = `@${m.display_name} `;
    const next = text.slice(0, query.start) + insertText + text.slice(caret);
    const pos = query.start + insertText.length;
    setText(next);
    setCaret(pos);
    setChoice(0);
    requestAnimationFrame(() => {
      area.current?.focus();
      area.current?.setSelectionRange(pos, pos);
    });
  };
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
        // Whoever is still named with "@" in the final text is mentioned.
        const mentions = mentionable.filter((m) => value.includes(`@${m.display_name}`)).map((m) => m.employee_id);
        await api.messages.send(conversationId, value, replyTo?.message_id ?? null, mentions);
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
            setCaret(e.target.selectionStart ?? e.target.value.length);
            setDismissed(false);
            setChoice(0);
            noteTyping(e.target.value);
          }}
          onSelect={(e) => setCaret(e.currentTarget.selectionStart ?? 0)}
          onBlur={stopTyping}
          onKeyDown={(e) => {
            if (picking) {
              if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                e.preventDefault();
                const d = e.key === "ArrowDown" ? 1 : -1;
                setChoice((c) => (c + d + suggestions.length) % suggestions.length);
                return;
              }
              if ((e.key === "Enter" && !e.shiftKey) || e.key === "Tab") {
                e.preventDefault();
                pickMention(suggestions[Math.min(choice, suggestions.length - 1)]);
                return;
              }
              if (e.key === "Escape") {
                e.preventDefault();
                setDismissed(true);
                return;
              }
            }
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
        {picking && (
          <div className="absolute bottom-12 left-10 z-20 w-64 rounded-xl bg-surface border border-[var(--border-strong)] shadow-[var(--shadow)] p-1">
            {suggestions.map((m, i) => (
              <button
                key={m.employee_id}
                type="button"
                // Keep the caret in the text box while choosing with the mouse.
                onMouseDown={(e) => {
                  e.preventDefault();
                  pickMention(m);
                }}
                className={
                  "w-full flex items-center gap-2 px-2 py-1.5 rounded-lg text-left " +
                  (i === choice ? "bg-brand-500/12" : "hover:bg-[var(--surface-2)]")
                }
              >
                <Avatar id={m.employee_id} name={m.display_name} size={24} />
                <span className="flex-1 min-w-0 text-[13px] truncate">{m.display_name}</span>
                <span className="text-[11px] text-faint">{m.employee_id}</span>
              </button>
            ))}
          </div>
        )}
        {picker && (
          <div className="absolute bottom-12 right-2 z-20">
            <EmojiPicker onClose={() => setPicker(false)} onPick={insert} />
          </div>
        )}
      </div>
      <div className="mt-1 px-2 flex justify-between text-[11px] text-faint">
        <span>
          Enter to send · Shift+Enter for a new line{mentionable.length > 0 && " · @ to mention someone"}
        </span>
        {text.length > MAX_CHARS - 500 && (
          <span className={over ? "text-danger" : undefined}>
            {text.length} / {MAX_CHARS}
          </span>
        )}
      </div>
    </div>
  );
}
