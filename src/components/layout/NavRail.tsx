import { NavLink } from "react-router";
import { clsx } from "clsx";
import {
  AtSign,
  Building2,
  Inbox,
  MessageSquare,
  Monitor,
  Settings2,
  ShieldCheck,
  Star,
  UserRound,
  Users,
} from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { useIdentityStore } from "../../stores/identity";
import { totalUnread, useChatStore } from "../../stores/chat";

const items: { to: string; label: string; icon: LucideIcon; end?: boolean }[] = [
  { to: "/messages/all", label: "All Messages", icon: Inbox },
  { to: "/messages/unread", label: "Unread", icon: AtSign },
  { to: "/messages/starred", label: "Starred", icon: Star },
  { to: "/messages/dm", label: "Direct Messages", icon: MessageSquare },
  { to: "/messages/groups", label: "Groups", icon: Users },
  { to: "/departments", label: "Departments", icon: Building2 },
  { to: "/network/devices", label: "Network Devices", icon: Monitor },
  { to: "/network/settings", label: "Network Settings", icon: Settings2 },
];

export function NavRail() {
  const isAdmin = useIdentityStore((s) => s.status?.is_admin ?? false);
  const pendingCount = useIdentityStore((s) => s.pending.length);
  const unread = useChatStore((s) => totalUnread(s.conversations));
  return (
    <nav className="glass rounded-[var(--radius-tile)] w-[76px] shrink-0 flex flex-col items-center py-3 gap-1">
      <div
        className="mb-3 h-11 w-11 rounded-2xl grid place-items-center text-white font-bold text-lg select-none"
        style={{
          background: "linear-gradient(135deg, var(--color-brand-400), var(--color-brand-700))",
          boxShadow: "0 8px 20px rgba(51,102,255,0.35)",
        }}
        title="QTONZ CONNECT"
      >
        Q
      </div>
      {items.map(({ to, label, icon: Icon }) => (
        <NavLink
          key={to}
          to={to}
          title={label}
          aria-label={to === "/messages/unread" && unread > 0 ? `${label}, ${unread} unread` : label}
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
              {to === "/messages/unread" && unread > 0 && (
                <span className="absolute top-1 right-1 h-4 min-w-4 px-1 rounded-full bg-brand-500 text-[10px] font-semibold text-white grid place-items-center">
                  {unread > 99 ? "99+" : unread}
                </span>
              )}
            </>
          )}
        </NavLink>
      ))}
      <div className="flex-1" />
      {isAdmin && (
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
