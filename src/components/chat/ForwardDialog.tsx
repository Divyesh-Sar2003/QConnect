import { useMemo, useState } from "react";
import { clsx } from "clsx";
import { Check, Forward } from "lucide-react";
import { api, errorMessage } from "../../lib/ipc";
import { plural } from "../../lib/format";
import type { ForwardOutcome, MessageRow } from "../../lib/types";
import { useChatStore } from "../../stores/chat";
import { Button, Input } from "../ui";
import { Avatar, NotesAvatar } from "./Avatar";
import { SourceBadge } from "./SourceBadge";

/** Conversations one forward may go to (the core's limit). */
const MAX_TARGETS = 30;

/**
 * Forward a message: pick one or several conversations, by name. Offered are Notes
 * to Self (first), and the direct conversations, groups and channels this employee
 * may write in; never a broadcast. Each chosen conversation receives a new message with the same text and
 * files, marked as forwarded and naming who wrote the original.
 *
 * A file travels only if it is on this computer, because the recipients fetch it
 * from here. The dialog says so before sending, and afterwards says what was left
 * out and where the forward was refused.
 */
export function ForwardDialog({ message, onClose }: { message: MessageRow; onClose: () => void }) {
  const conversations = useChatStore((s) => s.conversations);
  const [query, setQuery] = useState("");
  const [chosen, setChosen] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [outcome, setOutcome] = useState<ForwardOutcome | null>(null);

  const targets = useMemo(() => {
    const q = query.trim().toLowerCase();
    return conversations
      .filter((c) => (c.is_notes || c.kind === "dm" || c.kind === "group" || c.kind === "channel") && c.can_post)
      .filter((c) => !q || c.display_title.toLowerCase().includes(q) || (c.department_name ?? "").toLowerCase().includes(q));
  }, [conversations, query]);

  const titleOf = (id: string) => conversations.find((c) => c.conversation_id === id)?.display_title ?? "Conversation";
  const notHere = message.attachments.filter((a) => a.state !== "local").map((a) => a.name);
  const onlyMissingFiles =
    !message.text?.trim() && message.attachments.length > 0 && notHere.length === message.attachments.length;

  const send = async () => {
    setBusy(true);
    setError(null);
    try {
      const result = await api.messages.forward(message.message_id, chosen);
      // Nothing to tell: done. Otherwise the reader sees what did not go.
      if (result.failed.length === 0 && result.skipped_files.length === 0) onClose();
      else setOutcome(result);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      className="absolute inset-0 z-40 grid place-items-center bg-black/30"
      onClick={onClose}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          onClose();
        }
      }}
    >
      <div
        role="dialog"
        aria-label="Forward message"
        data-testid="forward-dialog"
        className="w-[460px] max-h-[82%] flex flex-col rounded-2xl bg-surface border border-[var(--border-strong)] shadow-[var(--shadow)] p-5"
        onClick={(e) => e.stopPropagation()}
      >
        <h3 className="text-[15px] font-semibold flex items-center gap-2">
          <Forward size={16} /> Forward message
        </h3>
        <p className="mt-3 text-[13px] rounded-lg glass-2 px-3 py-2 truncate shrink-0">
          {message.text || (message.attachments.length ? `📎 ${message.attachments.map((a) => a.name).join(", ")}` : "")}
        </p>

        {outcome ? (
          <div className="mt-4 flex flex-col gap-2.5 text-[13px]">
            <p>
              {outcome.sent.length > 0
                ? `Forwarded to ${outcome.sent.map((s) => titleOf(s.conversation_id)).join(", ")}.`
                : "The message was not forwarded."}
            </p>
            {outcome.skipped_files.length > 0 && (
              <p className="rounded-lg border border-warning/30 bg-warning/10 px-3 py-2">
                Left out, because {outcome.skipped_files.length === 1 ? "it is" : "they are"} not on this computer:{" "}
                <span className="font-medium">{outcome.skipped_files.join(", ")}</span>. Download{" "}
                {outcome.skipped_files.length === 1 ? "it" : "them"} first to forward{" "}
                {outcome.skipped_files.length === 1 ? "it" : "them"}.
              </p>
            )}
            {outcome.failed.map((f) => (
              <p key={f.conversation_id} className="rounded-lg border border-danger/30 bg-danger/10 px-3 py-2">
                Not forwarded to <span className="font-medium">{titleOf(f.conversation_id)}</span>: {f.reason}.
              </p>
            ))}
            <div className="mt-2 flex justify-end">
              <Button variant="primary" autoFocus onClick={onClose}>
                Close
              </Button>
            </div>
          </div>
        ) : (
          <>
            {notHere.length > 0 && (
              <p className="mt-3 text-[12.5px] rounded-lg border border-warning/30 bg-warning/10 px-3 py-2 shrink-0">
                {onlyMissingFiles
                  ? `${notHere.join(", ")} ${notHere.length === 1 ? "is" : "are"} not on this computer, so there is nothing to forward yet. Download ${notHere.length === 1 ? "it" : "them"} first.`
                  : `${notHere.join(", ")} ${notHere.length === 1 ? "is" : "are"} not on this computer and will be left out. Download ${notHere.length === 1 ? "it" : "them"} first to forward ${notHere.length === 1 ? "it" : "them"} too.`}
              </p>
            )}
            <div className="mt-3 shrink-0">
              <Input autoFocus placeholder="Search by name" value={query} onChange={(e) => setQuery(e.target.value)} />
            </div>
            <div className="mt-2 flex-1 min-h-[120px] overflow-y-auto -mx-1 px-1">
              {targets.length === 0 && (
                <div className="px-4 py-8 text-center text-[12.5px] text-muted">
                  {query.trim() ? "No conversation matches." : "There is no conversation you can write in yet."}
                </div>
              )}
              {targets.map((c) => {
                const on = chosen.includes(c.conversation_id);
                const full = !on && chosen.length >= MAX_TARGETS;
                return (
                  <button
                    key={c.conversation_id}
                    type="button"
                    role="checkbox"
                    aria-checked={on}
                    disabled={full}
                    onClick={() =>
                      setChosen((s) => (on ? s.filter((x) => x !== c.conversation_id) : [...s, c.conversation_id]))
                    }
                    className={clsx(
                      "w-full flex items-center gap-3 px-2.5 py-2 rounded-xl text-left disabled:opacity-50",
                      on ? "bg-brand-500/10" : "hover:bg-[var(--surface-2)]",
                    )}
                  >
                    {c.is_notes ? (
                      <NotesAvatar size={34} />
                    ) : (
                      <Avatar id={c.peer_employee ?? c.conversation_id} name={c.display_title} image={c.avatar} size={34} />
                    )}
                    <span className="flex-1 min-w-0 flex items-center gap-1.5">
                      <span className="min-w-0 truncate text-[13.5px] font-medium">{c.display_title}</span>
                      <SourceBadge source={c.source} />
                    </span>
                    <span
                      className={clsx(
                        "h-5 w-5 rounded-md border grid place-items-center shrink-0",
                        on ? "bg-brand-500 border-brand-500 text-white" : "border-[var(--border-strong)]",
                      )}
                    >
                      {on && <Check size={13} />}
                    </span>
                  </button>
                );
              })}
            </div>
            {error && <p className="mt-2 text-[12.5px] text-danger selectable shrink-0">{error}</p>}
            <div className="mt-4 flex items-center justify-between gap-3 shrink-0">
              <span className="text-[12px] text-faint">
                {chosen.length ? `${plural(chosen.length, "conversation")} chosen` : "Choose one or several"}
              </span>
              <span className="flex gap-2">
                <Button variant="ghost" onClick={onClose}>
                  Cancel
                </Button>
                <Button variant="primary" disabled={!chosen.length || busy || onlyMissingFiles} onClick={() => void send()}>
                  <Forward size={15} /> {busy ? "Forwarding…" : "Forward"}
                </Button>
              </span>
            </div>
          </>
        )}
      </div>
    </div>
  );
}
