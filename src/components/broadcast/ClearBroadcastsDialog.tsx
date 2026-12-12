import { createPortal } from "react-dom";
import { Trash2 } from "lucide-react";
import { Button } from "../ui";
import { CLEAR_IS_LOCAL, clearQuestion, clearUnreadLine, type ClearCounts } from "../../lib/broadcastClear";

/**
 * The question asked before broadcasts are removed from this computer (docs/11
 * §10): one of them (`one`), or all of them (`counts`). Drawn over the whole
 * window, like the question before a chat is deleted.
 */
export function ClearBroadcastsDialog({
  counts,
  one,
  onCancel,
  onConfirm,
}: {
  /** For "Clear": how many are in the list, and how many of them are unread. */
  counts: ClearCounts;
  /** For one broadcast: whose it is ("your broadcast", "the broadcast from Asha"). */
  one?: string;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const unread = clearUnreadLine(counts);
  return createPortal(
    <div
      className="fixed inset-0 z-[900] grid place-items-center bg-black/30 p-4"
      onClick={onCancel}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          e.nativeEvent.stopImmediatePropagation();
          onCancel();
        }
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={one ? "Remove broadcast" : "Clear broadcasts"}
        data-testid="clear-broadcasts-dialog"
        className="w-[460px] max-w-full rounded-2xl bg-surface border border-[var(--border-strong)] shadow-[var(--shadow)] p-5"
        onClick={(e) => e.stopPropagation()}
      >
        <h3 className="text-[15px] font-semibold">
          {one ? `Remove ${one} from this computer?` : clearQuestion(counts)}
        </h3>
        <div className="mt-3 flex flex-col gap-2 text-[13px] text-muted">
          {unread && (
            <p className="text-[var(--text)] font-medium" data-testid="clear-broadcasts-unread">
              {unread}
            </p>
          )}
          <p>{CLEAR_IS_LOCAL}</p>
        </div>
        <div className="mt-5 flex justify-end gap-2">
          <Button variant="ghost" autoFocus onClick={onCancel}>
            Cancel
          </Button>
          <Button variant="danger" onClick={onConfirm}>
            <Trash2 size={15} /> {one ? "Remove from this computer" : counts.total === 1 ? "Remove it" : `Remove all ${counts.total}`}
          </Button>
        </div>
      </div>
    </div>,
    document.body,
  );
}
