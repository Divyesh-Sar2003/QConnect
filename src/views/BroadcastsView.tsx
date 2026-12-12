import { useEffect, useMemo, useRef, useState } from "react";
import { UNKNOWN_EMPLOYEE } from "../lib/format";
import { useLocation, useNavigate } from "react-router";
import { clsx } from "clsx";
import { Check, CheckCheck, Clock, Download, Eraser, Megaphone, MessageSquare, Pencil, Search, SmilePlus, Trash2, X } from "lucide-react";
import { EditHistoryDialog, InlineEditor } from "../components/chat/EditHistory";
import { AttachmentView } from "../components/chat/AttachmentView";
import { DeletionProgress } from "../components/chat/DeletionProgress";
import { BroadcastComposer } from "../components/broadcast/BroadcastComposer";
import { ClearBroadcastsDialog } from "../components/broadcast/ClearBroadcastsDialog";
import { PageHeader } from "../components/layout/PageHeader";
import { Badge, Button, EmptyState, Input } from "../components/ui";
import { Avatar } from "../components/chat/Avatar";
import { EmojiPicker, QUICK_REACTIONS } from "../components/chat/EmojiPicker";
import { SourceBadge } from "../components/chat/SourceBadge";
import { useBroadcastStore } from "../stores/broadcasts";
import { useChatStore } from "../stores/chat";
import { useIdentityStore } from "../stores/identity";
import { useNetworkStore } from "../stores/network";
import { api, errorMessage } from "../lib/ipc";
import { AUTO_CLEAR_DESCRIPTION, AUTO_CLEAR_HOURS, clearCounts, isUnreadBroadcast } from "../lib/broadcastClear";
import { groupReactions, myReaction, reactionChipTitle } from "../lib/reactions";
import { formatClock, formatDay, plural } from "../lib/format";
import type { BroadcastStatus, BroadcastView, MessageSource } from "../lib/types";

type Filter = "all" | "received" | "sent";

const FILTERS: { value: Filter; label: string }[] = [
  { value: "all", label: "All" },
  { value: "received", label: "Received" },
  { value: "sent", label: "Sent" },
];

/** Which audiences to list. "department" is the Department Broadcast view. */
const AUDIENCES: { value: MessageSource | "any"; label: string }[] = [
  { value: "any", label: "Any audience" },
  { value: "everyone", label: "Everyone" },
  { value: "department", label: "Departments" },
  { value: "selected", label: "Selected people" },
];
/** A received broadcast counts as read once it has been on screen this long. */
const READ_AFTER_MS = 2000;

function when(ms: number): string {
  return `${formatDay(ms)}, ${formatClock(ms)}`;
}

/** Who the broadcast was addressed to, in words. */
function audienceLine(b: BroadcastView): string {
  const n = plural(b.recipient_count, "person", "people");
  if (b.audience === "everyone") return `Everyone in the organization · ${n}`;
  if (b.audience === "departments") return `${b.department_names.join(", ")} · ${n}`;
  return `Selected people · ${n}`;
}

