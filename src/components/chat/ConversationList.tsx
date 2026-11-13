import { clsx } from "clsx";
import { useEffect, useMemo, useState } from "react";
import { BellOff, Pin, Search, SquarePen, Star, X } from "lucide-react";
import { api, errorMessage } from "../../lib/ipc";
import { formatListTime } from "../../lib/format";
import type { ConversationView, MessageRow, SearchHit } from "../../lib/types";
import { employeePresence, useChatStore } from "../../stores/chat";
import { useIdentityStore } from "../../stores/identity";
import { Input } from "../ui";
import { Avatar, PresenceMenu } from "./Avatar";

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
  groups: "Group conversations arrive in Phase 8.",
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
    employeeId === me ? "You" : (employees?.find((e) => e.employee_id === employeeId)?.display_name ?? employeeId);
  const titleOf = (conversationId: string) =>
    conversations.find((c) => c.conversation_id === conversationId)?.display_title ?? "Conversation";

  const shown = useMemo(() => {
    switch (filter) {
      case "unread":
        return conversations.filter((c) => c.unread_count > 0);
      case "dm":
        return conversations.filter((c) => c.kind === "dm");
      case "groups":
        return conversations.filter((c) => c.kind === "group");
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
          e.employee_id.toLowerCase().includes(f) ||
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
          <div className="px-4 pb-2">
            <Input autoFocus placeholder="Name, employee ID or department" value={personFilter} onChange={(e) => setPersonFilter(e.target.value)} />
          </div>
          <div className="flex-1 overflow-y-auto px-2 pb-2">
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
                    {e.employee_id}
                    {e.designation ? ` · ${e.designation}` : ""}
                  </span>
                </span>
              </button>
            ))}
          </div>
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
                    title={titleOf(h.message.conversation_id)}
                    who={nameOf(h.message.sender_employee)}
                    time={h.message.created_ms}
                    onClick={() => void open(h.message.conversation_id, h.message.message_id)}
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
}: {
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
      ? `${c.last_sender === me ? "You: " : ""}${c.last_text ?? "This message was deleted"}`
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
      <Avatar id={c.peer_employee ?? c.conversation_id} name={c.display_title} presence={c.kind === "dm" ? presence : undefined} />
      <span className="flex-1 min-w-0">
        <span className="flex items-center gap-1.5">
          <span className={clsx("flex-1 truncate text-[13.5px]", c.unread_count > 0 ? "font-semibold" : "font-medium")}>
            {c.display_title}
          </span>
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
  who,
  time,
  starred,
  onClick,
  children,
}: {
  title: string;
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
        <span className="flex-1 truncate text-[12.5px] font-medium">{title}</span>
        <span className="text-[11px] text-faint shrink-0">{formatListTime(time)}</span>
      </span>
      <span className="block mt-0.5 text-[12.5px] text-muted line-clamp-2 break-words">
        <span className="text-faint">{who}: </span>
        {children}
      </span>
    </button>
  );
}
