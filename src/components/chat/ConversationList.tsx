import { clsx } from "clsx";
import { useCallback, useEffect, useMemo, useState } from "react";
import { useNavigate } from "react-router";
import {
  BellOff,
  BellRing,
  Check,
  Download,
  Forward,
  Mail,
  MailOpen,
  MoreHorizontal,
  Pin,
  PinOff,
  Search,
  SquarePen,
  Trash2,
  Users,
  X,
} from "lucide-react";
import { api, errorMessage } from "../../lib/ipc";
import { UNKNOWN_EMPLOYEE, formatListTime, plural } from "../../lib/format";
import type { ConversationView, MessageSource, SearchHit } from "../../lib/types";
import { employeePresence, useChatStore } from "../../stores/chat";
import { useIdentityStore } from "../../stores/identity";
import { Button, Input } from "../ui";
import { PopupMenu } from "../ui/PopupMenu";
import { Avatar, NotesAvatar, PresenceMenu } from "./Avatar";
import {
  CHIPS,
  CHIP_LABELS,
  MESSAGE_SEARCH_MIN,
  chipCounts,
  conversationsFor,
  emptyText,
  isUnread,
  previewLine,
  rowPreview,
  searchConversations,
  unreadMarker,
} from "../../lib/chatList";
import { closesOpenChat, hasRowMenu, rowMenuAnchor, rowMenuEntries } from "../../lib/chatRowMenu";
import type { RowMenuItem } from "../../lib/chatRowMenu";
import { SECTION_TITLES, chipPath } from "../../lib/navigation";
import type { ChatSection } from "../../lib/navigation";
import { SourceBadge, sourceOfKind } from "./SourceBadge";
import { NewChannelForm } from "./NewChannelForm";
import { SavedList } from "./SavedList";
import { DeleteChatDialog } from "./DeleteChatDialog";

/** The picture of each entry of a row's menu, by what it would do now. */
function rowMenuIcon(id: RowMenuItem, c: ConversationView) {
  const props = { size: 15, strokeWidth: 1.9 } as const;
  switch (id) {
    case "read":
      return isUnread(c) ? <Mail {...props} /> : <MailOpen {...props} />;
    case "pin":
      return c.is_pinned ? <PinOff {...props} /> : <Pin {...props} />;
    case "mute":
      return c.is_muted ? <BellRing {...props} /> : <BellOff {...props} />;
    case "delete":
      return <Trash2 {...props} />;
  }
}

/** Render an FTS snippet: matched words sit between U+0001 and U+0002. */
function Snippet({ text }: { text: string }) {
  const parts = text.split(/[\u0001\u0002]/);
  return (
    <>
      {parts.map((p, i) =>
        i % 2 === 1 ? (
          <mark key={i} className="bg-warning/30 text-inherit rounded-sm px-0.5">
            {p}
          </mark>
        ) : (
          <span key={i}>{p}</span>
        ),
      )}
    </>
  );
}

/**
 * The list beside a conversation (docs/11 §7). `section` is the place of the rail
 * it is shown for; `filter` is what of the list that place shows: for Chats the
 * chip (`all` | `unread` | `direct`), otherwise `groups`, `channels` or `saved`.
 */
