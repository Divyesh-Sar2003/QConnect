import { clsx } from "clsx";
import { UNKNOWN_EMPLOYEE } from "../../lib/format";
import { useEffect, useMemo, useState } from "react";
import { useNavigate } from "react-router";
import { BellOff, Check, Pin, Search, SquarePen, Star, Users, X } from "lucide-react";
import { api, errorMessage } from "../../lib/ipc";
import { formatListTime } from "../../lib/format";
import type { ConversationView, MessageRow, MessageSource, SearchHit } from "../../lib/types";
import { employeePresence, useChatStore } from "../../stores/chat";
import { useIdentityStore } from "../../stores/identity";
import { Button, Input } from "../ui";
import { Avatar, PresenceMenu } from "./Avatar";
import { SourceBadge, sourceOfKind } from "./SourceBadge";
import { NewChannelForm } from "./NewChannelForm";

const TITLES: Record<string, string> = {
  all: "All Messages",
  unread: "Unread",
  starred: "Starred",
  dm: "Direct Messages",
  groups: "Groups",
};

const EMPTY_TEXT: Record<string, string> = {
  all: "No conversations yet. Start one with the pencil button.",
  unread: "Nothing unread.",
  starred: "No starred messages. Stars stay on this device.",
  dm: "No direct messages yet.",
  groups: "No groups or department channels yet. Create a group with the pencil button.",
};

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

export function ConversationList({ filter }: { filter: string }) {
  const conversations = useChatStore((s) => s.conversations);
  const activeId = useChatStore((s) => s.activeId);
  const starred = useChatStore((s) => s.starred);
  const typing = useChatStore((s) => s.typing);
  const open = useChatStore((s) => s.open);
  const openDm = useChatStore((s) => s.openDm);
  const loadStarred = useChatStore((s) => s.loadStarred);
  const setError = useChatStore((s) => s.setError);
  const me = useIdentityStore((s) => s.status?.employee_id ?? "");
  const peers = useIdentityStore((s) => s.peers);
  const employees = useIdentityStore((s) => s.directory?.employees);

  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<SearchHit[] | null>(null);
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
    if (filter === "starred") void loadStarred();
  }, [filter, loadStarred]);

  // Search as the user types (local full-text index, so no need to wait long).
  useEffect(() => {
    const q = query.trim();
    if (q.length < 2) {
      setHits(null);
      return;
    }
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
  const titleOf = (conversationId: string) =>
    conversations.find((c) => c.conversation_id === conversationId)?.display_title ?? "Conversation";
  /** Source of a message shown outside its conversation; `unknown` if the conversation is not listed. */
  const sourceOf = (conversationId: string): MessageSource =>
    conversations.find((c) => c.conversation_id === conversationId)?.source ?? "unknown";

  const shown = useMemo(() => {
    switch (filter) {
      case "unread":
        return conversations.filter((c) => c.unread_count > 0);
      case "dm":
        return conversations.filter((c) => c.kind === "dm");
      case "groups":
        return conversations.filter((c) => c.kind === "group" || c.kind === "channel");
      default:
        return conversations;
    }
  }, [conversations, filter]);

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
          {picking ? "New conversation" : (TITLES[filter] ?? "Messages")}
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
          <div className="px-4 pb-2 relative">
            <Search size={15} className="absolute left-7 top-[11px] text-faint pointer-events-none" />
            <Input className="pl-9 pr-8" placeholder="Search messages" value={query} onChange={(e) => setQuery(e.target.value)} />
            {query && (
              <button
                type="button"
                title="Clear"
                onClick={() => setQuery("")}
                className="absolute right-6 top-[7px] h-6 w-6 rounded-md grid place-items-center text-faint hover:text-[var(--text)]"
              >
                <X size={14} />
              </button>
            )}
          </div>

          <div className="flex-1 overflow-y-auto px-2 pb-2">
            {hits ? (
              <>
                <div className="px-2.5 py-1.5 text-[11.5px] text-faint">
                  {hits.length ? `${hits.length} message${hits.length === 1 ? "" : "s"} on this device` : "No message on this device matches."}
                </div>
                {hits.map((h) => (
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
                ))}
              </>
            ) : filter === "starred" ? (
              <>
                {starred.length === 0 && <Empty text={EMPTY_TEXT.starred} />}
                {starred.map((m: MessageRow) => (
                  <MessageItem
                    key={m.message_id}
                    title={titleOf(m.conversation_id)}
                    source={sourceOf(m.conversation_id)}
                    who={nameOf(m.sender_employee)}
                    time={m.created_ms}
                    starred
                    onClick={() => void open(m.conversation_id, m.message_id)}
                  >
                    {m.text}
                  </MessageItem>
                ))}
              </>
            ) : (
              <>
                {shown.length === 0 && <Empty text={EMPTY_TEXT[filter] ?? EMPTY_TEXT.all} />}
                {shown.map((c) => (
                  <ConversationItem
                    key={c.conversation_id}
                    c={c}
                    active={c.conversation_id === activeId}
                    me={me}
                    typing={Object.keys(typing[c.conversation_id] ?? {}).some((e) => e !== me)}
                    presence={employeePresence(peers, c.peer_employee)}
                    lastSenderName={(c.kind === "group" || c.kind === "channel") && c.last_sender ? nameOf(c.last_sender) : undefined}
                    onClick={() => void open(c.conversation_id)}
                  />
                ))}
              </>
            )}
          </div>
        </>
      )}
    </aside>
  );
}

