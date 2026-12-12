import { NavLink } from "react-router";
import { clsx } from "clsx";
import {
  AtSign,
  Bell,
  Bookmark,
  UserCheck,
  FolderDown,
  Inbox,
  Megaphone,
  MessageSquare,
  Monitor,
  Settings2,
  ShieldCheck,
  UserRound,
  Users,
} from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { useIdentityStore } from "../../stores/identity";
import { totalUnread, useChatStore } from "../../stores/chat";
import { unreadBroadcasts, useBroadcastStore } from "../../stores/broadcasts";
import { useNotificationStore } from "../../stores/notifications";
import { isOpen, useLockStore } from "../../stores/lock";
import { APP_TITLE, IS_ADMIN_APP } from "../../lib/flavor";

const items: { to: string; label: string; icon: LucideIcon; end?: boolean }[] = [
  { to: "/messages/all", label: "All Messages", icon: Inbox },
  { to: "/messages/unread", label: "Unread", icon: AtSign },
  { to: "/messages/saved", label: "Saved Messages", icon: Bookmark },
  { to: "/messages/dm", label: "Direct Messages", icon: MessageSquare },
  { to: "/messages/groups", label: "Groups", icon: Users },
  { to: "/broadcasts", label: "Broadcast", icon: Megaphone },
  { to: "/files", label: "Received Files", icon: FolderDown },
  { to: "/notifications", label: "Notifications", icon: Bell },
  { to: "/employees", label: "Active Employees", icon: UserCheck },
  { to: "/network/devices", label: "Network Devices", icon: Monitor },
  { to: "/network/settings", label: "Network Settings", icon: Settings2 },
];

export function NavRail() {
  const isAdmin = useIdentityStore((s) => s.status?.is_admin ?? false);
  const pendingCount = useIdentityStore((s) => s.pending.length);
  // Network Devices is an administrator's screen: listed on an administrator device
  // and while an administrator session is open (or before enrollment, when nothing
  // is locked). The core guards its data either way.
  const lockOpen = useLockStore((s) => isOpen(s.status));
  // The employee application has neither network screen.
  const shown = items.filter((i) =>
    i.to.startsWith("/network/") ? IS_ADMIN_APP && (i.to !== "/network/devices" || isAdmin || lockOpen) : true,
  );
  const unread = useChatStore((s) => totalUnread(s.conversations));
  const unreadBroadcast = useBroadcastStore((s) => unreadBroadcasts(s.broadcasts));
  // Which rail entries carry a count.
  const unreadNotifications = useNotificationStore((s) => s.unread);
  const counts: Record<string, number> = {
    "/messages/unread": unread,
    "/broadcasts": unreadBroadcast,
    "/notifications": unreadNotifications,
  };
  return (
    <nav className="glass rounded-[var(--radius-tile)] w-[76px] shrink-0 flex flex-col items-center py-3 gap-1">
      <div
        className="mb-3 h-11 w-11 rounded-2xl grid place-items-center text-white font-bold text-lg select-none"
        style={{
          background: "linear-gradient(135deg, var(--color-brand-400), var(--color-brand-700))",
          boxShadow: "0 8px 20px rgba(51,102,255,0.35)",
        }}
        title={APP_TITLE}
      >
        Q
      </div>
      {shown.map(({ to, label, icon: Icon }) => (
        <NavLink
          key={to}
          to={to}
          title={label}
          aria-label={(counts[to] ?? 0) > 0 ? `${label}, ${counts[to]} unread` : label}
          className={({ isActive }) =>
            clsx(
              "group relative h-11 w-11 rounded-xl grid place-items-center transition-all duration-150",
              isActive
                ? "bg-brand-500/15 text-brand-500"
                : "text-[var(--text-muted)] hover:bg-[var(--surface-2)] hover:text-[var(--text)]",
            )
          }
        >
          {({ isActive }) => (
            <>
              {isActive && (
                <span className="absolute left-[-14px] top-1/2 -translate-y-1/2 h-6 w-1 rounded-full bg-brand-500" />
              )}
              <Icon size={20} strokeWidth={1.8} />
              {(counts[to] ?? 0) > 0 && (
                <span className="absolute top-1 right-1 h-4 min-w-4 px-1 rounded-full bg-brand-500 text-[10px] font-semibold text-white grid place-items-center">
                  {counts[to] > 99 ? "99+" : counts[to]}
                </span>
              )}
            </>
          )}
        </NavLink>
      ))}
      <div className="flex-1" />
      {IS_ADMIN_APP && isAdmin && (
        <NavLink
          to="/admin"
          title="Administration"
          className={({ isActive }) =>
            clsx(
              "relative h-11 w-11 rounded-xl grid place-items-center transition-all",
              isActive
                ? "bg-brand-500/15 text-brand-500"
                : "text-[var(--text-muted)] hover:bg-[var(--surface-2)] hover:text-[var(--text)]",
            )
          }
        >
          <ShieldCheck size={20} strokeWidth={1.8} />
          {pendingCount > 0 && (
            <span className="absolute top-1 right-1 h-4 min-w-4 px-1 rounded-full bg-warning text-[10px] font-semibold text-black grid place-items-center">
              {pendingCount}
            </span>
          )}
        </NavLink>
      )}
      <NavLink
        to="/profile"
        title="Profile"
        className={({ isActive }) =>
          clsx(
            "h-11 w-11 rounded-xl grid place-items-center transition-all",
            isActive
              ? "bg-brand-500/15 text-brand-500"
              : "text-[var(--text-muted)] hover:bg-[var(--surface-2)] hover:text-[var(--text)]",
          )
        }
      >
        <UserRound size={20} strokeWidth={1.8} />
      </NavLink>
    </nav>
  );
}