export function BroadcastsView() {
  const broadcasts = useBroadcastStore((s) => s.broadcasts);
  const loaded = useBroadcastStore((s) => s.loaded);
  const load = useBroadcastStore((s) => s.load);
  const storeError = useBroadcastStore((s) => s.error);
  const config = useNetworkStore((s) => s.config);
  const savingConfig = useNetworkStore((s) => s.saving);
  const saveConfig = useNetworkStore((s) => s.saveConfig);
  const me = useIdentityStore((s) => s.status?.employee_id ?? null);
  const directory = useIdentityStore((s) => s.directory);
  const peers = useIdentityStore((s) => s.peers);
  const openDm = useChatStore((s) => s.openDm);
  const navigate = useNavigate();
  const location = useLocation();

  const [filter, setFilter] = useState<Filter>("all");
  const [audience, setAudience] = useState<MessageSource | "any">("any");
  const [query, setQuery] = useState("");
  // Where a notification led: a broadcast to show, if it is still on this computer.
  const focus = (location.state as { focus?: string } | null)?.focus ?? null;
  const [selected, setSelected] = useState<string | null>(focus);
  const [focusDismissed, setFocusDismissed] = useState<string | null>(null);
  // What is being asked: nothing, clearing everything, or removing one broadcast.
  const [asking, setAsking] = useState<"all" | BroadcastView | null>(null);
  const [status, setStatus] = useState<BroadcastStatus | null>(null);
  const [ownError, setOwnError] = useState<string | null>(null);
  // Downloads report their failures through the chat store.
  const fileError = useChatStore((s) => s.error);
  const clearFileError = useChatStore((s) => s.setError);
  const error = ownError ?? storeError ?? fileError;
  const setError = (e: string | null) => {
    setOwnError(e);
    if (e === null) clearFileError(null);
  };

  useEffect(() => {
    void load();
  }, [load]);

  // A notification about a broadcast that was removed from this computer leads
  // here all the same: say so instead of showing nothing. Worked out from the
  // list as it is, so a broadcast that is only just arriving is not called removed
  // once the list has it.
  const focusGone =
    focus != null && loaded && focusDismissed !== focus && !broadcasts.some((b) => b.conversation_id === focus);

  const counts = useMemo(() => clearCounts(broadcasts), [broadcasts]);
  const autoClear = config?.ui.broadcast_auto_clear ?? false;
  const setAutoClear = (on: boolean) => {
    if (!config) return;
    setError(null);
    void saveConfig({ ...config, ui: { ...config.ui, broadcast_auto_clear: on } }).then((ok) => {
      if (!ok) {
        const { issues, error: failure } = useNetworkStore.getState();
        setError(issues.map((i) => i.message).join(" ") || failure || "The preference could not be saved.");
        return;
      }
      // Switched on: what is already due goes now.
      void load();
    });
  };

  const nameOf = (employeeId: string) =>
    directory?.employees.find((e) => e.employee_id === employeeId)?.display_name ?? UNKNOWN_EMPLOYEE;

  const shown = useMemo(() => {
    const q = query.trim().toLowerCase();
    return broadcasts.filter(
      (b) =>
        (filter === "all" || (filter === "sent") === b.mine) &&
        (audience === "any" || b.source === audience) &&
        (!q || (b.text ?? "").toLowerCase().includes(q) || b.sender_name.toLowerCase().includes(q)),
    );
  }, [broadcasts, filter, audience, query]);

  // A received broadcast that is on screen while the window has focus is read.
  const marking = useRef(new Set<string>());
  useEffect(() => {
    const unread = shown.filter((b) => !b.mine && b.unread_count > 0 && !marking.current.has(b.conversation_id));
    if (unread.length === 0) return;
    const t = setTimeout(() => {
      if (!document.hasFocus()) return;
      for (const b of unread) {
        marking.current.add(b.conversation_id);
        api.conversations.markRead(b.conversation_id).catch((e) => {
          marking.current.delete(b.conversation_id);
          setError(errorMessage(e));
        });
      }
    }, READ_AFTER_MS);
    return () => clearTimeout(t);
  }, [shown]);

  // The status panel follows the list (a receipt or a read marker reloads the list)
  // and the connections (who is reachable right now).
  const current = broadcasts.find((b) => b.conversation_id === selected) ?? null;
  useEffect(() => {
    if (!selected) {
      setStatus(null);
      return;
    }
    let live = true;
    api.broadcasts
      .status(selected)
      .then((s) => live && setStatus(s))
      .catch(() => live && setStatus(null));
    return () => {
      live = false;
    };
  }, [selected, broadcasts, peers]);

  // One reaction per person: the store decides between replacing and taking back.
  const react = (b: BroadcastView, emoji: string) => {
    void useBroadcastStore.getState().react(b.conversation_id, emoji, me);
  };

  const remove = (b: BroadcastView) => {
    if (
      !window.confirm(
        "Delete this broadcast for everyone?\n\nIt is removed from each recipient's computer when that computer receives the deletion. A computer that is switched off keeps it until it is back on the network.",
      )
    )
      return;
    api.messages.delete(b.conversation_id, b.conversation_id).catch((e) => setError(errorMessage(e)));
  };

  // Confirmed in the dialog: one broadcast, or all of them, leave this computer.
  const confirmRemoval = () => {
    const what = asking;
    setAsking(null);
    if (!what) return;
    if (what === "all") {
      setSelected(null);
      void useBroadcastStore.getState().clear();
      return;
    }
    if (selected === what.conversation_id) setSelected(null);
    void useBroadcastStore.getState().remove(what.conversation_id);
  };

  const reply = (b: BroadcastView) => {
    void openDm(b.sender_employee);
    void navigate("/messages/all");
  };

  return (
    <div className="flex-1 flex min-w-0">
      <div className="flex-1 flex flex-col min-w-0">
        <PageHeader
          title="Broadcast"
          subtitle="One message to everyone, to departments or to chosen people. Each person receives it as a broadcast; a reply goes to the sender only."
          actions={
            <>
              <label
                className={clsx("flex items-center gap-2 text-[12.5px] text-muted", (!config || savingConfig) && "opacity-50")}
                title={AUTO_CLEAR_DESCRIPTION}
              >
                <span>Clear after {AUTO_CLEAR_HOURS} hours</span>
                <button
                  type="button"
                  role="switch"
                  aria-checked={autoClear}
                  aria-label={`Remove read broadcasts from this computer after ${AUTO_CLEAR_HOURS} hours`}
                  data-testid="broadcast-auto-clear"
                  disabled={!config || savingConfig}
                  onClick={() => setAutoClear(!autoClear)}
                  className={clsx(
                    "relative shrink-0 h-5 w-9 rounded-full transition-colors duration-200",
                    autoClear ? "bg-brand-500" : "bg-[var(--border-strong)]",
                  )}
                >
                  <span
                    className={clsx(
                      "absolute top-0.5 left-0.5 h-4 w-4 rounded-full bg-white shadow transition-transform duration-200",
                      autoClear && "translate-x-4",
                    )}
                  />
                </button>
              </label>
              <Button
                size="sm"
                type="button"
                disabled={counts.total === 0}
                data-testid="broadcast-clear"
                title={
                  counts.total === 0
                    ? "There is no broadcast on this computer to remove"
                    : "Remove every broadcast from this computer. Nothing is sent; everyone else keeps theirs."
                }
                onClick={() => setAsking("all")}
              >
                <Eraser size={15} /> Clear
              </Button>
            </>
          }
        />
        <div className="flex-1 overflow-y-auto px-6 py-4 flex flex-col gap-4">
          <BroadcastComposer
            me={me}
            employees={directory?.employees ?? []}
            departments={directory?.departments ?? []}
            onError={setError}
            onSent={(id) => setSelected(id)}
          />

          {error && (
            <div role="alert" className="rounded-xl border border-danger/25 bg-danger/10 text-danger text-[13px] px-3 py-2 flex items-start gap-2">
              <span className="flex-1">{error}</span>
              <button type="button" title="Dismiss" onClick={() => setError(null)}>
                <X size={14} />
              </button>
            </div>
          )}

          {focusGone && (
            <div
              role="status"
              data-testid="broadcast-removed-notice"
              className="rounded-xl border border-[var(--border)] bg-[var(--surface-2)] text-[13px] text-muted px-3 py-2 flex items-start gap-2"
            >
              <span className="flex-1">
                That broadcast was removed from this computer, so there is nothing to show. Everyone else still has it.
              </span>
              <button type="button" title="Dismiss" onClick={() => setFocusDismissed(focus)}>
                <X size={14} />
              </button>
            </div>
          )}

          <div className="flex items-center gap-2 flex-wrap">
            <div className="flex items-center gap-1" role="tablist" aria-label="Which broadcasts">
              {FILTERS.map((f) => (
                <button
                  key={f.value}
                  type="button"
                  role="tab"
                  aria-selected={filter === f.value}
                  onClick={() => setFilter(f.value)}
                  className={clsx(
                    "h-8 px-3 rounded-lg text-[13px] font-medium transition-colors",
                    filter === f.value
                      ? "bg-brand-500/15 text-brand-500"
                      : "text-[var(--text-muted)] hover:bg-[var(--surface-2)]",
                  )}
                >
                  {f.label}
                </button>
              ))}
            </div>
            <select
              aria-label="Audience"
              value={audience}
              onChange={(e) => setAudience(e.target.value as MessageSource | "any")}
              className="h-8 rounded-lg bg-surface border border-[var(--border)] px-2 text-[13px] text-[var(--text)] outline-none focus:border-brand-500"
            >
              {AUDIENCES.map((a) => (
                <option key={a.value} value={a.value}>
                  {a.label}
                </option>
              ))}
            </select>
            <div className="relative flex-1 min-w-[180px] max-w-[320px] ml-auto">
              <Search size={15} className="absolute left-3 top-[10px] text-faint pointer-events-none" />
              <Input
                className="pl-9"
                placeholder="Search broadcasts"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
              />
            </div>
          </div>

          {loaded && broadcasts.length === 0 ? (
            <EmptyState
              icon={<Megaphone size={40} strokeWidth={1.5} />}
              title="No broadcasts yet"
              description="Broadcasts you send and receive are listed here. Anyone in the organization can send one, to everyone, to departments or to chosen people."
            />
          ) : shown.length === 0 && loaded ? (
            <p className="text-[13px] text-faint px-1 py-6 text-center">No broadcast on this computer matches.</p>
          ) : (
            <ul className="flex flex-col gap-3" data-testid="broadcast-list">
              {shown.map((b) => (
                <li key={b.conversation_id}>
                  <BroadcastCard
                    b={b}
                    me={me}
                    active={b.conversation_id === selected}
                    nameOf={nameOf}
                    onSelect={() => setSelected(b.conversation_id === selected ? null : b.conversation_id)}
                    onReact={(emoji) => react(b, emoji)}
                    onDelete={() => remove(b)}
                    onRemoveForMe={() => setAsking(b)}
                    onReply={() => reply(b)}
                  />
                </li>
              ))}
            </ul>
          )}
        </div>
      </div>

      {asking && (
        <ClearBroadcastsDialog
          counts={asking === "all" ? counts : { total: 1, unread: isUnreadBroadcast(asking) ? 1 : 0 }}
          one={asking === "all" ? undefined : asking.mine ? "your broadcast" : `the broadcast from ${asking.sender_name}`}
          onCancel={() => setAsking(null)}
          onConfirm={confirmRemoval}
        />
      )}

      {current && (
        <StatusPanel
          b={current}
          status={status?.broadcast.conversation_id === current.conversation_id ? status : null}
          onClose={() => setSelected(null)}
        />
      )}
    </div>
  );
}

