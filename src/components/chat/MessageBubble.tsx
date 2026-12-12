import { clsx } from "clsx";
import { memo, useState } from "react";
import { Bookmark, Check, CheckCheck, Clock, CornerUpLeft, Forward, MoreHorizontal, Pencil, SmilePlus, Trash2 } from "lucide-react";
import { formatTime } from "../../lib/format";
import { groupReactions, myReaction, reactionChipTitle } from "../../lib/reactions";
import type { MessageRow } from "../../lib/types";
import { EmojiPicker, QUICK_REACTIONS } from "./EmojiPicker";
import { DeletionProgress } from "./DeletionProgress";
import { AttachmentView } from "./AttachmentView";
import { InlineEditor } from "./EditHistory";
import { useSwipeReply } from "./useSwipeReply";

export interface BubbleActions {
  onReply: (m: MessageRow) => void;
  onEdit: (m: MessageRow) => void;
  /** Save the inline edit; resolves to an error text, or null when accepted. */
  onSaveEdit: (m: MessageRow, text: string) => Promise<string | null>;
  onCancelEdit: () => void;
  /** Show the earlier texts of an edited message. */
  onHistory: (m: MessageRow) => void;
  onDelete: (m: MessageRow) => void;
  /**
   * Choose an emoji: a person has one reaction on a message, so it takes the place
   * of their earlier one, and the same emoji again takes it back.
   */
  onReact: (m: MessageRow, emoji: string) => void;
  /** Put the message into Saved Messages, or take it out. */
  onSave: (m: MessageRow) => void;
  /**
   * Open the menu of the message at a place in the window. `selection` is the text
   * selected inside this message at that moment, if any.
   */
  onMenu: (m: MessageRow, at: { x: number; y: number }, selection: string | null) => void;
  onJump: (messageId: string) => void;
}

/**
 * Where a note of one's own is kept. Nobody receives or reads it: the only other
 * places it can be are this employee's other computers.
 */
function NoteReceipt({ m }: { m: MessageRow }) {
  const n = m.delivered_devices;
  switch (m.send_state) {
    case "delivered_all":
      return (
        <span title={`Saved here and on your other computer${n === 1 ? "" : "s"}`}>
          <CheckCheck size={14} />
        </span>
      );
    case "delivered_some":
      return (
        <span title={`Saved here and on ${n} of your other computers; the rest get it when they are reachable`}>
          <Check size={14} />
        </span>
      );
    case "pending":
      return (
        <span title="Saved on this computer. Your other computer gets it when it is reachable">
          <Check size={14} />
        </span>
      );
    default:
      return (
        <span title="Saved on this computer">
          <Check size={14} />
        </span>
      );
  }
}

/** Delivery state of one of our own messages. */
function Receipt({ m, readByOthers }: { m: MessageRow; readByOthers: number }) {
  if (m.lamport <= readByOthers) {
    return (
      <span title="Read" className="text-brand-300">
        <CheckCheck size={14} />
      </span>
    );
  }
  switch (m.send_state) {
    case "delivered_all":
      return (
        <span title={`Delivered to ${m.delivered_devices} device${m.delivered_devices === 1 ? "" : "s"}`}>
          <CheckCheck size={14} />
        </span>
      );
    case "delivered_some":
      return (
        <span title={`Delivered to ${m.delivered_devices} device(s); still waiting for the others`}>
          <Check size={14} />
        </span>
      );
    case "pending":
      return (
        <span title="Waiting on this device until the recipient is reachable">
          <Clock size={13} />
        </span>
      );
    default:
      return (
        <span title="Stored. The recipient has no enrolled device yet.">
          <Check size={14} className="opacity-50" />
        </span>
      );
  }
}

/** The text selected inside `el` right now; `null` when the selection is elsewhere or empty. */
function selectionInside(el: Element | null): string | null {
  const sel = window.getSelection();
  if (!el || !sel || sel.isCollapsed || !sel.anchorNode || !sel.focusNode) return null;
  if (!el.contains(sel.anchorNode) || !el.contains(sel.focusNode)) return null;
  return sel.toString();
}

