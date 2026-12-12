import { useEffect, useState } from "react";
import { Link, useNavigate } from "react-router";
import { clsx } from "clsx";
import { Bell, CheckCheck, Settings } from "lucide-react";
import { PageHeader } from "../components/layout/PageHeader";
import { Button, EmptyState } from "../components/ui";
import { Avatar } from "../components/chat/Avatar";
import { SourceBadge } from "../components/chat/SourceBadge";
import { useChatStore } from "../stores/chat";
import { useNetworkStore } from "../stores/network";
import { useNotificationStore } from "../stores/notifications";
import { timeAgo } from "../lib/format";
import type { NotificationView } from "../lib/types";

/** What happened, in words. */
function sentence(n: NotificationView): string {
  const what =
    n.source === "everyone" || n.source === "department" || n.source === "selected"
      ? "your broadcast"
      : n.source === "direct" || !n.place
        ? "your message"
        : `your message in ${n.place}`;
  return `${n.actor_name} reacted ${n.emoji ?? ""} to ${what}`;
}

export function NotificationsView() {
  const items = useNotificationStore((s) => s.items);
  const unread = useNotificationStore((s) => s.unread);
  const loaded = useNotificationStore((s) => s.loaded);
  const error = useNotificationStore((s) => s.error);
  const load = useNotificationStore((s) => s.load);
  const markRead = useNotificationStore((s) => s.markRead);
  const config = useNetworkStore((s) => s.config);
  const open = useChatStore((s) => s.open);
  const navigate = useNavigate();
  const [now, setNow] = useState(Date.now());

  useEffect(() => {
    void load();
    const t = setInterval(() => setNow(Date.now()), 30_000);
    return () => clearInterval(t);
  }, [load]);

  const on = config?.ui.reaction_notifications ?? true;
  const anyUnread = items.some((n) => !n.is_read);

  // Go to what the notification is about, and count it as read.
  const go = (n: NotificationView) => {
    if (!n.is_read) void markRead(n.id);
    if (!n.conversation_id || !n.conversation_kind) return;
    // Removed from this computer (a cleared broadcast, a message deleted here):
    // there is nothing to go to, and the line under the entry says so.
    if (n.message_hidden) return;
    if (n.conversation_kind.startsWith("broadcast_")) {
      void navigate("/broadcasts", { state: { focus: n.conversation_id } });
    } else {
      void open(n.conversation_id, n.message_id);
      void navigate("/messages/all");
    }
  };

  return (
    <div className="flex-1 flex flex-col min-w-0">
      <PageHeader
        title="Notifications"
        subtitle={
          on
            ? `Who reacted to your messages and broadcasts. ${unread > 0 ? `${unread} unread.` : "Nothing unread."} Kept on this computer only.`
            : "Reaction notifications are switched off in Settings: the list below is still kept, but nothing is announced."
        }
        actions={
          <>
            {/* Popups, sounds and the reaction switch are preferences: they live in Settings. */}
            <Link
              to="/settings"
              title="Popups, sounds and what is announced"
              className="inline-flex items-center gap-2 h-8 px-3 rounded-xl text-[13px] font-medium text-[var(--text-muted)] hover:text-[var(--text)] hover:bg-[var(--surface-2)] whitespace-nowrap"
            >
              <Settings size={15} /> Notification settings
            </Link>
            <Button size="sm" disabled={!anyUnread} onClick={() => void markRead(null)}>
              <CheckCheck size={15} /> Mark all as read
            </Button>
          </>
        }
      />
      <div className="flex-1 overflow-y-auto px-6 py-4 flex flex-col gap-4">
        {error && (
          <div role="alert" className="rounded-xl border border-danger/25 bg-danger/10 text-danger text-[13px] px-3 py-2">
            {error}
          </div>
        )}

        {loaded && items.length === 0 ? (
          <EmptyState
            icon={<Bell size={40} strokeWidth={1.5} />}
            title="No notifications yet"
            description="When someone reacts to a message or a broadcast you wrote, it is listed here."
          />
        ) : (
          <ul className="flex flex-col gap-1.5" data-testid="notification-list">
            {items.map((n) => (
              <li key={n.id}>
                <button
                  type="button"
                  onClick={() => go(n)}
                  data-notification={n.id}
                  data-unread={!n.is_read || undefined}
                  title={
                    n.message_hidden
                      ? "It was removed from this computer"
                      : n.conversation_kind
                        ? "Open the message"
                        : "The conversation is no longer on this computer"
                  }
                  className={clsx(
                    "w-full flex items-center gap-3 px-3 py-2.5 rounded-xl border text-left transition-colors",
                    n.is_read
                      ? "border-[var(--border)] hover:bg-[var(--surface-2)]"
                      : "border-brand-500/40 bg-brand-500/5 hover:bg-brand-500/10",
                  )}
                >
                  <Avatar id={n.actor ?? "?"} name={n.actor_name || "?"} size={36} />
                  <span className="flex-1 min-w-0">
                    <span className="flex items-center gap-2 min-w-0">
                      <span className={clsx("text-sm truncate", !n.is_read && "font-semibold")}>{sentence(n)}</span>
                      {n.conversation_kind && <SourceBadge source={n.source} />}
                    </span>
                    <span className="block text-[12.5px] text-muted truncate">
                      {n.message_hidden
                        ? n.conversation_kind?.startsWith("broadcast_")
                          ? "The broadcast was removed from this computer"
                          : "The message was removed from this computer"
                        : n.message_deleted
                        ? "The message has since been deleted"
                        : n.excerpt
                          ? `“${n.excerpt}”`
                          : "The message is not on this computer"}
                    </span>
                  </span>
                  <span className="shrink-0 text-[11.5px] text-faint">{timeAgo(n.ts_ms, now)}</span>
                  {!n.is_read && <span className="shrink-0 h-2 w-2 rounded-full bg-brand-500" aria-label="Unread" />}
                </button>
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}
