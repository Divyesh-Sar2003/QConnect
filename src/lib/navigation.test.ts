import { test } from "node:test";
import assert from "node:assert/strict";
import {
  FOOT_NAV,
  LEGACY_REDIRECTS,
  MAIN_NAV,
  SECTION_TITLES,
  activeNavId,
  badgeText,
  chatRoute,
  chipPath,
  cleanPath,
  navAriaLabel,
} from "./navigation.ts";
import type { NavEntry } from "./navigation.ts";

// As the Admin application's rail adds them; the names live in the rail, not here.
const ADMIN: NavEntry[] = [
  { id: "devices", to: "/network/devices", label: "Network Devices" },
  { id: "network", to: "/network/settings", label: "Network Settings" },
  { id: "admin", to: "/admin", label: "Administration" },
];
const ALL = [...MAIN_NAV, ...ADMIN, ...FOOT_NAV];

test("the rail lists places, in this order, and no filters", () => {
  assert.deepEqual(
    MAIN_NAV.map((e) => e.label),
    ["Chats", "Groups", "Channels", "Broadcasts", "Employees", "Saved Messages", "Received Files", "Notifications"],
  );
  assert.deepEqual(
    FOOT_NAV.map((e) => e.label),
    ["Profile", "Settings"],
  );
  const labels = [...MAIN_NAV, ...FOOT_NAV].map((e) => e.label);
  for (const gone of ["Unread", "Direct Messages", "All Messages"]) assert.ok(!labels.includes(gone));
  // Every entry has its own id and its own path.
  assert.equal(new Set(ALL.map((e) => e.id)).size, ALL.length);
  assert.equal(new Set(ALL.map((e) => e.to)).size, ALL.length);
});

test("nothing of the administrator's screens is named in the shared list", () => {
  const text = JSON.stringify([MAIN_NAV, FOOT_NAV, LEGACY_REDIRECTS, SECTION_TITLES]);
  for (const word of ["/network", "/admin", "Network", "Administration"]) assert.ok(!text.includes(word), word);
});

test("every path a version of the application used still leads somewhere", () => {
  assert.deepEqual(chatRoute("all"), { section: "chats", filter: "all" });
  assert.deepEqual(chatRoute(undefined), { section: "chats", filter: "all" });
  // Once rail entries, now chips of Chats.
  assert.deepEqual(chatRoute("unread"), { section: "chats", filter: "unread" });
  assert.deepEqual(chatRoute("dm"), { section: "chats", filter: "direct" });
  assert.deepEqual(chatRoute("groups"), { section: "groups", filter: "groups" });
  assert.deepEqual(chatRoute("channels"), { section: "channels", filter: "channels" });
  assert.deepEqual(chatRoute("saved"), { section: "saved", filter: "saved" });
  // Renamed, and unknown.
  assert.deepEqual(chatRoute("starred"), { redirect: "/messages/saved" });
  assert.deepEqual(chatRoute("direct"), { redirect: "/messages/dm" });
  assert.deepEqual(chatRoute("nonsense"), { redirect: "/messages/all" });
  assert.deepEqual(chatRoute(""), { redirect: "/messages/all" });
  assert.equal(LEGACY_REDIRECTS["/departments"], "/employees");
  // A redirect never leads to another redirect.
  for (const name of ["starred", "direct", "nonsense"]) {
    const to = chatRoute(name).redirect as string;
    assert.equal(chatRoute(to.split("/").pop()).redirect, undefined);
  }
  for (const to of Object.values(LEGACY_REDIRECTS)) assert.ok(activeNavId(to, ALL) != null);
});

test("the chips of Chats have the paths of the entries they replaced", () => {
  assert.equal(chipPath("all"), "/messages/all");
  assert.equal(chipPath("unread"), "/messages/unread");
  assert.equal(chipPath("direct"), "/messages/dm");
  for (const chip of ["all", "unread", "direct"] as const) {
    const r = chatRoute(chipPath(chip).split("/").pop());
    assert.deepEqual([r.section, r.filter], ["chats", chip]);
  }
  assert.deepEqual(Object.keys(SECTION_TITLES), ["chats", "groups", "channels", "saved"]);
});

test("the current place is marked for every path, old and new", () => {
  const cases: [string, string | null][] = [
    ["/messages/all", "chats"],
    ["/messages/unread", "chats"],
    ["/messages/dm", "chats"],
    ["/messages/groups", "groups"],
    ["/messages/channels", "channels"],
    ["/messages/saved", "saved"],
    ["/broadcasts", "broadcasts"],
    ["/employees", "employees"],
    ["/files", "files"],
    ["/notifications", "notifications"],
    ["/profile", "profile"],
    ["/settings", "settings"],
    ["/network/devices", "devices"],
    ["/network/settings", "network"],
    ["/network/settings/discovery", "network"],
    ["/admin", "admin"],
    ["/", null],
    ["/nowhere", null],
    // Not a place of its own, and not Settings: only whole path parts count.
    ["/settings-old", null],
    ["/filesystem", null],
  ];
  for (const [path, id] of cases) assert.equal(activeNavId(path, ALL), id, path);
  // Exactly one entry is current for each path of a place.
  for (const e of ALL) assert.equal(activeNavId(e.to, ALL), e.id);
  // Without the administrator's entries their paths belong to nothing.
  assert.equal(activeNavId("/network/devices", [...MAIN_NAV, ...FOOT_NAV]), null);
  assert.equal(activeNavId("/admin", [...MAIN_NAV, ...FOOT_NAV]), null);
});

test("a path is compared without its ending slash, query or fragment", () => {
  assert.equal(cleanPath("/files/"), "/files");
  assert.equal(cleanPath("/files?x=1"), "/files");
  assert.equal(cleanPath("/files#top"), "/files");
  assert.equal(cleanPath("/"), "/");
  assert.equal(cleanPath(""), "/");
  assert.equal(activeNavId("/messages/all/", ALL), "chats");
});

test("a count on the rail: nothing for none, capped at 99+", () => {
  assert.equal(badgeText(0), null);
  assert.equal(badgeText(null), null);
  assert.equal(badgeText(undefined), null);
  assert.equal(badgeText(-3), null);
  assert.equal(badgeText(Number.NaN), null);
  assert.equal(badgeText(1), "1");
  assert.equal(badgeText(99), "99");
  assert.equal(badgeText(100), "99+");
  assert.equal(navAriaLabel("Chats", 0), "Chats");
  assert.equal(navAriaLabel("Chats", 4), "Chats, 4 unread");
  assert.equal(navAriaLabel("Chats", 250), "Chats, 250 unread");
  assert.equal(navAriaLabel("Received Files", 2, "waiting for your answer"), "Received Files, 2 waiting for your answer");
});
