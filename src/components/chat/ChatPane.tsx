import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { EditHistoryDialog } from "./EditHistory";
import { UNKNOWN_EMPLOYEE } from "../../lib/format";
import { ArrowDown, BellOff, BellRing, Download, MailOpen, MoreVertical, Pin, PinOff, Trash2, Users } from "lucide-react";
import { api, errorMessage } from "../../lib/ipc";
import { dayKey, formatDay, plural } from "../../lib/format";
import type { ConversationView, GroupNotice, MessageRow } from "../../lib/types";
import { PRESENCE_LABEL, employeePresence, useChatStore } from "../../stores/chat";
import { useIdentityStore } from "../../stores/identity";
import { Button } from "../ui";
import { SourceBadge } from "./SourceBadge";
import { Avatar, NotesAvatar } from "./Avatar";
import { Composer } from "./Composer";
import { GroupPanel } from "./GroupPanel";
import { MessageBubble, type BubbleActions } from "./MessageBubble";
import { MessageMenu } from "./MessageMenu";
import { ForwardDialog } from "./ForwardDialog";
import { forwardedLabel, messageCopyText, messageMenu, textToCopy } from "../../lib/messageMenu";
import type { MessageMenuItem } from "../../lib/messageMenu";
import { pendingSummary } from "../../lib/fileTransfer";

/** Messages of one sender closer together than this are drawn as a group. */
const GROUP_GAP_MS = 5 * 60_000;
const NEAR_BOTTOM_PX = 120;
const EMPTY: MessageRow[] = [];
const NO_NOTICES: GroupNotice[] = [];

type Item = { kind: "message"; m: MessageRow } | { kind: "notice"; n: GroupNotice };

/** The menu of a message, open at a place in the window. */
interface OpenMenu {
  m: MessageRow;
  at: { x: number; y: number };
  /** The text that was selected inside the message when the menu was asked for. */
  selection: string | null;
  /** When it was opened: what "inside the edit window" is measured against. */
  now: number;
}

/** Put text on the clipboard; false if the WebView would not. */
async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    // Older WebViews, or the window not being in front: the selection-based way.
    const box = document.createElement("textarea");
    box.value = text;
    box.setAttribute("readonly", "");
    box.style.position = "fixed";
    box.style.opacity = "0";
    document.body.appendChild(box);
    box.select();
    let ok = false;
    try {
      ok = document.execCommand("copy");
    } catch {
      ok = false;
    }
    box.remove();
    return ok;
  }
}

/** "Asha added Bob", "You renamed the group to …". `what`: "group" or "channel". */
function noticeText(n: GroupNotice, nameOf: (id: string) => string, what: string): string {
  const actor = nameOf(n.actor);
  const target = n.target ? nameOf(n.target) : "";
  // "You" as an object reads wrong: "Asha added you".
  const object = target === "You" ? "you" : target;
  switch (n.kind) {
    case "created":
      return `${actor} created the ${what} “${n.text ?? ""}”`;
    case "renamed":
      return `${actor} renamed the ${what} to “${n.text ?? ""}”`;
    case "description":
      return `${actor} changed the description`;
    case "permissions":
      return `${actor} changed the group permissions`;
    case "picture":
      return `${actor} changed the ${what} picture`;
    case "picture_removed":
      return `${actor} removed the ${what} picture`;
    case "added":
      return `${actor} added ${object}`;
    case "removed":
      return `${actor} removed ${object}`;
    case "left":
      return `${actor} left the group`;
    case "admin_granted":
      return `${actor} made ${object} an administrator`;
    case "admin_revoked":
      return `${actor} removed ${object} as administrator`;
  }
}