export const MessageBubble = memo(function MessageBubble({
  m,
  mine,
  me,
  compact,
  highlight,
  readByOthers,
  nameOf,
  actions,
  senderName,
  canModerate = false,
  realNameOf,
  editing = false,
  forwarded,
  canReply = true,
  notes = false,
  recipients,
}: {
  /** Everybody else in the conversation: whose answers a file of ours waits for. */
  recipients?: string[];
  /** Replying is possible here: the message can be swiped to reply. */
  canReply?: boolean;
  /** The conversation is this employee's Notes to Self. */
  notes?: boolean;
  /** For a forwarded message: the line above it ("Forwarded from …"). */
  forwarded?: string;
  /** This message is being edited in place (module F4). */
  editing?: boolean;
  /** Directory name of an employee (never "You"): how mentions are written. */
  realNameOf: (employeeId: string) => string;
  /** Shown above the bubble: the sender, in a group, at the start of their run. */
  senderName?: string;
  /** Group administrator: may delete other people's messages. */
  canModerate?: boolean;
  m: MessageRow;
  mine: boolean;
  me: string;
  /** Follows a message of the same sender closely: tighter spacing. */
  compact: boolean;
  highlight: boolean;
  readByOthers: number;
  nameOf: (employeeId: string) => string;
  actions: BubbleActions;
}) {
  const [picker, setPicker] = useState(false);
  const [pickerUp, setPickerUp] = useState(false);
  const deleted = m.deleted_ms != null;
  const reactions = groupReactions(m.reactions, me);
  // This employee's own reaction: highlighted wherever it can be chosen.
  const own = myReaction(m.reactions, me);
  // Swipe to reply: a message is pulled towards the free side of the conversation.
  const toward = mine ? -1 : 1;
  const swipe = useSwipeReply(canReply && !deleted && !editing, toward, () => actions.onReply(m));
  const { offset, progress, willReply } = swipe.view;

  return (
    <div
      data-mid={m.message_id}
      className={clsx("group relative flex px-5", mine ? "justify-end" : "justify-start", compact ? "mt-0.5" : "mt-3")}
      // Sideways is ours on a touch screen; up and down stays scrolling.
      style={{ touchAction: "pan-y" }}
      {...swipe.handlers}
    >
      {progress > 0 && (
        <span
          aria-hidden
          data-testid="swipe-reply-icon"
          className={clsx(
            "pointer-events-none absolute top-1/2 h-7 w-7 -mt-3.5 rounded-full grid place-items-center border",
            mine ? "right-6" : "left-6",
            willReply
              ? "bg-brand-500 border-brand-500 text-white"
              : "bg-[var(--surface-2)] border-[var(--border-strong)] text-muted",
          )}
          style={{ opacity: Math.min(1, progress * 1.4), transform: `scale(${0.6 + 0.4 * progress})` }}
        >
          <CornerUpLeft size={15} strokeWidth={willReply ? 2.4 : 1.9} />
        </span>
      )}
      <div
        className={clsx(
          "relative max-w-[72%] min-w-0 flex flex-col",
          mine ? "items-end" : "items-start",
          // Let go: back with a short ease. None while the pointer holds it, and
          // none at all for people who asked for less motion (see index.css).
          !swipe.view.active && "transition-transform duration-200 ease-out",
        )}
        style={offset > 0 ? { transform: `translateX(${toward * offset}px)` } : undefined}
        // The message's own menu, in place of the application's Back / Refresh. Not
        // while it is being edited: the text box there keeps the ordinary one.
        onContextMenu={(e) => {
          swipe.cancel();
          if (editing) return;
          e.preventDefault();
          e.stopPropagation();
          // Opened from the keyboard there is no pointer position.
          const r = e.currentTarget.getBoundingClientRect();
          const at =
            e.clientX === 0 && e.clientY === 0
              ? { x: r.left + Math.min(r.width / 2, 24), y: r.top + Math.min(r.height, 24) }
              : { x: e.clientX, y: e.clientY };
          actions.onMenu(m, at, selectionInside(e.currentTarget));
        }}
      >
        {senderName && <span className="ml-3 mb-0.5 text-[11.5px] font-medium text-muted">{senderName}</span>}
        {/* Hover actions */}
        {!deleted && !editing && (
          <div
            // A press on the row of buttons, or in the emoji picker, is not a swipe.
            data-no-swipe
            className={clsx(
              "absolute -top-7 z-10 hidden group-hover:flex items-center gap-0.5 rounded-lg bg-surface border border-[var(--border-strong)] shadow-[var(--shadow)] px-1 py-0.5",
              mine ? "right-2" : "left-2",
              picker && "!flex",
            )}
          >
            {QUICK_REACTIONS.slice(0, 6).map((e) => (
              <button
                key={e}
                type="button"
                title={
                  own === e ? `Your reaction ${e} · click to take it back` : own ? `React ${e} instead of ${own}` : `React ${e}`
                }
                aria-pressed={own === e}
                data-own-reaction={own === e || undefined}
                onClick={() => actions.onReact(m, e)}
                className={clsx(
                  "h-7 w-7 rounded-md text-[15px] grid place-items-center",
                  own === e ? "bg-brand-500/20 ring-1 ring-brand-500/50" : "hover:bg-[var(--surface-2)]",
                )}
              >
                {e}
              </button>
            ))}
            <IconButton
              title={own ? "Choose another reaction" : "More reactions"}
              onClick={() => {
                // Open towards the side of the window that has room for it.
                const at = document.querySelector(`[data-mid="${m.message_id}"]`)?.getBoundingClientRect().top ?? 0;
                setPickerUp(at > window.innerHeight * 0.55);
                setPicker((p) => !p);
              }}
            >
              <SmilePlus size={15} />
            </IconButton>
            <IconButton title="Reply" onClick={() => actions.onReply(m)}>
              <CornerUpLeft size={15} />
            </IconButton>
            <IconButton
              title={m.is_saved ? "Remove from Saved Messages" : "Move to Saved Messages (only on this computer)"}
              onClick={() => actions.onSave(m)}
            >
              <Bookmark size={15} className={m.is_saved ? "fill-warning text-warning" : undefined} />
            </IconButton>
            {mine && (
              <IconButton title={m.text ? "Edit" : "Edit (this message has no text)"} onClick={() => m.text && actions.onEdit(m)}>
                <Pencil size={14} />
              </IconButton>
            )}
            <IconButton
              title={
                notes
                  ? "Delete this note"
                  : mine
                  ? "Delete: for me or for everyone"
                  : canModerate
                    ? "Delete: for me, or for everyone as group administrator"
                    : "Delete for me"
              }
              onClick={() => actions.onDelete(m)}
            >
              <Trash2 size={14} className="text-danger" />
            </IconButton>
            <IconButton
              title="More: forward, mark as unread, copy…"
              onClick={(e) => {
                const r = e.currentTarget.getBoundingClientRect();
                actions.onMenu(
                  m,
                  { x: r.left, y: r.bottom + 4 },
                  selectionInside(document.querySelector(`[data-mid="${m.message_id}"]`)),
                );
              }}
            >
              <MoreHorizontal size={15} />
            </IconButton>
            {picker && (
              <div className={clsx("absolute z-20", pickerUp ? "bottom-9" : "top-9", mine ? "right-0" : "left-0")}>
                <EmojiPicker
                  onClose={() => setPicker(false)}
                  onPick={(e) => {
                    setPicker(false);
                    // The one already given takes it back; any other replaces it.
                    actions.onReact(m, e);
                  }}
                />
              </div>
            )}
          </div>
        )}

        <div
          className={clsx(
            "rounded-2xl px-3.5 py-2 text-[14px] leading-[1.45] transition-shadow",
            mine ? "bg-brand-500 text-white rounded-br-md" : "glass-2 rounded-bl-md",
            highlight && "ring-2 ring-warning",
            deleted && "opacity-70",
          )}
        >
          {forwarded && !deleted && (
            <span
              data-testid="forwarded-mark"
              className={clsx(
                "flex items-center gap-1 mb-1 text-[11.5px] font-medium italic select-none",
                mine ? "text-white/80" : "text-muted",
              )}
            >
              <Forward size={12} />
              {forwarded}
            </span>
          )}
          {m.reply_to && !deleted && (
            <button
              type="button"
              onClick={() => m.reply_to && actions.onJump(m.reply_to)}
              className={clsx(
                "block w-full text-left mb-1.5 pl-2 pr-2 py-1 rounded-md border-l-2 text-[12.5px]",
                mine ? "border-white/70 bg-white/15" : "border-brand-400 bg-[var(--surface-2)]",
              )}
            >
              <span className="block font-medium">{m.reply_sender ? nameOf(m.reply_sender) : "Message"}</span>
              <span className={clsx("block truncate", mine ? "text-white/80" : "text-muted")}>
                {m.reply_text ?? (m.reply_sender ? "This message was deleted" : "Not available on this device")}
              </span>
            </button>
          )}
          {!deleted &&
            m.attachments.map((a) => (
              <AttachmentView
                key={a.attachment_id}
                a={a}
                mine={mine}
                senderName={mine ? "Your other computer" : realNameOf(m.sender_employee)}
                recipients={recipients}
                nameOf={realNameOf}
              />
            ))}
          {deleted ? (
            <span className="italic">
              This message was deleted
              {m.deletion_targets > 0 && (
                <>
                  {" · "}
                  <DeletionProgress messageId={m.message_id} targets={m.deletion_targets} confirmed={m.deletion_confirmed} />
                </>
              )}
            </span>
          ) : editing ? (
            <InlineEditor
              initial={m.text ?? ""}
              tone={mine ? "mine" : "plain"}
              onSave={(text) => actions.onSaveEdit(m, text)}
              onCancel={actions.onCancelEdit}
            />
          ) : m.text ? (
            <span className="selectable whitespace-pre-wrap break-words [overflow-wrap:anywhere]">
              <TextWithMentions text={m.text} names={m.mentions.map(realNameOf)} mine={mine} />
            </span>
          ) : null}
          <span
            className={clsx(
              "float-right ml-3 mt-1.5 flex items-center gap-1 text-[10.5px] leading-none select-none",
              mine ? "text-white/75" : "text-faint",
            )}
          >
            {m.is_saved && !deleted && (
              <span title="In Saved Messages">
                <Bookmark size={10} className="fill-current" />
              </span>
            )}
            {m.edited_ms != null && !deleted && (
              <button
                type="button"
                data-testid="edited-mark"
                className="underline-offset-2 hover:underline"
                title={`Edited ${new Date(m.edited_ms).toLocaleString()} · click for the edit history`}
                onClick={() => actions.onHistory(m)}
              >
                (Edited)
              </button>
            )}
            <span title={new Date(m.created_ms).toLocaleString()}>{formatTime(m.created_ms)}</span>
            {mine && !deleted && (notes ? <NoteReceipt m={m} /> : <Receipt m={m} readByOthers={readByOthers} />)}
          </span>
        </div>

        {reactions.length > 0 && (
          <div className={clsx("flex flex-wrap gap-1 mt-1", mine && "justify-end")}>
            {reactions.map((r) => {
              const iReacted = r.mine;
              return (
                <button
                  key={r.emoji}
                  type="button"
                  title={reactionChipTitle(r, nameOf)}
                  aria-pressed={iReacted}
                  data-own-reaction={iReacted || undefined}
                  onClick={() => actions.onReact(m, r.emoji)}
                  className={clsx(
                    "h-6 px-1.5 rounded-full border text-[12.5px] flex items-center gap-1",
                    iReacted
                      ? "bg-brand-500/15 border-brand-500/40 text-brand-500"
                      : "bg-[var(--surface-2)] border-[var(--border)] text-muted",
                  )}
                >
                  <span>{r.emoji}</span>
                  <span className="text-[11.5px] font-medium">{r.who.length}</span>
                </button>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
});

/** Message text with `@Name` of the mentioned people set apart. */
function TextWithMentions({ text, names, mine }: { text: string; names: string[]; mine: boolean }) {
  // Longest first, so "@Ann Lee" is not cut short by "@Ann".
  const known = names.filter(Boolean).sort((a, b) => b.length - a.length);
  if (!known.length) return <>{text}</>;
  const out: React.ReactNode[] = [];
  let rest = text;
  let key = 0;
  while (rest.length) {
    let at = -1;
    let hit = "";
    for (const n of known) {
      const i = rest.indexOf(`@${n}`);
      if (i >= 0 && (at < 0 || i < at)) {
        at = i;
        hit = `@${n}`;
      }
    }
    if (at < 0) break;
    if (at > 0) out.push(rest.slice(0, at));
    out.push(
      <span key={key++} className={clsx("font-semibold rounded px-0.5", mine ? "bg-white/20" : "text-brand-500 bg-brand-500/10")}>
        {hit}
      </span>,
    );
    rest = rest.slice(at + hit.length);
  }
  if (rest) out.push(rest);
  return <>{out}</>;
}

function IconButton({
  title,
  onClick,
  children,
}: {
  title: string;
  onClick: (e: React.MouseEvent<HTMLButtonElement>) => void;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      title={title}
      aria-label={title}
      onClick={onClick}
      className="h-7 w-7 rounded-md grid place-items-center text-muted hover:text-[var(--text)] hover:bg-[var(--surface-2)]"
    >
      {children}
    </button>
  );
}
