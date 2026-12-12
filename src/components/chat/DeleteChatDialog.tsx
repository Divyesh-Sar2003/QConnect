import { createPortal } from "react-dom";
import { Trash2 } from "lucide-react";
import { Button } from "../ui";

/**
 * The question asked before a chat is deleted from this computer (round H, stage
 * 4; shared by the chat header and the menu of a row in the chat list since stage
 * 7). The wording is the same wherever it is asked from.
 *
 * `overWindow` draws it over the whole window, outside the panes (from the chat
 * list); without it, it covers the element it is in (the open conversation).
 */
export function DeleteChatDialog({
  title,
  kind,
  overWindow,
  onCancel,
  onConfirm,
}: {
  /** The other person's name, or the name of the group or channel. */
  title: string;
  /** The stored kind of the conversation. */
  kind: string;
  overWindow?: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const isChannel = kind === "channel";
  const isMulti = kind === "group" || isChannel;
  const dialog = (
    <div
      className={
        overWindow
          ? "fixed inset-0 z-[900] grid place-items-center bg-black/30 p-4"
          : "absolute inset-0 z-40 grid place-items-center bg-black/30"
      }
      onClick={onCancel}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          // Not the conversation behind it as well.
          e.stopPropagation();
          e.nativeEvent.stopImmediatePropagation();
          onCancel();
        }
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Delete chat"
        data-testid="delete-chat-dialog"
        className="w-[460px] max-w-full rounded-2xl bg-surface border border-[var(--border-strong)] shadow-[var(--shadow)] p-5"
        onClick={(e) => e.stopPropagation()}
      >
        <h3 className="text-[15px] font-semibold">Delete this chat from this computer?</h3>
        <div className="mt-3 flex flex-col gap-2 text-[13px] text-muted">
          <p>
            <span className="text-[var(--text)] font-medium">
              This only removes the chat with {title} from this computer.
            </span>{" "}
            {isMulti ? "The other members keep" : `${title} keeps`} their copy with every message, and nothing is sent
            to them.
          </p>
          {isMulti && (
            <p>You stay a member of this {isChannel ? "channel" : "group"}: deleting the chat is not leaving it.</p>
          )}
          <p>
            The messages in it now cannot be brought back on this computer. When a new message arrives, the chat returns
            to your list showing only the new messages. Messages you moved to Saved Messages stay there.
          </p>
        </div>
        <div className="mt-5 flex justify-end gap-2">
          <Button variant="ghost" autoFocus onClick={onCancel}>
            Cancel
          </Button>
          <Button variant="danger" onClick={onConfirm}>
            <Trash2 size={15} /> Delete chat
          </Button>
        </div>
      </div>
    </div>
  );
  return overWindow ? createPortal(dialog, document.body) : dialog;
}