/* ------------------------------------ card ------------------------------------ */

function BroadcastCard({
  b,
  me,
  active,
  nameOf,
  onSelect,
  onReact,
  onDelete,
  onRemoveForMe,
  onReply,
}: {
  b: BroadcastView;
  me: string | null;
  active: boolean;
  nameOf: (id: string) => string;
  onSelect: () => void;
  onReact: (emoji: string) => void;
  onDelete: () => void;
  onRemoveForMe: () => void;
  onReply: () => void;
}) {
  // Module F4: the sender can correct the text; anyone can read the earlier ones.
  const [editing, setEditing] = useState(false);
  const [history, setHistory] = useState(false);
  const deleted = b.deleted_ms != null;
  const unread = !b.mine && b.unread_count > 0 && !deleted;
  const [picker, setPicker] = useState(false);
  // One reaction per person: this employee's own is highlighted wherever it can be chosen.
  const grouped = useMemo(() => groupReactions(b.reactions, me), [b.reactions, me]);
  const own = myReaction(b.reactions, me);

  return (
    <article
      data-broadcast={b.conversation_id}
      data-unread={unread || undefined}
      className={clsx(
        "rounded-2xl border p-4 flex flex-col gap-2.5 transition-colors",
        active ? "border-brand-500/60 bg-brand-500/5" : "border-[var(--border)] bg-surface",
      )}
    >
      <header className="flex items-center gap-3 min-w-0">
        <Avatar id={b.sender_employee} name={b.sender_name} size={36} />
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2 min-w-0">
            <span className="font-medium text-sm truncate">{b.mine ? "You" : b.sender_name}</span>
            <SourceBadge source={b.source} />
            {unread && <Badge tone="brand">New</Badge>}
          </div>
          <div className="text-[12px] text-faint truncate">
            {when(b.created_ms)} · {audienceLine(b)}
          </div>
        </div>
      </header>

      {deleted ? (
        <p className="text-sm italic text-faint">
          This broadcast was deleted by its sender.
          {b.deletion_targets > 0 && (
            <>
              {" "}
              <DeletionProgress messageId={b.conversation_id} targets={b.deletion_targets} confirmed={b.deletion_confirmed} />
            </>
          )}
        </p>
      ) : (
        editing ? (
          <InlineEditor
            initial={b.text ?? ""}
            onCancel={() => setEditing(false)}
            onSave={async (text) => {
              try {
                // The text of a broadcast is the message that carries its own id.
                await api.messages.edit(b.conversation_id, b.conversation_id, text);
                setEditing(false);
                return null;
              } catch (e) {
                return errorMessage(e);
              }
            }}
          />
        ) : (
          b.text && (
            <p className="text-sm whitespace-pre-wrap break-words">
              {b.text}
              {b.edited_ms != null && (
                <button
                  type="button"
                  data-testid="edited-mark"
                  className="ml-2 text-[11.5px] text-faint hover:underline"
                  title={`Edited ${new Date(b.edited_ms).toLocaleString()} · click for the edit history`}
                  onClick={() => setHistory(true)}
                >
                  (Edited)
                </button>
              )}
            </p>
          )
        )
      )}
      {history && <EditHistoryDialog messageId={b.conversation_id} onClose={() => setHistory(false)} />}

      {!deleted && b.attachments.length > 0 && <BroadcastFiles b={b} />}

      {!deleted && (
        <div className="flex items-center gap-1.5 flex-wrap">
          {grouped.map((g) => (
            <button
              key={g.emoji}
              type="button"
              onClick={() => onReact(g.emoji)}
              title={reactionChipTitle(g, nameOf)}
              aria-pressed={g.mine}
              data-own-reaction={g.mine || undefined}
              className={clsx(
                "h-7 px-2 rounded-full border text-[13px] inline-flex items-center gap-1",
                g.mine ? "border-brand-500/50 bg-brand-500/10" : "border-[var(--border)] hover:bg-[var(--surface-2)]",
              )}
            >
              <span>{g.emoji}</span>
              <span className="text-[12px] text-muted">{g.who.length}</span>
            </button>
          ))}
          <span className="inline-flex items-center gap-0.5 ml-1" aria-label={own ? "Change your reaction" : "React"}>
            {QUICK_REACTIONS.filter((e) => !grouped.some((g) => g.emoji === e)).map((e) => (
              <button
                key={e}
                type="button"
                onClick={() => onReact(e)}
                title={own ? `React with ${e} instead of ${own}` : `React with ${e}`}
                className="h-7 w-7 rounded-lg text-[15px] grid place-items-center opacity-60 hover:opacity-100 hover:bg-[var(--surface-2)]"
              >
                {e}
              </button>
            ))}
            <span className="relative">
              <button
                type="button"
                title={own ? "Choose another reaction" : "More reactions"}
                aria-label={own ? "Choose another reaction" : "More reactions"}
                onClick={() => setPicker((p) => !p)}
                className="h-7 w-7 rounded-lg grid place-items-center text-muted hover:text-[var(--text)] hover:bg-[var(--surface-2)]"
              >
                <SmilePlus size={15} />
              </button>
              {picker && (
                <div className="absolute z-20 left-0 bottom-9">
                  <EmojiPicker
                    onClose={() => setPicker(false)}
                    onPick={(e) => {
                      setPicker(false);
                      // The one already given takes it back; any other takes its place.
                      onReact(e);
                    }}
                  />
                </div>
              )}
            </span>
          </span>
        </div>
      )}

      <footer className="flex items-center gap-2 flex-wrap pt-1">
        {b.mine ? (
          <button
            type="button"
            onClick={onSelect}
            className="inline-flex items-center gap-1.5 text-[12.5px] text-muted hover:text-[var(--text)]"
            title="Show who has it and who has read it"
          >
            <DeliveryIcon b={b} />
            Confirmed on {b.delivered_count} of {b.recipient_count} · read by {b.read_count}
          </button>
        ) : (
          <Button size="sm" variant="ghost" type="button" onClick={onReply} title="Opens your direct conversation with the sender">
            <MessageSquare size={14} /> Reply to {b.sender_name} privately
          </Button>
        )}
        <div className="flex-1" />
        <Button size="sm" variant="ghost" type="button" onClick={onSelect}>
          {active ? "Hide details" : "Details"}
        </Button>
        <Button
          size="sm"
          variant="ghost"
          type="button"
          onClick={onRemoveForMe}
          data-testid="broadcast-remove"
          title="Remove from this computer: nothing is sent, everyone else keeps it"
        >
          <Eraser size={14} /> Remove from this computer
        </Button>
        {b.mine && !deleted && b.text && !editing && (
          <Button
            size="sm"
            variant="ghost"
            type="button"
            onClick={() => setEditing(true)}
            title="Correct the text. Recipients get the new text and can see the earlier one. Files cannot be changed."
          >
            <Pencil size={14} /> Edit
          </Button>
        )}
        {b.mine && !deleted && (
          <Button size="sm" variant="ghost" type="button" onClick={onDelete} title="Delete for everyone">
            <Trash2 size={14} /> Delete for everyone
          </Button>
        )}
      </footer>
    </article>
  );
}