export function ChatPane({ conversation }: { conversation: ConversationView }) {
  const id = conversation.conversation_id;
  const isGroup = conversation.kind === "group";
  // A department channel: several people like a group, but no member management.
  const isChannel = conversation.kind === "channel";
  const isMulti = isGroup || isChannel;
  // This employee's own Notes to Self: nobody else is in it.
  const isNotes = conversation.is_notes;
  const me = useIdentityStore((s) => s.status?.employee_id ?? "");
  const peers = useIdentityStore((s) => s.peers);
  const employees = useIdentityStore((s) => s.directory?.employees);
  const messages = useChatStore((s) => s.messages[id]) ?? EMPTY;
  const hasMore = useChatStore((s) => s.hasMore[id] ?? false);
  const typing = useChatStore((s) => s.typing[id]);
  const group = useChatStore((s) => s.groups[id]);
  const notices = useChatStore((s) => s.notices[id]) ?? NO_NOTICES;
  const focusMessageId = useChatStore((s) => s.focusMessageId);
  const loadOlder = useChatStore((s) => s.loadOlder);
  const clearFocus = useChatStore((s) => s.clearFocus);
  const pruneTyping = useChatStore((s) => s.pruneTyping);
  const setError = useChatStore((s) => s.setError);

  const [replyTo, setReplyTo] = useState<MessageRow | null>(null);
  /** Counts the times Reply was asked for: the text box takes the keyboard each time. */
  const [replyAsked, setReplyAsked] = useState(0);
  const [editing, setEditing] = useState<MessageRow | null>(null);
  const [historyOf, setHistoryOf] = useState<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState<MessageRow | null>(null);
  const [highlight, setHighlight] = useState<string | null>(null);
  const [atBottom, setAtBottom] = useState(true);
  const [panel, setPanel] = useState(false);
  const [menu, setMenu] = useState<OpenMenu | null>(null);
  const [forwarding, setForwarding] = useState<MessageRow | null>(null);
  const [chatMenu, setChatMenu] = useState(false);
  const [confirmDeleteChat, setConfirmDeleteChat] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const noteTimer = useRef<number | undefined>(undefined);
  const editWindowMin = useChatStore((s) => s.editWindowMin);
  const closeChat = useChatStore((s) => s.close);

  const scroller = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const restore = useRef<{ height: number; top: number } | null>(null);
  const loadingOlder = useRef(false);

  const realNameOf = useCallback(
    (employeeId: string) => employees?.find((e) => e.employee_id === employeeId)?.display_name ?? UNKNOWN_EMPLOYEE,
    [employees],
  );
  const nameOf = useCallback(
    (employeeId: string) => (employeeId === me ? "You" : realNameOf(employeeId)),
    [realNameOf, me],
  );

  // Everybody else in the conversation: whose answers a file sent here waits for.
  const recipients = useMemo(
    () =>
      isNotes
        ? []
        : (isGroup && group ? group.members.map((m) => m.employee_id) : conversation.members).filter((m) => m !== me),
    [isNotes, isGroup, group, conversation.members, me],
  );
  // Files other people offered here that nobody has answered on this computer.
  const pendingFiles = useMemo(
    () =>
      messages
        .filter((m) => m.deleted_ms == null && m.sender_employee !== me)
        .flatMap((m) => m.attachments.filter((a) => a.state === "remote").map((a) => ({ a, sender: m.sender_employee }))),
    [messages, me],
  );
  const acceptAll = () => {
    for (const { a } of pendingFiles)
      void api.files.download(a.message_id, a.attachment_id).catch((e) => setError(errorMessage(e)));
  };

  // A different conversation: forget per-conversation UI state, start at the bottom.
  useEffect(() => {
    setReplyTo(null);
    setEditing(null);
    setConfirmDelete(null);
    setPanel(false);
    setMenu(null);
    setForwarding(null);
    setChatMenu(false);
    setConfirmDeleteChat(false);
    stick.current = true;
    setAtBottom(true);
  }, [id]);

  // Messages and, in a group, the changes to it, in one timeline. While older
  // messages are still to be loaded, notices older than the first loaded message
  // are held back so they do not pile up at the top.
  const items = useMemo<Item[]>(() => {
    const out: Item[] = messages.map((m) => ({ kind: "message", m }));
    if (isMulti) {
      const floor = hasMore && messages.length ? messages[0].lamport : 0;
      for (const n of notices) if (n.lamport >= floor) out.push({ kind: "notice", n });
      const key = (i: Item) => (i.kind === "message" ? [i.m.lamport, i.m.created_ms] : [i.n.lamport, i.n.created_ms]);
      out.sort((a, b) => {
        const [la, ta] = key(a);
        const [lb, tb] = key(b);
        return la - lb || ta - tb;
      });
    }
    return out;
  }, [messages, notices, isMulti, hasMore]);

  // Keep the view pinned to the newest message, or exactly where it was after
  // older messages were added above.
  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el) return;
    if (restore.current) {
      el.scrollTop = restore.current.top + (el.scrollHeight - restore.current.height);
      restore.current = null;
    } else if (stick.current) {
      el.scrollTop = el.scrollHeight;
    }
  }, [items, id, typing]);

  const onScroll = () => {
    const el = scroller.current;
    if (!el) return;
    const fromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
    stick.current = fromBottom < NEAR_BOTTOM_PX;
    setAtBottom(stick.current);
    if (el.scrollTop < 80 && hasMore && !loadingOlder.current) {
      loadingOlder.current = true;
      restore.current = { height: el.scrollHeight, top: el.scrollTop };
      void loadOlder(id).finally(() => {
        loadingOlder.current = false;
      });
    }
  };

  const toBottom = () => {
    const el = scroller.current;
    if (el) el.scrollTo({ top: el.scrollHeight, behavior: "smooth" });
  };

  // Jump to a message (search result, saved message, reply quote).
  const jump = useCallback((messageId: string) => {
    const el = scroller.current?.querySelector<HTMLElement>(`[data-mid="${messageId}"]`);
    if (!el) return false;
    stick.current = false;
    el.scrollIntoView({ block: "center", behavior: "smooth" });
    setHighlight(messageId);
    window.setTimeout(() => setHighlight((h) => (h === messageId ? null : h)), 2200);
    return true;
  }, []);

  useEffect(() => {
    if (!focusMessageId || !messages.length) return;
    if (jump(focusMessageId)) clearFocus();
    else if (hasMore && !loadingOlder.current) {
      // Not in the loaded window yet: page back until it is.
      loadingOlder.current = true;
      void loadOlder(id).finally(() => {
        loadingOlder.current = false;
      });
    } else if (!hasMore) clearFocus();
  }, [focusMessageId, messages, hasMore, id, jump, loadOlder, clearFocus]);

  // Reading: the conversation is open and the window is in front.
  const unread = conversation.unread_count;
  const member = conversation.i_am_member;
  useEffect(() => {
    const mark = () => {
      if (member && unread > 0 && document.hasFocus() && document.visibilityState === "visible") {
        void api.conversations.markRead(id).catch((e) => setError(errorMessage(e)));
      }
    };
    mark();
    window.addEventListener("focus", mark);
    return () => window.removeEventListener("focus", mark);
  }, [id, unread, member, setError]);

  // Typing indicators expire on their own if the "stopped" signal is lost.
  const typists = useMemo(() => Object.keys(typing ?? {}).filter((e) => e !== me), [typing, me]);
  useEffect(() => {
    if (!typists.length) return;
    const t = window.setInterval(pruneTyping, 1000);
    return () => window.clearInterval(t);
  }, [typists.length, pruneTyping]);

  const actions: BubbleActions = useMemo(
    () => ({
      // From the row of buttons, the menu, or a swipe of the message.
      onReply: (m) => {
        setEditing(null);
        setReplyTo(m);
        setReplyAsked((n) => n + 1);
      },
      onEdit: (m) => {
        setReplyTo(null);
        setEditing(m);
      },
      // Saved from the editor inside the bubble. The composer keeps whatever is
      // being typed there.
      onSaveEdit: async (m, text) => {
        try {
          await api.messages.edit(id, m.message_id, text);
          setEditing(null);
          return null;
        } catch (e) {
          return errorMessage(e);
        }
      },
      onCancelEdit: () => setEditing(null),
      onHistory: (m) => setHistoryOf(m.message_id),
      onDelete: (m) => setConfirmDelete(m),
      onReact: (m, emoji, remove) => {
        void api.messages.react(id, m.message_id, emoji, remove).catch((e) => setError(errorMessage(e)));
      },
      onSave: (m) => {
        void (m.is_saved ? api.saved.remove(m.message_id) : api.saved.add(m.message_id)).catch((e) =>
          setError(errorMessage(e)),
        );
      },
      onMenu: (m, at, selection) => {
        setMenu({ m, at, selection, now: Date.now() });
        // The organization may have changed the limit since the list was loaded.
        void api.messages
          .editWindow()
          .then((n) => useChatStore.setState({ editWindowMin: n }))
          .catch(() => {});
      },
      onJump: (messageId) => {
        jump(messageId);
      },
    }),
    [id, jump, setError],
  );

  // Escape ends reply mode wherever the keyboard is. The text box does it itself;
  // elsewhere it must not also close the conversation (`MessagesView`), and an open
  // menu or dialog takes its own Escape first.
  const overlay =
    menu != null || forwarding != null || chatMenu || confirmDeleteChat || confirmDelete != null || historyOf != null;
  useEffect(() => {
    if (!replyTo || overlay || editing) return;
    const key = (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (e.key !== "Escape" || tag === "TEXTAREA" || tag === "INPUT") return;
      e.stopPropagation();
      setReplyTo(null);
    };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  }, [replyTo, overlay, editing]);

  const presence = employeePresence(peers, conversation.peer_employee);
  const iAmAdmin = group?.my_role === "admin";
  // From the live connection list, so it changes the moment someone connects.
  const othersReachable = conversation.members.some(
    (m) => m !== me && peers.some((p) => p.info.employee_id === m),
  );
  const subtitle = isNotes
    ? "Only you can see this"
    : isChannel
    ? !member
      ? "You are no longer in this department"
      : `${conversation.department_name ?? "Department"} · ${plural(conversation.members.length, "member")} from the directory${
          othersReachable ? "" : " · nobody else is reachable right now"
        }`
    : isGroup
    ? !member
      ? "You are no longer a member"
      : `${plural(group?.members.length ?? conversation.members.length, "member")}${
          othersReachable ? "" : " · nobody else is reachable right now"
        }`
    : presence === "offline"
      ? "Offline: messages wait on this device until they are reachable"
      : PRESENCE_LABEL[presence];

  // Why the composer is closed, if it is.
  const closed = !member
    ? isChannel
      ? "You are no longer in this channel's department. The messages you already have stay readable."
      : "You are no longer a member of this group. Its earlier messages stay readable."
    : isGroup && group && !group.permissions.allow_member_post && !iAmAdmin
      ? "Only administrators can post in this group."
      : null;

  const say = useCallback((text: string) => {
    setNote(text);
    window.clearTimeout(noteTimer.current);
    noteTimer.current = window.setTimeout(() => setNote(null), 1800);
  }, []);
  useEffect(() => () => window.clearTimeout(noteTimer.current), []);
  const closeMenu = useCallback(() => setMenu(null), []);
  // A press anywhere outside the chat menu closes it.
  useEffect(() => {
    if (!chatMenu) return;
    const away = (e: Event) => {
      if (!(e.target instanceof Element) || !e.target.closest("[data-chat-menu]")) setChatMenu(false);
    };
    window.addEventListener("pointerdown", away, true);
    return () => window.removeEventListener("pointerdown", away, true);
  }, [chatMenu]);

  // The entries of the open menu: all eight, each usable or saying why not.
  const menuEntries = useMemo(
    () =>
      menu
        ? messageMenu({
            deleted: menu.m.deleted_ms != null,
            mine: menu.m.sender_employee === me,
            notes: isNotes,
            hasText: !!menu.m.text,
            saved: menu.m.is_saved,
            member,
            canPost: closed == null,
            createdMs: menu.m.created_ms,
            editWindowMin,
            now: menu.now,
          })
        : [],
    [menu, me, member, closed, editWindowMin, isNotes],
  );

  const pick = (item: MessageMenuItem) => {
    if (!menu) return;
    const { m, selection } = menu;
    setMenu(null);
    const failed = (e: unknown) => setError(errorMessage(e));
    switch (item) {
      case "reply":
        actions.onReply(m);
        break;
      case "forward":
        setForwarding(m);
        break;
      case "edit":
        actions.onEdit(m);
        break;
      case "unread":
        // Leaving the conversation: while it is open it counts as being read.
        closeChat();
        void api.messages.markUnread(m.message_id).catch(failed);
        break;
      case "save":
        void (m.is_saved ? api.saved.remove(m.message_id) : api.saved.add(m.message_id))
          .then(() => say(m.is_saved ? "Removed from Saved Messages" : "Moved to Saved Messages"))
          .catch(failed);
        break;
      case "copy_message":
        void copyText(
          messageCopyText({
            sender: realNameOf(m.sender_employee),
            when: new Date(m.created_ms).toLocaleString([], { dateStyle: "medium", timeStyle: "short" }),
            text: m.text,
            files: m.attachments.map((a) => a.name),
          }),
        ).then((ok) => (ok ? say("Message copied") : setError("The message could not be copied to the clipboard.")));
        break;
      case "copy_text":
        void copyText(textToCopy(m.text, selection)).then((ok) =>
          ok
            ? say(selection?.trim() ? "Selected text copied" : "Text copied")
            : setError("The text could not be copied to the clipboard."),
        );
        break;
      case "delete":
        setConfirmDelete(m);
        break;
    }
  };

  const mentionable = useMemo(
    () =>
      isChannel
        ? conversation.members
            .filter((m) => m !== me)
            .map((m) => ({ employee_id: m, display_name: realNameOf(m), role: "member" as const }))
        : isGroup
          ? (group?.members ?? []).filter((m) => m.employee_id !== me)
          : [],
    [isChannel, isGroup, group, me, conversation.members, realNameOf],
  );

  let prev: MessageRow | undefined;

  return (
    <div className="flex-1 min-w-0 flex">
      <section className="flex-1 min-w-0 flex flex-col relative">
        <header className="h-[64px] shrink-0 px-5 flex items-center gap-3 border-b border-base">
          <button
            type="button"
            disabled={!isMulti}
            onClick={() => setPanel((p) => !p)}
            title={isGroup ? "Group details" : isChannel ? "Channel details" : undefined}
            className="flex-1 min-w-0 flex items-center gap-3 text-left rounded-xl disabled:cursor-default"
          >
            {isNotes ? (
              <NotesAvatar />
            ) : (
              <Avatar
                id={conversation.peer_employee ?? id}
                name={conversation.display_title}
                image={conversation.avatar}
                presence={isMulti ? undefined : presence}
              />
            )}
            <span className="flex-1 min-w-0">
              <span className="flex items-center gap-2">
                <span className="min-w-0 text-[15px] font-semibold truncate">{conversation.display_title}</span>
                <SourceBadge source={conversation.source} />
              </span>
              <span className="block text-[12px] text-muted truncate">
                {conversation.peer_employee && <span className="text-faint">{conversation.peer_employee} · </span>}
                {subtitle}
              </span>
            </span>
          </button>
          {isMulti && (
            <HeaderButton
              title={isChannel ? "Members and channel details" : "Members and group details"}
              onClick={() => setPanel((p) => !p)}
              active={panel}
            >
              <Users size={18} />
            </HeaderButton>
          )}
          {/* Notes to Self are always first, never notify, are never unread and cannot
              be deleted as a chat: none of these controls has anything to do there. */}
          {!isNotes && (
          <>
          <HeaderButton
            title={conversation.is_pinned ? "Unpin" : "Pin to the top (this device)"}
            onClick={() =>
              void api.conversations.setPinned(id, !conversation.is_pinned).catch((e) => setError(errorMessage(e)))
            }
          >
            {conversation.is_pinned ? <PinOff size={18} /> : <Pin size={18} />}
          </HeaderButton>
          <HeaderButton
            title={
              conversation.is_muted
                ? "Unmute notifications"
                : isMulti
                  ? "Mute notifications (this device; mentions still notify)"
                  : "Mute notifications (this device)"
            }
            onClick={() =>
              void api.conversations.setMuted(id, !conversation.is_muted).catch((e) => setError(errorMessage(e)))
            }
          >
            {conversation.is_muted ? <BellOff size={18} /> : <BellRing size={18} />}
          </HeaderButton>
          <span className="relative" data-chat-menu>
            <HeaderButton title="More: mark as unread, delete chat" onClick={() => setChatMenu((o) => !o)} active={chatMenu}>
              <MoreVertical size={18} />
            </HeaderButton>
            {chatMenu && (
              <>
                <div
                  role="menu"
                  aria-label="Chat menu"
                  data-testid="chat-menu"
                  onKeyDown={(e) => {
                    if (e.key === "Escape") {
                      e.stopPropagation();
                      setChatMenu(false);
                    }
                  }}
                  className="absolute right-0 top-10 z-40 min-w-[200px] rounded-xl p-1 border border-[var(--border-strong)] shadow-[var(--shadow)]"
                  style={{ background: "var(--surface-solid)" }}
                >
                  <button
                    type="button"
                    role="menuitem"
                    autoFocus
                    onClick={() => {
                      setChatMenu(false);
                      // Leaving the conversation: while it is open it counts as being read.
                      closeChat();
                      void api.conversations.markUnread(id, true).catch((e) => setError(errorMessage(e)));
                    }}
                    className="w-full h-9 px-3 flex items-center gap-2.5 rounded-lg text-[13px] text-left outline-none hover:bg-brand-500/10 focus:bg-brand-500/10"
                  >
                    <MailOpen size={15} strokeWidth={1.9} /> Mark as unread
                  </button>
                  <button
                    type="button"
                    role="menuitem"
                    onClick={() => {
                      setChatMenu(false);
                      setConfirmDeleteChat(true);
                    }}
                    className="w-full h-9 px-3 flex items-center gap-2.5 rounded-lg text-[13px] text-left outline-none text-danger hover:bg-danger/10 focus:bg-danger/10"
                  >
                    <Trash2 size={15} strokeWidth={1.9} /> Delete chat
                  </button>
                </div>
              </>
            )}
          </span>
          </>
          )}
        </header>

        <div ref={scroller} onScroll={onScroll} className="flex-1 min-h-0 overflow-y-auto overflow-x-hidden pb-3">
          {hasMore ? (
            <div className="py-3 text-center text-[12px] text-faint">Loading earlier messages…</div>
          ) : (
            <div className="py-4 text-center text-[12px] text-faint">
              {isNotes
                ? items.length
                  ? "Beginning of your notes"
                  : "No notes yet. Write text, paste a link or drop a file here to keep it for yourself."
                : items.length
                  ? "Beginning of the conversation"
                  : `No messages yet. Say hello to ${conversation.display_title}.`}
            </div>
          )}
          {items.map((item) => {
            if (item.kind === "notice") {
              prev = undefined; // a notice breaks a run of bubbles
              return (
                <div key={item.n.id} className="mt-3 flex justify-center px-5">
                  <span
                    className="px-3 py-0.5 rounded-full text-[11.5px] text-muted bg-[var(--surface-2)] border border-[var(--border)] text-center"
                    title={new Date(item.n.created_ms).toLocaleString()}
                  >
                    {noticeText(item.n, nameOf, isChannel ? "channel" : "group")}
                  </span>
                </div>
              );
            }
            const m = item.m;
            const before = prev;
            prev = m;
            const newDay = !before || dayKey(before.created_ms) !== dayKey(m.created_ms);
            const compact =
              !newDay &&
              !!before &&
              before.sender_employee === m.sender_employee &&
              m.created_ms - before.created_ms < GROUP_GAP_MS;
            const mine = m.sender_employee === me;
            return (
              <div key={m.message_id}>
                {newDay && (
                  <div className="mt-4 mb-1 flex justify-center">
                    <span className="px-3 py-0.5 rounded-full glass-2 text-[11.5px] text-muted">
                      {formatDay(m.created_ms)}
                    </span>
                  </div>
                )}
                <MessageBubble
                  m={m}
                  mine={mine}
                  me={me}
                  compact={compact}
                  highlight={highlight === m.message_id}
                  readByOthers={isNotes ? 0 : conversation.read_by_others}
                  notes={isNotes}
                  canReply={closed == null}
                  recipients={recipients}
                  nameOf={nameOf}
                  realNameOf={realNameOf}
                  senderName={isMulti && !mine && !compact ? realNameOf(m.sender_employee) : undefined}
                  canModerate={isGroup && iAmAdmin && member}
                  actions={actions}
                  editing={editing?.message_id === m.message_id}
                  forwarded={
                    m.forwarded_from_employee
                      ? forwardedLabel(
                          employees?.find((e) => e.employee_id === m.forwarded_from_employee)?.display_name ?? null,
                          m.forwarded_from_name,
                          m.forwarded_from_employee === me,
                        )
                      : undefined
                  }
                />
              </div>
            );
          })}
          {typists.length > 0 && (
            <div className="px-5 mt-3 flex items-center gap-2 text-[12.5px] text-muted">
              <span className="flex gap-1">
                {[0, 1, 2].map((d) => (
                  <span
                    key={d}
                    className="h-1.5 w-1.5 rounded-full bg-[var(--text-faint)] animate-bounce"
                    style={{ animationDelay: `${d * 150}ms` }}
                  />
                ))}
              </span>
              {typists.map(nameOf).join(", ")} {typists.length === 1 ? "is" : "are"} typing
            </div>
          )}
        </div>

        {!atBottom && (
          <button
            type="button"
            title="Newest messages"
            onClick={toBottom}
            className="absolute right-6 bottom-[104px] h-9 w-9 rounded-full bg-surface border border-[var(--border-strong)] shadow-[var(--shadow)] grid place-items-center text-muted hover:text-[var(--text)]"
          >
            <ArrowDown size={17} />
            {unread > 0 && (
              <span className="absolute -top-1.5 -right-1.5 h-4 min-w-4 px-1 rounded-full bg-brand-500 text-white text-[10px] font-semibold grid place-items-center">
                {unread}
              </span>
            )}
          </button>
        )}

        {/* Several requests waiting: one button for all of them. Each keeps its own. */}
        {pendingFiles.length > 1 && (
          <div className="px-4 pt-2" data-testid="pending-files">
            <div className="rounded-xl glass-2 px-3 py-2 flex items-center gap-2 text-[12.5px]">
              <Download size={15} className="shrink-0 text-brand-500" />
              <span className="flex-1 min-w-0 truncate">
                {pendingSummary(
                  pendingFiles.map((p) => p.sender),
                  realNameOf,
                )}
                <span className="text-faint"> · nothing is fetched until you accept</span>
              </span>
              <button
                type="button"
                onClick={acceptAll}
                className="h-7 px-2.5 rounded-lg bg-brand-500 text-white text-[12px] font-medium hover:bg-brand-600"
              >
                Accept all {pendingFiles.length}
              </button>
            </div>
          </div>
        )}

        {closed ? (
          <div className="px-4 pb-4 pt-2">
            <div className="rounded-2xl glass-2 px-4 py-3 text-center text-[13px] text-muted">{closed}</div>
          </div>
        ) : (
          <Composer
            conversationId={id}
            replyTo={replyTo}
            editing={null}
            nameOf={nameOf}
            mentionable={mentionable}
            notes={isNotes}
            focusKey={replyAsked}
            onClearReply={() => setReplyTo(null)}
            onClearEdit={() => setEditing(null)}
            onSent={() => {
              stick.current = true;
            }}
          />
        )}

        {historyOf && <EditHistoryDialog messageId={historyOf} onClose={() => setHistoryOf(null)} />}

        {menu && (
          <MessageMenu at={menu.at} entries={menuEntries} saved={menu.m.is_saved} onPick={pick} onClose={closeMenu} />
        )}

        {forwarding && <ForwardDialog message={forwarding} onClose={() => setForwarding(null)} />}

        <div
          role="status"
          aria-live="polite"
          data-testid="chat-note"
          className={
            "absolute left-1/2 -translate-x-1/2 bottom-[112px] z-30 pointer-events-none rounded-full px-3.5 py-1.5 text-[12.5px] border border-[var(--border-strong)] shadow-[var(--shadow)] transition-opacity duration-200 " +
            (note ? "opacity-100" : "opacity-0")
          }
          style={{ background: "var(--surface-solid)" }}
        >
          {note ?? ""}
        </div>

        {confirmDeleteChat && (
          <div
            className="absolute inset-0 z-40 grid place-items-center bg-black/30"
            onClick={() => setConfirmDeleteChat(false)}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                e.stopPropagation();
                setConfirmDeleteChat(false);
              }
            }}
          >
            <div
              role="dialog"
              aria-label="Delete chat"
              data-testid="delete-chat-dialog"
              className="w-[460px] rounded-2xl bg-surface border border-[var(--border-strong)] shadow-[var(--shadow)] p-5"
              onClick={(e) => e.stopPropagation()}
            >
              <h3 className="text-[15px] font-semibold">Delete this chat from this computer?</h3>
              <div className="mt-3 flex flex-col gap-2 text-[13px] text-muted">
                <p>
                  <span className="text-[var(--text)] font-medium">
                    This only removes the chat with {conversation.display_title} from this computer.
                  </span>{" "}
                  {isMulti ? "The other members keep" : `${conversation.display_title} keeps`} their copy with every
                  message, and nothing is sent to them.
                </p>
                {isMulti && (
                  <p>
                    You stay a member of this {isChannel ? "channel" : "group"}: deleting the chat is not leaving it.
                  </p>
                )}
                <p>
                  The messages in it now cannot be brought back on this computer. When a new message arrives, the chat
                  returns to your list showing only the new messages. Messages you moved to Saved Messages stay there.
                </p>
              </div>
              <div className="mt-5 flex justify-end gap-2">
                <Button variant="ghost" autoFocus onClick={() => setConfirmDeleteChat(false)}>
                  Cancel
                </Button>
                <Button
                  variant="danger"
                  onClick={() => {
                    setConfirmDeleteChat(false);
                    closeChat();
                    void api.conversations.delete(id).catch((e) => setError(errorMessage(e)));
                  }}
                >
                  <Trash2 size={15} /> Delete chat
                </Button>
              </div>
            </div>
          </div>
        )}

        {confirmDelete && (
          <div className="absolute inset-0 z-40 grid place-items-center bg-black/30" onClick={() => setConfirmDelete(null)}>
            <div
              className="w-[440px] rounded-2xl bg-surface border border-[var(--border-strong)] shadow-[var(--shadow)] p-5"
              onClick={(e) => e.stopPropagation()}
            >
              <h3 className="text-[15px] font-semibold">{isNotes ? "Delete this note" : "Delete this message"}</h3>
              <p className="mt-3 text-[13px] rounded-lg glass-2 px-3 py-2 truncate">
                {confirmDelete.deleted_ms != null
                  ? "This message was deleted"
                  : confirmDelete.text || (confirmDelete.attachments.length ? "📎 File" : "")}
              </p>
              {isNotes ? (
                // Nobody else has a note, so there is one kind of deletion: it is gone,
                // here and on this employee's other computers.
                <div className="mt-4" data-testid="delete-note-dialog">
                  <p className="text-[12.5px] text-muted">
                    The note and its files are removed from this computer, and from your other computers when they are
                    next on the network. It cannot be brought back.
                  </p>
                  <div className="mt-4 flex justify-end gap-2">
                    <Button variant="ghost" autoFocus onClick={() => setConfirmDelete(null)}>
                      Cancel
                    </Button>
                    <Button
                      variant="danger"
                      onClick={() => {
                        const m = confirmDelete;
                        setConfirmDelete(null);
                        void api.messages.delete(id, m.message_id).catch((e) => setError(errorMessage(e)));
                      }}
                    >
                      <Trash2 size={15} /> Delete
                    </Button>
                  </div>
                </div>
              ) : (
              <>
              <div className="mt-4 flex flex-col gap-2.5" data-testid="delete-dialog">
                <div className="rounded-xl border border-[var(--border)] p-3">
                  <div className="flex items-center justify-between gap-3">
                    <span className="text-[13.5px] font-medium">Delete for me</span>
                    <Button
                      size="sm"
                      onClick={() => {
                        const m = confirmDelete;
                        setConfirmDelete(null);
                        void api.messages.deleteForMe(m.message_id).catch((e) => setError(errorMessage(e)));
                      }}
                    >
                      Delete for me
                    </Button>
                  </div>
                  <p className="mt-1 text-[12.5px] text-muted">
                    Removes it from this computer's view only. Nothing is sent: everyone else still has it, and it
                    cannot be brought back here.
                  </p>
                </div>
                {/* A message already deleted for everyone can only be taken out of this view. */}
                {confirmDelete.deleted_ms == null &&
                  (confirmDelete.sender_employee === me || (isGroup && iAmAdmin && member)) && (
                  <div className="rounded-xl border border-danger/25 p-3">
                    <div className="flex items-center justify-between gap-3">
                      <span className="text-[13.5px] font-medium">
                        Delete for everyone
                        {confirmDelete.sender_employee !== me && " (as group administrator)"}
                      </span>
                      <Button
                        size="sm"
                        variant="danger"
                        onClick={() => {
                          const m = confirmDelete;
                          setConfirmDelete(null);
                          void api.messages.delete(id, m.message_id).catch((e) => setError(errorMessage(e)));
                        }}
                      >
                        Delete for everyone
                      </Button>
                    </div>
                    <p className="mt-1 text-[12.5px] text-muted">
                      Removes its text and files on each computer as that computer receives the deletion. A computer
                      that is off keeps it until it is back on the network; afterwards you can see here which have
                      confirmed. Copies someone saved elsewhere cannot be removed.
                    </p>
                  </div>
                )}
              </div>
              <div className="mt-4 flex justify-end">
                <Button variant="ghost" onClick={() => setConfirmDelete(null)}>
                  Cancel
                </Button>
              </div>
              </>
              )}
            </div>
          </div>
        )}
      </section>
      {isMulti && panel && group && <GroupPanel info={group} onClose={() => setPanel(false)} />}
    </div>
  );
}

function HeaderButton({
  title,
  onClick,
  active,
  children,
}: {
  title: string;
  onClick: () => void;
  active?: boolean;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      title={title}
      aria-label={title}
      aria-pressed={active}
      onClick={onClick}
      className={
        "h-9 w-9 rounded-xl grid place-items-center hover:text-[var(--text)] hover:bg-[var(--surface-2)] " +
        (active ? "text-brand-500 bg-brand-500/10" : "text-muted")
      }
    >
      {children}
    </button>
  );
}
