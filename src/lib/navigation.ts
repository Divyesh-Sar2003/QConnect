/**
 * The places of the application and the paths that lead to them (round H, stage
 * 7). Kept free of the DOM, of the router and of the build flavour so that it can
 * be tested with `node --test`.
 *
 * The rail lists places, not filters: "Unread" and "Direct Messages", which were
 * entries of their own, are filter chips of "Chats" now. Their paths
 * (`/messages/unread`, `/messages/dm`) still work and open Chats with that chip.
 *
 * The administrator's entries are not named here. They are handed in by the rail,
 * which leaves them out of the employee application when it is built.
 */

export interface NavEntry {
  /** Stable name of the place. */
  id: string;
  /** Where its link leads. */
  to: string;
  label: string;
  /** The name under the icon, where the full one is too long for the rail. */
  short?: string;
  /**
   * Other paths that show this place as the current one. A path matches when it is
   * equal to one of these (or to `to`), or continues one of them after a `/`.
   */
  also?: string[];
}

/** The places every user has, in the order of the rail. */
export const MAIN_NAV: NavEntry[] = [
  { id: "chats", to: "/messages/all", label: "Chats", also: ["/messages/unread", "/messages/dm"] },
  { id: "groups", to: "/messages/groups", label: "Groups" },
  { id: "channels", to: "/messages/channels", label: "Channels" },
  { id: "broadcasts", to: "/broadcasts", label: "Broadcasts" },
  { id: "employees", to: "/employees", label: "Employees" },
  { id: "saved", to: "/messages/saved", label: "Saved Messages", short: "Saved" },
  { id: "files", to: "/files", label: "Received Files", short: "Files" },
  { id: "notifications", to: "/notifications", label: "Notifications", short: "Alerts" },
];

/** The two at the bottom of the rail. */
export const FOOT_NAV: NavEntry[] = [
  { id: "profile", to: "/profile", label: "Profile" },
  { id: "settings", to: "/settings", label: "Settings" },
];

function under(pathname: string, base: string): boolean {
  return pathname === base || pathname.startsWith(`${base}/`);
}

/** The path without a trailing slash, a query or a fragment. */
export function cleanPath(pathname: string): string {
  const p = pathname.split(/[?#]/)[0].replace(/\/+$/, "");
  return p === "" ? "/" : p;
}

/**
 * The entry a path belongs to, or `null` for a path of no place. The most specific
 * match wins, so `/messages/saved` is Saved Messages although Chats begins with
 * `/messages` too.
 */
export function activeNavId(pathname: string, entries: NavEntry[]): string | null {
  const path = cleanPath(pathname);
  let best: { id: string; length: number } | null = null;
  for (const e of entries) {
    for (const base of [e.to, ...(e.also ?? [])]) {
      if (under(path, base) && (best == null || base.length > best.length)) best = { id: e.id, length: base.length };
    }
  }
  return best?.id ?? null;
}

/* ------------------------------------------------------- the messages screen */

/** What `/messages/<name>` shows. */
export type ChatSection = "chats" | "groups" | "channels" | "saved";

export type ChatRoute =
  /** A screen: the section, and for Chats the filter chip. */
  | { section: ChatSection; filter: "all" | "unread" | "direct" | "groups" | "channels" | "saved"; redirect?: undefined }
  /** A name of an earlier version, or an unknown one: go there instead. */
  | { redirect: string; section?: undefined; filter?: undefined };

/**
 * Where the last part of a `/messages/…` path leads. Every path an earlier
 * version used still lands somewhere: `unread` and `dm` open Chats with their
 * chip, `starred` became Saved Messages, and an unknown name is All.
 */
export function chatRoute(name: string | undefined): ChatRoute {
  switch (name ?? "all") {
    case "all":
      return { section: "chats", filter: "all" };
    case "unread":
      return { section: "chats", filter: "unread" };
    case "dm":
      return { section: "chats", filter: "direct" };
    case "direct":
      return { redirect: "/messages/dm" };
    case "groups":
      return { section: "groups", filter: "groups" };
    case "channels":
      return { section: "channels", filter: "channels" };
    case "saved":
      return { section: "saved", filter: "saved" };
    case "starred":
      return { redirect: "/messages/saved" };
    default:
      return { redirect: "/messages/all" };
  }
}

/** The path of a filter chip of Chats. */
export function chipPath(chip: "all" | "unread" | "direct"): string {
  return chip === "direct" ? "/messages/dm" : `/messages/${chip}`;
}

/** The heading above the list of each section. */
export const SECTION_TITLES: Record<ChatSection, string> = {
  chats: "Chats",
  groups: "Groups",
  channels: "Channels",
  saved: "Saved Messages",
};

/** Paths of screens that no longer exist, and where each leads now. */
export const LEGACY_REDIRECTS: Record<string, string> = {
  "/departments": "/employees",
};

/* ------------------------------------------------------------------- badges */

/** The text of a count on the rail: nothing for zero, "99+" beyond 99. */
export function badgeText(count: number | null | undefined): string | null {
  if (!count || !Number.isFinite(count) || count <= 0) return null;
  return count > 99 ? "99+" : String(Math.floor(count));
}

/** What a screen reader hears for an entry with a count. */
export function navAriaLabel(label: string, count: number | null | undefined, what = "unread"): string {
  return badgeText(count) ? `${label}, ${Math.floor(count as number)} ${what}` : label;
}