/** The files of a broadcast: each with its own state and progress. */
function BroadcastFiles({ b }: { b: BroadcastView }) {
  const setError = useChatStore((s) => s.setError);
  // Programs cannot be in a broadcast, so everything here may be accepted together.
  // Not what the reader declined or cancelled: that was their answer.
  const waiting = b.mine ? [] : b.attachments.filter((a) => a.state === "remote" || a.state === "failed");
  return (
    <div className="flex flex-col gap-1" data-testid="broadcast-attachments">
      <div className="flex items-center gap-2 text-[12px] text-faint">
        <span>{plural(b.attachments.length, "file")}</span>
        {waiting.length > 1 && (
          <button
            type="button"
            className="inline-flex items-center gap-1 text-brand-500 hover:underline"
            onClick={() => {
              for (const a of waiting)
                api.files.download(a.message_id, a.attachment_id).catch((e) => setError(errorMessage(e)));
            }}
          >
            <Download size={12} /> Accept all {waiting.length}
          </button>
        )}
      </div>
      <div className="flex flex-wrap gap-2 items-start">
        {b.attachments.map((a) => (
          <div key={a.attachment_id} data-attachment={a.name} data-state={a.state} className="min-w-0 max-w-full">
            <AttachmentView a={a} mine={false} senderName={b.sender_name} />
          </div>
        ))}
      </div>
    </div>
  );
}

