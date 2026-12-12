import { Link, useLocation } from "react-router";
import {
  Bell,
  Bookmark,
  Contact,
  FolderDown,
  Hash,
  Megaphone,
  MessagesSquare,
  Monitor,
  Network,
  Settings,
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
import { pendingFilesTotal } from "../../lib/chatList";
import { FOOT_NAV, MAIN_NAV, activeNavId, badgeText, navAriaLabel } from "../../lib/navigation";
import type { NavEntry } from "../../lib/navigation";

/** One stroke width for every icon of the rail. */
const STROKE = 1.8;

const ICONS: Record<string, LucideIcon> = {
  chats: MessagesSquare,
  groups: Users,
  channels: Hash,
  broadcasts: Megaphone,
  employees: Contact,
  saved: Bookmark,
  files: FolderDown,
  notifications: Bell,
  profile: UserRound,
  settings: Settings,
  devices: Monitor,
  network: Network,
  admin: ShieldCheck,
};

/**
 * The administrator's places. They exist in the Admin application only: in the
 * employee application this list is empty when it is built, so neither their names
 * nor their paths are in its files.
 */
const ADMIN_NAV: NavEntry[] = IS_ADMIN_APP
  ? [
      { id: "devices", to: "/network/devices", label: "Network Devices" },
      { id: "network", to: "/network/settings", label: "Network Settings" },
      { id: "admin", to: "/admin", label: "Administration" },
    ]
  : [];

interface Count {
  n: number;
  /** What the number counts, for a screen reader and the tooltip. */
  what: string;
  tone?: "warning";
}

function Item({ entry, active, count }: { entry: NavEntry; active: boolean; count?: Count }) {
  const Icon = ICONS[entry.id] ?? MessagesSquare;
  const badge = badgeText(count?.n);
  const label = navAriaLabel(entry.label, count?.n, count?.what);
  return (
    <Link
      to={entry.to}
      // The label is hidden while the rail is collapsed: the tooltip says it then.
      title={label}
      aria-label={label}
      aria-current={active ? "page" : undefined}
      data-nav={entry.id}
      className="nav-item"
    >
      <Icon size={19} strokeWidth={STROKE} className="shrink-0" aria-hidden />
      <span className="nav-label">{entry.label}</span>
      {badge && (
        <span className="nav-badge" data-tone={count?.tone} aria-hidden>
          {badge}
        </span>
      )}
    </Link>
  );
}

/**
 * The places of the application (docs/11 §7): Chats, Groups, Channels, Broadcasts,
 * Employees, Saved Messages, Received Files, Notifications; in the Admin
 * application the administrator's three; Profile and Settings at the bottom.
 *
 * Icons with a label beside each. In a narrow or a low window the rail collapses
 * to icons with tooltips (`.nav-rail` in `index.css`); the middle part scrolls
 * when the window is too low for every entry, and Profile and Settings stay in
 * view.
 */
export function NavRail() {
  const { pathname } = useLocation();
  const isAdmin = useIdentityStore((s) => s.status?.is_admin ?? false);
  const pendingCount = useIdentityStore((s) => s.pending.length);
  // Network Devices is an administrator's screen: listed on an administrator device
  // and while an administrator session is open (or before enrollment, when nothing
  // is locked). The core guards its data either way.
  const lockOpen = useLockStore((s) => isOpen(s.status));
  const admin = ADMIN_NAV.filter((e) =>
    e.id === "devices" ? isAdmin || lockOpen : e.id === "admin" ? isAdmin : true,
  );
  const unread = useChatStore((s) => totalUnread(s.conversations));
  const pendingFiles = useChatStore((s) => pendingFilesTotal(s.conversations));
  const unreadBroadcast = useBroadcastStore((s) => unreadBroadcasts(s.broadcasts));
  const unreadNotifications = useNotificationStore((s) => s.unread);
  // Which entries carry a count.
  const counts: Record<string, Count> = {
    chats: { n: unread, what: "unread" },
    broadcasts: { n: unreadBroadcast, what: "unread" },
    notifications: { n: unreadNotifications, what: "unread" },
    files: { n: pendingFiles, what: pendingFiles === 1 ? "file waiting for your answer" : "files waiting for your answer" },
    admin: { n: pendingCount, what: "waiting for approval", tone: "warning" },
  };
  const active = activeNavId(pathname, [...MAIN_NAV, ...admin, ...FOOT_NAV]);
  const item = (e: NavEntry) => <Item key={e.id} entry={e} active={active === e.id} count={counts[e.id]} />;

  return (
    <nav className="nav-rail glass rounded-[var(--radius-tile)]" aria-label="Main">
      <div className="nav-brand" title={APP_TITLE}>
        <span
          className="nav-logo"
          style={{
            background: "linear-gradient(135deg, var(--color-brand-400), var(--color-brand-700))",
            boxShadow: "0 8px 20px rgba(51,102,255,0.35)",
          }}
          aria-hidden
        >
          Q
        </span>
        {/* Two lines in the Admin application: the whole name does not fit on one. */}
        <span className="nav-label min-w-0 leading-tight">
          <span className="block font-semibold text-[13px] tracking-tight text-[var(--text)] truncate">QTONZ CONNECT</span>
          {IS_ADMIN_APP && (
            <span className="block text-[10.5px] font-semibold uppercase tracking-[0.14em] text-brand-400">Admin</span>
          )}
        </span>
      </div>
      {/* Scrolls by itself when the window is too low for every entry. */}
      <div className="nav-scroll">
        {MAIN_NAV.map(item)}
        {admin.length > 0 && (
          <>
            <div className="nav-rule" role="separator" />
            {admin.map(item)}
          </>
        )}
      </div>
      <div className="nav-foot">
        <div className="nav-rule" role="separator" />
        {FOOT_NAV.map(item)}
      </div>
    </nav>
  );
}
