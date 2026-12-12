import { ArrowUpRight, BookmarkMinus, Paperclip } from "lucide-react";
import { api, errorMessage } from "../../lib/ipc";
import { UNKNOWN_EMPLOYEE, formatBytes, formatListTime } from "../../lib/format";
import type { SavedRow } from "../../lib/types";
import { useChatStore } from "../../stores/chat";
import { useIdentityStore } from "../../stores/identity";
import { SourceBadge, sourceOfKind } from "./SourceBadge";

/**
 * Saved Messages (round H, stage 4; it took the place of Starred): this employee's
 * own collection, kept on this computer and never sent to anyone. Each entry is a
 * copy made when the message was saved, so it stays when the chat it came from is
 * deleted here. It says where it came from, opens the message in its conversation
 * while that is still here, and can be removed. A message later deleted for everyone
 * loses its text here too.
 */
export function SavedList({ saved }: { saved: SavedRow[] }) {
  const open = useChatStore((s) => s.open);
  const setError = useChatStore((s) => s.setError);
  const me = useIdentityStore((s) => s.status?.employee_id ?? "");
  const fail = (e: unknown) => setError(errorMessage(e));

  return (
    <>
      {saved.map((s) => {
        const who = s.sender_employee === me ? "You" : s.sender_name || UNKNOWN_EMPLOYEE;
        return (
          <article
            key={s.message_id}
            data-testid="saved-message"
            className="mx-0.5 mb-1.5 px-2.5 py-2 rounded-xl border border-[var(--border)] bg-[var(--surface-2)]"
          >
            <div className="flex items-center gap-1.5">
              <span className="min-w-0 truncate text-[12.5px] font-medium" title={`From ${s.conversation_title}`}>
                {s.conversation_title}
              </span>
              <SourceBadge source={sourceOfKind(s.conversation_kind)} />
              <span className="flex-1" />
              <span className="text-[11px] text-faint shrink-0" title={new Date(s.created_ms).toLocaleString()}>
                {formatListTime(s.created_ms)}
              </span>
            </div>
            <p className="mt-1 text-[12.5px] break-words [overflow-wrap:anywhere] whitespace-pre-wrap">
              <span className="text-faint">{who}: </span>
              {s.deleted ? (
                <span className="italic text-muted">This message was deleted</span>
              ) : (
                <span className="selectable">{s.text}</span>
              )}
            </p>
            {s.attachments.map((a) => (
              <button
                key={a.attachment_id}
                type="button"
                disabled={!a.available}
                title={a.available ? "Open the file" : "This file is not on this computer"}
                onClick={() => void api.files.open(s.message_id, a.attachment_id).catch(fail)}
                className="mt-1 w-full flex items-center gap-1.5 rounded-lg px-2 py-1 text-left text-[12px] border border-[var(--border)] enabled:hover:bg-[var(--surface)] disabled:opacity-60"
              >
                <Paperclip size={12} className="shrink-0 text-faint" />
                <span className="min-w-0 flex-1 truncate">{a.name}</span>
                <span className="shrink-0 text-faint">{a.available ? formatBytes(a.size) : "not on this computer"}</span>
              </button>
            ))}
            <div className="mt-1.5 flex items-center gap-1">
              <button
                type="button"
                disabled={!s.can_open}
                title={
                  s.can_open
                    ? "Show this message in its conversation"
                    : "The chat this message came from is no longer on this computer"
                }
                onClick={() => void open(s.conversation_id, s.message_id)}
                className="h-7 px-2 rounded-lg flex items-center gap-1 text-[12px] font-medium text-brand-500 enabled:hover:bg-brand-500/10 disabled:text-[var(--text-faint)] disabled:cursor-default"
              >
                <ArrowUpRight size={13} /> Go to message
              </button>
              <span className="flex-1" />
              <button
                type="button"
                title="Remove from Saved Messages. The message itself is not touched."
                onClick={() => void api.saved.remove(s.message_id).catch(fail)}
                className="h-7 px-2 rounded-lg flex items-center gap-1 text-[12px] font-medium text-muted hover:text-danger hover:bg-danger/10"
              >
                <BookmarkMinus size={13} /> Remove
              </button>
            </div>
          </article>
        );
      })}
    </>
  );
}