function DeliveryIcon({ b }: { b: BroadcastView }) {
  if (b.delivered_count === 0) return <Clock size={14} aria-label="Waiting" />;
  if (b.delivered_count < b.recipient_count) return <Check size={14} aria-label="Some have it" />;
  return <CheckCheck size={14} className="text-brand-500" aria-label="Everyone has it" />;
}

/* -------------------------------- status panel -------------------------------- */

function StatusPanel({
  b,
  status,
  onClose,
}: {
  b: BroadcastView;
  status: BroadcastStatus | null;
  onClose: () => void;
}) {
  const recipients = status?.recipients ?? [];
  return (
    <aside
      className="w-[320px] shrink-0 border-l border-base flex flex-col min-h-0"
      aria-label="Broadcast details"
      data-testid="broadcast-status"
    >
      <div className="flex items-center justify-between px-4 pt-5 pb-3 border-b border-base">
        <h2 className="text-sm font-semibold">Broadcast details</h2>
        <button type="button" title="Close" onClick={onClose} className="h-7 w-7 rounded-lg grid place-items-center text-faint hover:text-[var(--text)] hover:bg-[var(--surface-2)]">
          <X size={15} />
        </button>
      </div>
      <div className="px-4 py-3 flex flex-col gap-1.5 text-[13px] border-b border-base">
        <Row label="From" value={b.mine ? `You (${b.sender_name})` : b.sender_name} />
        <Row label="Sent" value={when(b.created_ms)} />
        <Row label="To" value={audienceLine(b)} />
        <Row label="Has it" value={`${b.delivered_count} of ${b.recipient_count} confirmed`} />
        <Row label="Read" value={`${b.read_count} of ${b.recipient_count}`} />
        <p className="text-[11.5px] text-faint pt-1">
          "Confirmed" is what this computer has been told. Someone listed as not confirmed may still have received it
          from another person's computer; this computer has not heard from theirs yet.
        </p>
      </div>
      <ul className="flex-1 overflow-y-auto px-2 py-2">
        {!status && <li className="px-2 py-2 text-[12.5px] text-faint">Loading…</li>}
        {recipients.map((r) => (
          <li key={r.employee_id} className="flex items-center gap-2.5 px-2 py-1.5 rounded-lg" data-recipient={r.employee_id}>
            <Avatar id={r.employee_id} name={r.display_name} size={28} />
            <div className="min-w-0 flex-1">
              <div className="text-[13px] truncate">{r.display_name}</div>
              <div className="text-[11.5px] text-faint break-words">
                {r.read_ms != null
                  ? `Read ${when(r.read_ms)}`
                  : r.delivered_ms != null
                    ? `Has it since ${when(r.delivered_ms)}`
                    : r.connected
                      ? "Connected · not confirmed yet"
                      : "Not confirmed · their computer is not connected to this one"}
              </div>
            </div>
            {r.read_ms != null ? (
              <CheckCheck size={15} className="text-brand-500 shrink-0" aria-label="Read" />
            ) : r.delivered_ms != null ? (
              <Check size={15} className="text-muted shrink-0" aria-label="Has it" />
            ) : (
              <Clock size={15} className="text-faint shrink-0" aria-label="Not confirmed" />
            )}
          </li>
        ))}
      </ul>
    </aside>
  );
}

function Row({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex gap-3">
      <span className="w-14 shrink-0 text-faint">{label}</span>
      <span className="min-w-0 break-words">{value}</span>
    </div>
  );
}
