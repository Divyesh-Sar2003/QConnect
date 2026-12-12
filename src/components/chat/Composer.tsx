import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { CornerUpLeft, Loader2, Paperclip, Pencil, SendHorizontal, Smile, X } from "lucide-react";
import { STAGE_LABEL, fileStage } from "../../lib/fileTransfer";
import { api, errorMessage } from "../../lib/ipc";
import type { GroupMemberView, MessageRow } from "../../lib/types";
import { open } from "@tauri-apps/plugin-dialog";
import { getCurrentWebview } from "@tauri-apps/api/webview";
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
  notes = false,
  focusKey = 0,
}: {
  /** The conversation is this employee's Notes to Self: nobody is told of typing. */
  notes?: boolean;
  /** Changes each time Reply is asked for, so the text box takes the keyboard again. */
  focusKey?: number;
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
  /** Paths of files waiting to be sent with the next Enter. */
  const [files, setFiles] = useState<string[]>([]);
  /**
   * The file being copied and checked before its message exists ("Preparing").
   * The core does that work off the window's thread; this only says so.
   */
  const [preparing, setPreparing] = useState<string | null>(null);
  /** Files are being dragged over the window. */
  const [dragging, setDragging] = useState(false);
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
            m.display_name.toLowerCase().includes(query.query),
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
    setFiles([]);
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
  }, [replyTo, focusKey]);

  // Grow with the content up to a limit.
  useLayoutEffect(() => {
    const el = area.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 160)}px`;
  }, [text]);

  const noteTyping = (value: string) => {
    if (editing || notes) return;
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

  const addFiles = useCallback((paths: string[]) => {
    setFiles((cur) => [...cur, ...paths.filter((p) => !cur.includes(p))]);
    area.current?.focus();
  }, []);

  // Files dropped on the window are attached to the open conversation.
  useEffect(() => {
    let off: (() => void) | undefined;
    let gone = false;
    void getCurrentWebview()
      .onDragDropEvent((e) => {
        if (e.payload.type === "enter" || e.payload.type === "over") setDragging(true);
        else setDragging(false);
        if (e.payload.type === "drop" && e.payload.paths.length) addFiles(e.payload.paths);
      })
      .then((f) => {
        if (gone) f();
        else off = f;
      })
      .catch(() => undefined);
    return () => {
      gone = true;
      off?.();
    };
  }, [addFiles]);

  const pickFiles = async () => {
    try {
      const picked = await open({ multiple: true, title: "Send files" });
      if (picked) addFiles(Array.isArray(picked) ? picked : [picked]);
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const submit = async () => {
    const value = text.trim();
    if ((!value && !files.length) || busy) return;
    setBusy(true);
    try {
      if (files.length && !editing) {
        // The text goes with the first file as its caption.
        for (const [i, path] of files.entries()) {
          setPreparing(path);
          await api.files.send(conversationId, path, i === 0 ? value : "");
          setFiles((cur) => cur.filter((p) => p !== path));
        }
        onClearReply();
        onSent();
      } else if (editing) {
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
      setPreparing(null);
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
      {dragging && !editing && (
        // Covers the conversation (the nearest positioned ancestor) while files hover.
        <div className="absolute inset-0 z-30 p-4 pointer-events-none">
          <div className="h-full w-full rounded-2xl border-2 border-dashed border-brand-400 bg-brand-500/10 backdrop-blur-sm grid place-items-center">
            <div className="text-center">
              <Paperclip size={34} className="mx-auto text-brand-500" />
              <div className="mt-2 text-[15px] font-semibold">Drop files to attach them</div>
              <div className="mt-1 text-[12.5px] text-muted">
                {notes
                  ? "Any size. They are kept in your notes when you press Enter; you can add a caption first."
                  : "Any size. They are sent when you press Enter; you can add a caption first."}
              </div>
            </div>
          </div>
        </div>
      )}
      {(replyTo || editing) && (
        <div
          data-testid={editing ? "editing-preview" : "reply-preview"}
          className="mb-2 flex items-center gap-2 rounded-xl glass-2 px-3 py-2 text-[12.5px]"
        >
          {editing ? <Pencil size={14} className="text-brand-500" /> : <CornerUpLeft size={14} className="text-brand-500" />}
          <div className="flex-1 min-w-0">
            <div className="font-medium">
              {editing ? "Editing message" : `Replying to ${nameOf(replyTo?.sender_employee ?? "")}`}
            </div>
            <div className="truncate text-muted">
              {editing
                ? (editing.text ?? "")
                : replyTo?.deleted_ms != null
                  ? "This message was deleted"
                  : replyTo?.text ||
                    (replyTo?.attachments.length ? `📎 ${replyTo.attachments.map((a) => a.name).join(", ")}` : "")}
            </div>
          </div>
          <button
            type="button"
            title={editing ? "Cancel" : "Cancel reply (Esc)"}
            aria-label={editing ? "Cancel" : "Cancel reply"}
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
      {files.length > 0 && !editing && (
        <div className="mb-2 flex flex-wrap gap-1.5">
          {files.map((p) => (
            <span
              key={p}
              title={p}
              className="max-w-[260px] flex items-center gap-1.5 rounded-lg glass-2 pl-2.5 pr-1 py-1 text-[12.5px]"
            >
              {preparing === p ? (
                <Loader2 size={13} className="text-brand-500 shrink-0 animate-spin" />
              ) : (
                <Paperclip size={13} className="text-brand-500 shrink-0" />
              )}
              <span className="truncate">{p.split(/[\\/]/).pop()}</span>
              {preparing === p ? (
                // Copied into the application's store and hashed; a large file takes a while.
                <span className="shrink-0 pr-1.5 text-[11.5px] text-muted" data-file-stage={fileStage({ mine: true, preparing: true })}>
                  {STAGE_LABEL[fileStage({ mine: true, preparing: true })]}…
                </span>
              ) : (
                <button
                  type="button"
                  title="Remove"
                  disabled={busy}
                  onClick={() => setFiles((cur) => cur.filter((x) => x !== p))}
                  className="h-5 w-5 rounded grid place-items-center text-muted hover:bg-[var(--surface-2)] disabled:opacity-40"
                >
                  <X size={12} />
                </button>
              )}
            </span>
          ))}
        </div>
      )}
      <div className="relative flex items-end gap-1.5 rounded-2xl bg-surface border border-[var(--border-strong)] px-2 py-1.5 focus-within:border-brand-400">
        <button
          type="button"
          disabled={!!editing}
          title="Attach files (or drop them on the window)"
          onClick={() => void pickFiles()}
          className="h-9 w-9 rounded-xl grid place-items-center text-muted hover:text-[var(--text)] hover:bg-[var(--surface-2)] disabled:opacity-40"
        >
          <Paperclip size={18} />
        </button>
        <textarea
          ref={area}
          rows={1}
          value={text}
          placeholder={
            files.length ? "Add a caption (optional)" : notes ? "Write a note to yourself" : "Write a message"
          }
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
          disabled={(!text.trim() && !files.length) || busy || over}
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
          {notes ? "Enter to save" : "Enter to send"} · Shift+Enter for a new line
          {mentionable.length > 0 && " · @ to mention someone"}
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