export function ConversationList({ section, filter }: { section: ChatSection; filter: string }) {
  const conversations = useChatStore((s) => s.conversations);
  const activeId = useChatStore((s) => s.activeId);
  const saved = useChatStore((s) => s.saved);
  const typing = useChatStore((s) => s.typing);
  const open = useChatStore((s) => s.open);
  const openDm = useChatStore((s) => s.openDm);
  const loadSaved = useChatStore((s) => s.loadSaved);
  const setError = useChatStore((s) => s.setError);
  const closeChat = useChatStore((s) => s.close);
  const markUnread = useChatStore((s) => s.markUnread);
  const markRead = useChatStore((s) => s.markRead);
  const setPinned = useChatStore((s) => s.setPinned);
  const setMuted = useChatStore((s) => s.setMuted);
  const deleteChat = useChatStore((s) => s.deleteChat);
  const me = useIdentityStore((s) => s.status?.employee_id ?? "");
  const peers = useIdentityStore((s) => s.peers);
  const employees = useIdentityStore((s) => s.directory?.employees);

  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<SearchHit[] | null>(null);
  // The menu of a row: which conversation, and where in the window.
  const [menu, setMenu] = useState<{ id: string; at: { x: number; y: number } } | null>(null);
  const closeMenu = useCallback(() => setMenu(null), []);
  const [confirmDelete, setConfirmDelete] = useState<ConversationView | null>(null);
  const [picking, setPicking] = useState(false);
  const [personFilter, setPersonFilter] = useState("");
  const [groupMode, setGroupMode] = useState(false);
  const [groupName, setGroupName] = useState("");
  const [groupDesc, setGroupDesc] = useState("");
  const [selected, setSelected] = useState<string[]>([]);
  const [shareHistory, setShareHistory] = useState(false);
  const [creating, setCreating] = useState(false);
  const createGroup = useChatStore((s) => s.createGroup);
  const navigate = useNavigate();
  const [channelMode, setChannelMode] = useState(false);
  // The channel permission, as the signed directory on this computer states it.
  const canCreateChannel = useIdentityStore(
    (s) => s.directory?.channel_grants.some((g) => g.employee_id === s.status?.employee_id && g.revoked_ms == null) ?? false,
  );

  useEffect(() => {
    if (filter === "saved") void loadSaved();
  }, [filter, loadSaved]);

  // Search as the user types (local full-text index, so no need to wait long).
  useEffect(() => {
    const q = query.trim();
    // An answer to an earlier query is not shown under a new one.
    setHits(null);
    if (q.length < MESSAGE_SEARCH_MIN) return;
    let cancelled = false;
    const t = window.setTimeout(() => {
      api.messages
        .search(q)
        .then((r) => {
          if (!cancelled) setHits(r);
        })
        .catch((e) => setError(errorMessage(e)));
    }, 180);
    return () => {
      cancelled = true;
      window.clearTimeout(t);
    };
  }, [query, setError]);

  const nameOf = (employeeId: string) =>
    employeeId === me ? "You" : (employees?.find((e) => e.employee_id === employeeId)?.display_name ?? UNKNOWN_EMPLOYEE);
  // Who wrote last in a group, as the directory names them; nobody stands in for
  // someone it no longer lists.
  const senderNameOf = (employeeId: string | null) =>
    employeeId ? (employees?.find((e) => e.employee_id === employeeId)?.display_name ?? null) : null;
  const titleOf = (conversationId: string) =>
    conversations.find((c) => c.conversation_id === conversationId)?.display_title ?? "Conversation";

  // Notes to Self are the first entry of "All" and in no other filter.
  const shown = useMemo(() => conversationsFor(filter, conversations), [conversations, filter]);
  const counts = useMemo(() => chipCounts(conversations), [conversations]);

  // The search box: conversations by name at once, messages by text from the
  // full-text index a moment later. Both look through everything, whatever the filter.
  const searching = query.trim().length > 0;
  const found = useMemo(
    () => (searching ? searchConversations(query, conversationsFor("all", conversations)) : []),
    [searching, query, conversations],
  );
  const messageQuery = query.trim().length >= MESSAGE_SEARCH_MIN;

  // The conversation a menu is open for, as the list has it now.
  const menuFor = menu ? (conversations.find((c) => c.conversation_id === menu.id) ?? null) : null;
  useEffect(() => {
    if (menu && !menuFor) setMenu(null);
  }, [menu, menuFor]);

  const pick = (c: ConversationView, item: string) => {
    const entry = rowMenuEntries(c).find((e) => e.id === item);
    setMenu(null);
    if (!entry) return;
    const id = c.conversation_id;
    const action = entry.action;
    if (closesOpenChat(action) && activeId === id) closeChat();
    switch (action.do) {
      case "mark_unread":
        void markUnread(id);
        break;
      case "mark_read":
        void markRead(id);
        break;
      case "pin":
        void setPinned(id, action.on);
        break;
      case "mute":
        void setMuted(id, action.on);
        break;
      case "confirm_delete":
        setConfirmDelete(c);
        break;
    }
  };

  const row = (c: ConversationView) => (
    <ConversationItem
      key={c.conversation_id}
      c={c}
      active={c.conversation_id === activeId}
      me={me}
      typing={Object.keys(typing[c.conversation_id] ?? {}).some((e) => e !== me)}
      presence={employeePresence(peers, c.peer_employee)}
      senderName={senderNameOf(c.last_sender)}
      menuOpen={menu?.id === c.conversation_id}
      onOpen={() => void open(c.conversation_id)}
      onMenu={(at) => setMenu((m) => (at == null || (m?.id === c.conversation_id && at.toggle) ? null : { id: c.conversation_id, at }))}
    />
  );

  const people = useMemo(() => {
    const f = personFilter.trim().toLowerCase();
    return (employees ?? [])
      .filter((e) => e.employee_id !== me && e.status === "active")
      .filter(
        (e) =>
          !f ||
          e.display_name.toLowerCase().includes(f) ||
          e.designation.toLowerCase().includes(f) ||
          e.department_id.toLowerCase().includes(f),
      )
      .sort((a, b) => a.display_name.localeCompare(b.display_name));
  }, [employees, me, personFilter]);

  return (
    <aside className="w-[320px] shrink-0 border-r border-base flex flex-col min-h-0">
      <div className="px-4 pt-4 pb-2 flex items-center gap-2">
        <h1 className="flex-1 text-lg font-semibold tracking-tight truncate">
          {picking ? "New conversation" : SECTION_TITLES[section]}
        </h1>
        {!picking && <PresenceMenu />}
        <button
          type="button"
          title={picking ? "Back to conversations" : "New conversation"}
          onClick={() => {
            setPicking((p) => !p);
            setPersonFilter("");
          }}
          className="h-8 w-8 rounded-xl grid place-items-center text-muted hover:text-[var(--text)] hover:bg-[var(--surface-2)]"
        >
          {picking ? <X size={17} /> : <SquarePen size={17} />}
        </button>
      </div>

      {picking ? (
        <>
          <div className="px-4 pb-2 flex gap-1.5">
            {(canCreateChannel ? (["Direct message", "Group", "Channel"] as const) : (["Direct message", "Group"] as const)).map((label, i) => (
              <button
                key={label}
                type="button"
                onClick={() => {
                  setGroupMode(i === 1);
                  setChannelMode(i === 2);
                }}
                className={clsx(
                  "flex-1 h-8 rounded-lg text-[12.5px] font-medium border",
                  (channelMode ? 2 : groupMode ? 1 : 0) === i
                    ? "border-brand-500 bg-brand-500/10 text-brand-500"
                    : "border-[var(--border-strong)] text-muted hover:bg-[var(--surface-2)]",
                )}
              >
                {label}
              </button>
            ))}
          </div>
          {channelMode && (
            <NewChannelForm
              onCreated={() => {
                setPicking(false);
                setChannelMode(false);
              }}
            />
          )}
          {groupMode && (
            <div className="px-4 pb-2 flex flex-col gap-2">
              <Input placeholder="Group name" maxLength={80} value={groupName} onChange={(e) => setGroupName(e.target.value)} />
              <Input
                placeholder="Description (optional)"
                maxLength={500}
                value={groupDesc}
                onChange={(e) => setGroupDesc(e.target.value)}
              />
              <label className="flex items-center gap-2 text-[12.5px] text-muted">
                <input type="checkbox" checked={shareHistory} onChange={(e) => setShareHistory(e.target.checked)} />
                People added later see earlier messages
              </label>
            </div>
          )}
          <div className={clsx("px-4 pb-2", channelMode && "hidden")}>
            <Input
              autoFocus={!groupMode}
              placeholder="Name, employee ID or department"
              value={personFilter}
              onChange={(e) => setPersonFilter(e.target.value)}
            />
          </div>
          <div className="flex-1 overflow-y-auto px-2 pb-2">
            {groupMode &&
              people.map((e) => {
                const on = selected.includes(e.employee_id);
                return (
                  <button
                    key={e.employee_id}
                    type="button"
                    onClick={() =>
                      setSelected((s) => (on ? s.filter((x) => x !== e.employee_id) : [...s, e.employee_id]))
                    }
                    className={clsx(
                      "w-full flex items-center gap-3 px-2.5 py-2 rounded-xl text-left",
                      on ? "bg-brand-500/10" : "hover:bg-[var(--surface-2)]",
                    )}
                  >
                    <Avatar id={e.employee_id} name={e.display_name} size={36} />
                    <span className="flex-1 min-w-0">
                      <span className="block text-[13.5px] font-medium truncate">{e.display_name}</span>
                      <span className="block text-[12px] text-muted truncate">
                        {[e.designation, e.department_id].filter(Boolean).join(" · ")}
                      </span>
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
            {!groupMode && !channelMode && (
              <>
            {people.length === 0 && (
              <div className="px-4 py-8 text-center text-[12.5px] text-muted">
                {employees?.length
                  ? "Nobody matches."
                  : "The directory has not arrived yet. It is sent by an administrator device when it connects."}
              </div>
            )}
            {people.map((e) => (
              <button
                key={e.employee_id}
                type="button"
                onClick={() => {
                  setPicking(false);
                  void openDm(e.employee_id);
                }}
                className="w-full flex items-center gap-3 px-2.5 py-2 rounded-xl text-left hover:bg-[var(--surface-2)]"
              >
                <Avatar id={e.employee_id} name={e.display_name} size={36} presence={employeePresence(peers, e.employee_id)} />
                <span className="min-w-0">
                  <span className="block text-[13.5px] font-medium truncate">{e.display_name}</span>
                  <span className="block text-[12px] text-muted truncate">
                    {[e.designation, e.department_id].filter(Boolean).join(" · ")}
                  </span>
                </span>
              </button>
            ))}
              </>
            )}
          </div>
          {groupMode && (
            <div className="px-4 py-3 border-t border-base">
              <Button
                variant="primary"
                className="w-full"
                disabled={!groupName.trim() || creating}
                onClick={() => {
                  setCreating(true);
                  void createGroup({
                    name: groupName.trim(),
                    description: groupDesc.trim(),
                    members: selected,
                    permissions: { allow_member_invite: false, allow_member_post: true, share_history_on_join: shareHistory },
                  }).then((ok) => {
                    setCreating(false);
                    if (!ok) return;
                    setPicking(false);
                    setGroupMode(false);
                    setGroupName("");
                    setGroupDesc("");
                    setSelected([]);
                  });
                }}
              >
                <Users size={15} /> Create group{selected.length ? ` with ${selected.length + 1} members` : ""}
              </Button>
              {selected.length === 0 && (
                <p className="mt-1.5 text-[11.5px] text-faint text-center">You can also add people after creating it.</p>
              )}
            </div>
          )}
        </>
      ) : (
        <>
          <div className="px-4 pb-2 relative shrink-0">
            <Search size={15} className="absolute left-7 top-[11px] text-faint pointer-events-none" />
            <Input
              className="pl-9 pr-8"
              placeholder="Search chats and messages"
              aria-label="Search conversations by name and messages by text"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => {
                // Escape empties the box first; the conversation stays open.
                if (e.key === "Escape" && query) {
                  e.stopPropagation();
                  setQuery("");
                }
              }}
            />
            {query && (
              <button
                type="button"
                title="Clear"
                aria-label="Clear the search"
                onClick={() => setQuery("")}
                className="absolute right-6 top-[7px] h-6 w-6 rounded-md grid place-items-center text-faint hover:text-[var(--text)]"
              >
                <X size={14} />
              </button>
            )}
          </div>

          {/* Filters of Chats. They are filters, not places: the rail keeps showing Chats. */}
          {section === "chats" && !searching && (
            <div className="px-4 pb-2 flex gap-1.5 shrink-0" role="group" aria-label="Filter conversations">
              {CHIPS.map((chip) => {
                const on = filter === chip;
                return (
                  <button
                    key={chip}
                    type="button"
                    aria-pressed={on}
                    data-chip={chip}
                    title={`${CHIP_LABELS[chip]}: ${plural(counts[chip], "conversation")}`}
                    onClick={() => void navigate(chipPath(chip), { replace: true })}
                    className={clsx(
                      "flex-1 min-w-0 h-7 px-2 rounded-full text-[12px] font-medium border flex items-center justify-center gap-1.5 transition-colors",
                      on
                        ? "border-brand-500 bg-brand-500/12 text-brand-500"
                        : "border-[var(--border-strong)] text-muted hover:bg-[var(--surface-2)] hover:text-[var(--text)]",
                    )}
                  >
                    <span className="truncate">{CHIP_LABELS[chip]}</span>
                    {/* Unread is the count worth a glance; the others say theirs as a tooltip. */}
                    {chip === "unread" && counts.unread > 0 && (
                      <span
                        className={clsx(
                          "h-4 min-w-4 px-1 rounded-full text-[10px] font-semibold grid place-items-center shrink-0",
                          on ? "bg-brand-500 text-white" : "bg-[var(--border-strong)] text-[var(--text)]",
                        )}
                      >
                        {counts.unread > 99 ? "99+" : counts.unread}
                      </span>
                    )}
                  </button>
                );
              })}
            </div>
          )}

          <div className="flex-1 min-h-0 overflow-y-auto px-2 pb-2">
            {searching ? (
              <>
                <GroupLabel>
                  {found.length ? `Conversations · ${found.length}` : "Conversations"}
                </GroupLabel>
                {found.length === 0 && (
                  <div className="px-2.5 pb-2 text-[12.5px] text-muted">No conversation has this in its name.</div>
                )}
                {found.map(row)}

                <GroupLabel>{hits && hits.length ? `Messages · ${hits.length}` : "Messages"}</GroupLabel>
                {!messageQuery ? (
                  <div className="px-2.5 pb-2 text-[12.5px] text-muted">
                    Type at least {MESSAGE_SEARCH_MIN} characters to search in messages.
                  </div>
                ) : hits == null ? (
                  <div className="px-2.5 pb-2 text-[12.5px] text-muted">Searching…</div>
                ) : hits.length === 0 ? (
                  <div className="px-2.5 pb-2 text-[12.5px] text-muted">No message on this computer matches.</div>
                ) : (
                  hits.map((h) => (
                    <MessageItem
                      key={h.message.message_id}
                      title={
                        h.conversation_kind.startsWith("broadcast_")
                          ? "Broadcast"
                          : (h.conversation_title ?? titleOf(h.message.conversation_id))
                      }
                      source={sourceOfKind(h.conversation_kind)}
                      who={nameOf(h.message.sender_employee)}
                      time={h.message.created_ms}
                      onClick={() =>
                        // A broadcast is not a conversation to write in: it opens in its own screen.
                        h.conversation_kind.startsWith("broadcast_")
                          ? void navigate("/broadcasts", { state: { focus: h.message.conversation_id } })
                          : void open(h.message.conversation_id, h.message.message_id)
                      }
                    >
                      <Snippet text={h.snippet} />
                    </MessageItem>
                  ))
                )}
              </>
            ) : section === "saved" ? (
              <>
                {saved.length === 0 && <Empty text={emptyText("saved")} />}
                <SavedList saved={saved} />
              </>
            ) : (
              <>
                {shown.length === 0 && <Empty text={emptyText(filter)} />}
                {shown.map(row)}
              </>
            )}
          </div>
        </>
      )}

      {menu && menuFor && (
        <PopupMenu
          at={menu.at}
          label={`Menu of the chat with ${menuFor.display_title}`}
          testId="chat-row-menu"
          entries={rowMenuEntries(menuFor).map((e) => ({
            id: e.id,
            label: e.label,
            danger: e.danger,
            icon: rowMenuIcon(e.id, menuFor),
          }))}
          onPick={(item) => pick(menuFor, item)}
          onClose={closeMenu}
        />
      )}
      {confirmDelete && (
        <DeleteChatDialog
          overWindow
          title={confirmDelete.display_title}
          kind={confirmDelete.kind}
          onCancel={() => setConfirmDelete(null)}
          onConfirm={() => {
            const id = confirmDelete.conversation_id;
            setConfirmDelete(null);
            void deleteChat(id);
          }}
        />
      )}
    </aside>
  );
}

function GroupLabel({ children }: { children: React.ReactNode }) {
  return (
    <div className="px-2.5 pt-2 pb-1 text-[11px] font-semibold uppercase tracking-wide text-faint" role="heading" aria-level={2}>
      {children}
    </div>
  );
}

function Empty({ text }: { text: string }) {
  return <div className="px-6 py-10 text-center text-[12.5px] text-muted">{text}</div>;
}

/** Where a row's menu is asked for; `toggle` when it comes from the "More" button. */
type MenuAt = { x: number; y: number; toggle?: boolean };

function ConversationItem({
  c,
  active,
  me,
  typing,
  presence,
  senderName,
  menuOpen,
  onOpen,
  onMenu,
}: {
  c: ConversationView;
  active: boolean;
  me: string;
  typing: boolean;
  presence: ReturnType<typeof employeePresence>;
  /** In a group or channel: the directory's name of who wrote last, if it has one. */
  senderName: string | null;
  menuOpen: boolean;
  onOpen: () => void;
  /** Open the row's menu at a place in the window. */
  onMenu: (at: MenuAt | null) => void;
}) {
  const preview = rowPreview(c, { me, typing, senderName });
  const marker = unreadMarker(c);
  const unread = isUnread(c);
  const withMenu = hasRowMenu(c);
  // A muted conversation is drawn quieter, unless it is the open one.
  const quiet = c.is_muted && !c.is_notes && !active;
  const time = formatListTime(c.last_message_ms);
  const pending = c.is_notes ? 0 : (c.pending_files ?? 0);
  return (
    <div
      className="group relative"
      data-conversation={c.conversation_id}
      data-kind={c.kind}
      data-muted={quiet || undefined}
      // The row's own menu, in place of the application's Back / Refresh. A row
      // without one (Notes to Self) leaves the right click to the application.
      onContextMenu={
        withMenu
          ? (e) => {
              e.preventDefault();
              e.stopPropagation();
              onMenu(rowMenuAnchor({ x: e.clientX, y: e.clientY }, e.currentTarget.getBoundingClientRect()));
            }
          : undefined
      }
    >
      <button
        type="button"
        onClick={onOpen}
        data-notes={c.is_notes || undefined}
        aria-current={active ? "true" : undefined}
        className={clsx(
          "w-full flex items-center gap-3 px-2.5 py-2.5 rounded-xl text-left transition-colors",
          active ? "bg-brand-500/12" : menuOpen ? "bg-[var(--surface-2)]" : "hover:bg-[var(--surface-2)]",
        )}
      >
        <span className={clsx("shrink-0 flex", quiet && "opacity-60")}>
          {c.is_notes ? (
            <NotesAvatar />
          ) : (
            <Avatar
              id={c.peer_employee ?? c.conversation_id}
              name={c.display_title}
              image={c.avatar}
              presence={c.kind === "dm" ? presence : undefined}
            />
          )}
        </span>
        <span className="flex-1 min-w-0">
          <span className="flex items-center gap-1.5">
            <span
              className={clsx(
                "flex-1 min-w-0 truncate text-[13.5px]",
                unread ? "font-semibold" : "font-medium",
                quiet && "text-muted",
              )}
            >
              {c.display_title}
            </span>
            <SourceBadge source={c.source} className={quiet ? "opacity-70" : undefined} />
            {c.is_pinned && !c.is_notes && (
              <span title="Pinned" className="shrink-0 flex">
                <Pin size={12} className="text-faint" aria-label="Pinned" />
              </span>
            )}
            {c.is_muted && !c.is_notes && (
              <span title="Muted" className="shrink-0 flex">
                <BellOff size={12} className="text-faint" aria-label="Muted" />
              </span>
            )}
            {/* The "More" button takes the place of the time while the pointer is on the row. */}
            <span
              className={clsx(
                "text-[11px] text-faint shrink-0 min-w-6 text-right",
                withMenu && (menuOpen ? "invisible" : "group-hover:invisible group-has-[[data-row-more]:focus-visible]:invisible"),
              )}
              title={c.last_message_ms ? new Date(c.last_message_ms).toLocaleString() : undefined}
            >
              {time}
            </span>
          </span>
          <span className="flex items-center gap-2 mt-0.5">
            <span
              title={previewLine(preview)}
              className={clsx(
                "flex-1 min-w-0 truncate text-[12.5px]",
                preview.tone === "typing"
                  ? "text-brand-500"
                  : quiet
                    ? "text-faint"
                    : unread
                      ? "text-[var(--text)]"
                      : "text-muted",
                preview.tone === "deleted" && "italic",
              )}
            >
              {preview.prefix}
              {preview.forwarded && (
                <span className="text-faint italic">
                  <Forward size={11} className="inline-block align-[-1px] mr-0.5" aria-hidden />
                  Forwarded:{" "}
                </span>
              )}
              {preview.text}
            </span>
            {pending > 0 && (
              <span
                title={`${plural(pending, "file")} waiting for your answer`}
                aria-label={`${plural(pending, "file")} waiting for your answer`}
                data-pending-files={pending}
                className="shrink-0 h-[18px] px-1.5 rounded-full border border-warning/40 bg-warning/12 text-warning text-[10.5px] font-semibold flex items-center gap-0.5"
              >
                <Download size={10} aria-hidden />
                {pending > 99 ? "99+" : pending}
              </span>
            )}
            {marker?.kind === "count" && (
              <span
                aria-label={`${c.unread_count} unread`}
                className={clsx(
                  "h-[18px] min-w-[18px] px-1.5 rounded-full text-[11px] font-semibold grid place-items-center shrink-0",
                  c.is_muted ? "bg-[var(--border-strong)] text-[var(--text)]" : "bg-brand-500 text-white",
                )}
              >
                {marker.text}
              </span>
            )}
            {marker?.kind === "dot" && (
              <span
                title="Marked as unread"
                aria-label="Marked as unread"
                className={clsx("h-2.5 w-2.5 mx-1 rounded-full shrink-0", c.is_muted ? "bg-[var(--text-faint)]" : "bg-brand-500")}
              />
            )}
          </span>
        </span>
      </button>
      {withMenu && (
        <button
          type="button"
          data-row-more
          data-popup-toggle
          aria-label={`More for the chat with ${c.display_title}`}
          aria-haspopup="menu"
          aria-expanded={menuOpen}
          title="More"
          onClick={(e) => {
            const r = e.currentTarget.getBoundingClientRect();
            onMenu({ x: r.left, y: r.bottom + 4, toggle: true });
          }}
          className={clsx(
            "absolute right-1.5 top-1.5 h-6 w-6 rounded-lg grid place-items-center border border-[var(--border-strong)] text-muted hover:text-[var(--text)] transition-opacity",
            menuOpen ? "opacity-100" : "opacity-0 group-hover:opacity-100 focus-visible:opacity-100",
          )}
          style={{ background: "var(--surface-solid)" }}
        >
          <MoreHorizontal size={14} />
        </button>
      )}
    </div>
  );
}

function MessageItem({
  title,
  source,
  who,
  time,
  onClick,
  children,
}: {
  title: string;
  source: MessageSource;
  who: string;
  time: number;
  onClick: () => void;
  children: React.ReactNode;
}) {
  return (
    <button type="button" onClick={onClick} className="w-full px-2.5 py-2 rounded-xl text-left hover:bg-[var(--surface-2)]">
      <span className="flex items-center gap-1.5">
        <span className="min-w-0 truncate text-[12.5px] font-medium">{title}</span>
        <SourceBadge source={source} />
        <span className="flex-1" />
        <span className="text-[11px] text-faint shrink-0">{formatListTime(time)}</span>
      </span>
      <span className="block mt-0.5 text-[12.5px] text-muted line-clamp-2 break-words">
        <span className="text-faint">{who}: </span>
        {children}
      </span>
    </button>
  );
}
