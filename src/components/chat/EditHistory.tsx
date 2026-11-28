/**
 * Module F4: the inline editor of a message and the list of its earlier texts.
 * Used by the chat bubbles and by the broadcast cards.
 */
import { clsx } from "clsx";
import { useEffect, useRef, useState } from "react";
import { X } from "lucide-react";
import { api, errorMessage } from "../../lib/ipc";
import type { MessageRevision } from "../../lib/types";
import { Badge, Button } from "../ui";

/**
 * Edits `initial` in place. Enter saves, Shift+Enter makes a new line, Esc cancels.
 * `onSave` resolves to an error text, or null when the edit was accepted.
 */
export function InlineEditor({
  initial,
  onSave,
  onCancel,
  tone = "plain",
}: {
  initial: string;
  onSave: (text: string) => Promise<string | null>;
  onCancel: () => void;
  /** `mine`: on the coloured bubble of one's own message. */
  tone?: "plain" | "mine";
}) {
  const [text, setText] = useState(initial);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const ref = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.focus();
    el.setSelectionRange(el.value.length, el.value.length);
  }, []);

  // As tall as its text, within limits.
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 220)}px`;
  }, [text]);

  const trimmed = text.trim();
  const unchanged = trimmed === initial.trim();

  const save = async () => {
    if (saving) return;
    if (!trimmed) {
      setError("A message cannot be empty. Delete it instead.");
      return;
    }
    if (unchanged) {
      onCancel();
      return;
    }
    setSaving(true);
    setError(null);
    const problem = await onSave(trimmed);
    setSaving(false);
    if (problem) setError(problem);
  };

  return (
    <div className="flex flex-col gap-1.5 min-w-[260px]" data-testid="inline-editor">
      <textarea
        ref={ref}
        rows={1}
        value={text}
        disabled={saving}
        aria-label="Edit message"
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
            e.preventDefault();
            void save();
          } else if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            onCancel();
          }
        }}
        className={clsx(
          "w-full resize-none rounded-lg px-2.5 py-1.5 text-[14px] leading-[1.45] outline-none border",
          tone === "mine"
            ? "bg-white/15 border-white/40 text-white placeholder:text-white/60"
            : "bg-[var(--surface-solid)] border-[var(--border-strong)]",
        )}
      />
      {error && (
        <span role="alert" className={clsx("text-[12px]", tone === "mine" ? "text-white" : "text-danger")}>
          {error}
        </span>
      )}
      <div className="flex items-center gap-2">
        <span className={clsx("text-[11px] flex-1", tone === "mine" ? "text-white/75" : "text-faint")}>
          Enter saves · Esc cancels
        </span>
        <button
          type="button"
          onClick={onCancel}
          disabled={saving}
          className={clsx(
            "h-7 px-2.5 rounded-lg text-[12.5px]",
            tone === "mine" ? "text-white/90 hover:bg-white/15" : "text-muted hover:bg-[var(--surface-2)]",
          )}
        >
          Cancel
        </button>
        <button
          type="button"
          onClick={() => void save()}
          disabled={saving || !trimmed}
          className={clsx(
            "h-7 px-3 rounded-lg text-[12.5px] font-medium disabled:opacity-50",
            tone === "mine" ? "bg-white text-brand-600" : "bg-brand-500 text-white",
          )}
        >
          {saving ? "Saving…" : "Save"}
        </button>
      </div>
    </div>
  );
}

/** Every text a message has had, newest first. Anyone in the conversation may open it. */
export function EditHistoryDialog({ messageId, onClose }: { messageId: string; onClose: () => void }) {
  const [rows, setRows] = useState<MessageRevision[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setRows(null);
    setError(null);
    api.messages.history(messageId).then(setRows, (e) => setError(errorMessage(e)));
  }, [messageId]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  return (
    <div className="fixed inset-0 z-50 grid place-items-center bg-black/30" onClick={onClose}>
      <div
        role="dialog"
        aria-label="Edit history"
        data-testid="edit-history"
        className="w-[480px] max-h-[70vh] flex flex-col rounded-2xl bg-surface border border-[var(--border-strong)] shadow-[var(--shadow)]"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center justify-between px-5 pt-4 pb-3 border-b border-base">
          <h3 className="text-[15px] font-semibold">Edit history</h3>
          <Button size="sm" variant="ghost" onClick={onClose} aria-label="Close">
            <X size={14} />
          </Button>
        </div>
        <div className="overflow-y-auto p-5 flex flex-col gap-3">
          {error ? (
            <p className="text-sm text-danger">{error}</p>
          ) : !rows ? (
            <p className="text-sm text-muted">Loading…</p>
          ) : rows.length === 0 ? (
            <p className="text-sm text-muted">No earlier text of this message is stored on this computer.</p>
          ) : (
            [...rows].reverse().map((r) => (
              <div key={`${r.revision}-${r.edited_ms}`} className="rounded-xl border border-[var(--border)] p-3" data-revision={r.revision}>
                <div className="flex items-center gap-2 text-[12px] text-muted mb-1">
                  <span className="font-medium text-[var(--text)]">
                    {r.original ? "Original" : `Revision ${r.revision}`}
                  </span>
                  {r.current && <Badge tone="brand">Current</Badge>}
                  <span className="flex-1" />
                  <span>{new Date(r.edited_ms).toLocaleString()}</span>
                </div>
                <p className="text-[13.5px] whitespace-pre-wrap break-words selectable">{r.text}</p>
              </div>
            ))
          )}
          <p className="text-[11.5px] text-faint">
            These are the texts this computer has received. A computer that was offline shows an edit after it
            reconnects.
          </p>
        </div>
      </div>
    </div>
  );
}
