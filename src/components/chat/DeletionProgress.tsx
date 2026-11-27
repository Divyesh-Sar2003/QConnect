import { useEffect, useState } from "react";
import { Check, Clock } from "lucide-react";
import { api } from "../../lib/ipc";
import { plural } from "../../lib/format";
import type { DeletionStatus } from "../../lib/types";

/**
 * Shown on a message this computer deleted for everyone: on how many of the other
 * devices the deletion has been confirmed. It never says "deleted everywhere" unless
 * every device has confirmed; a computer that is off has not, and is listed as such.
 */
export function DeletionProgress({
  messageId,
  targets,
  confirmed,
}: {
  messageId: string;
  targets: number;
  confirmed: number;
}) {
  const [open, setOpen] = useState(false);
  const [status, setStatus] = useState<DeletionStatus | null>(null);

  // The list follows the counts, which change as confirmations arrive.
  useEffect(() => {
    if (!open) return;
    let live = true;
    api.messages
      .deletionStatus(messageId)
      .then((s) => live && setStatus(s))
      .catch(() => live && setStatus(null));
    return () => {
      live = false;
    };
  }, [open, messageId, confirmed, targets]);

  if (targets === 0) return null;
  const all = confirmed >= targets;
  return (
    <span className="not-italic" data-testid="deletion-progress" data-confirmed={confirmed} data-targets={targets}>
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        title="Which devices have confirmed the deletion"
        className="inline-flex items-center gap-1 text-[11.5px] underline decoration-dotted underline-offset-2 opacity-90 hover:opacity-100"
      >
        {all ? <Check size={12} /> : <Clock size={12} />}
        {all
          ? `Removed on all ${plural(targets, "other device")}`
          : `Removed on ${confirmed} of ${plural(targets, "other device")}`}
      </button>
      {open && (
        <span className="block mt-1.5 rounded-lg border border-current/20 px-2.5 py-1.5 text-[11.5px] leading-5 text-left">
          {!status && <span className="block opacity-70">Loading…</span>}
          {status?.targets.map((t) => (
            <span key={t.device_id} className="flex items-center gap-1.5" data-device={t.device_name}>
              {t.confirmed_ms != null ? <Check size={11} className="shrink-0" /> : <Clock size={11} className="shrink-0" />}
              <span className="truncate">
                {t.display_name}
                {t.device_name ? ` · ${t.device_name}` : ""}
              </span>
              <span className="opacity-70 shrink-0">
                {t.confirmed_ms != null ? "removed" : t.connected ? "not confirmed yet" : "not reachable, not confirmed"}
              </span>
            </span>
          ))}
          {status && !all && (
            <span className="block mt-1 opacity-70">
              A computer that is off has not been told yet. If it had received the message, it keeps it until it is
              back on the network. Copies someone saved outside QTONZ CONNECT cannot be removed.
            </span>
          )}
        </span>
      )}
    </span>
  );
}