function Empty({ text }: { text: string }) {
  return <div className="px-6 py-10 text-center text-[12.5px] text-muted">{text}</div>;
}

function ConversationItem({
  c,
  active,
  me,
  typing,
  presence,
  onClick,
  lastSenderName,
}: {
  /** In a group: who wrote the last message. */
  lastSenderName?: string;
  c: ConversationView;
  active: boolean;
  me: string;
  typing: boolean;
  presence: ReturnType<typeof employeePresence>;
  onClick: () => void;
}) {
  const preview = typing
    ? "typing…"
    : c.last_sender
      ? `${c.last_sender === me ? "You: " : lastSenderName ? `${lastSenderName.split(" ")[0]}: ` : ""}${
          // A message without text that is not deleted is a file.
          c.last_text == null ? "This message was deleted" : c.last_text === "" ? "📎 File" : c.last_text
        }`
      : c.kind === "channel" && !c.i_am_member
        ? "You are no longer in this department"
        : c.kind === "group" && !c.i_am_member
        ? "You are no longer a member"
        : "No messages yet";
  return (
    <button
      type="button"
      onClick={onClick}
      className={clsx(
        "w-full flex items-center gap-3 px-2.5 py-2.5 rounded-xl text-left transition-colors",
        active ? "bg-brand-500/12" : "hover:bg-[var(--surface-2)]",
      )}
    >
      <Avatar
        id={c.peer_employee ?? c.conversation_id}
        name={c.display_title}
        image={c.avatar}
        presence={c.kind === "dm" ? presence : undefined}
      />
      <span className="flex-1 min-w-0">
        <span className="flex items-center gap-1.5">
          <span className={clsx("flex-1 truncate text-[13.5px]", c.unread_count > 0 ? "font-semibold" : "font-medium")}>
            {c.display_title}
          </span>
          <SourceBadge source={c.source} />
          {c.is_pinned && <Pin size={12} className="text-faint shrink-0" />}
          {c.is_muted && <BellOff size={12} className="text-faint shrink-0" />}
          <span className="text-[11px] text-faint shrink-0">{formatListTime(c.last_message_ms)}</span>
        </span>
        <span className="flex items-center gap-2 mt-0.5">
          <span
            className={clsx(
              "flex-1 truncate text-[12.5px]",
              typing ? "text-brand-500" : c.unread_count > 0 ? "text-[var(--text)]" : "text-muted",
            )}
          >
            {preview}
          </span>
          {c.unread_count > 0 && (
            <span
              className={clsx(
                "h-[18px] min-w-[18px] px-1.5 rounded-full text-[11px] font-semibold grid place-items-center shrink-0",
                c.is_muted ? "bg-[var(--border-strong)] text-[var(--text)]" : "bg-brand-500 text-white",
              )}
            >
              {c.unread_count > 99 ? "99+" : c.unread_count}
            </span>
          )}
        </span>
      </span>
    </button>
  );
}

function MessageItem({
  title,
  source,
  who,
  time,
  starred,
  onClick,
  children,
}: {
  title: string;
  source: MessageSource;
  who: string;
  time: number;
  starred?: boolean;
  onClick: () => void;
  children: React.ReactNode;
}) {
  return (
    <button type="button" onClick={onClick} className="w-full px-2.5 py-2 rounded-xl text-left hover:bg-[var(--surface-2)]">
      <span className="flex items-center gap-1.5">
        {starred && <Star size={12} className="fill-warning text-warning shrink-0" />}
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
