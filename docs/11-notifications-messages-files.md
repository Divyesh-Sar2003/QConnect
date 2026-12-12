# 11 — Notifications, messages, groups, files, navigation (round H)

Built in stages, each reported before the next begins. This file is the record of
what was found, what was decided and what was built.

## 1. What existed before this round (stage 1, 12 December 2026)

| Area | There | Not there |
|---|---|---|
| Notifications | System notifications for messages, mentions, broadcasts, reactions; mute; Do not disturb | A click did nothing; no sound for messages; nothing for files or replies; no switch per kind |
| Groups | Rename, description, members, administrators, permissions, leave; stable identity | Picture (the protocol field existed unused); creator in the panel |
| Messages | Reply with jump, edit with history, delete for me, delete for everyone with progress, reactions, star, full-text search | Context menu, forward, mark as unread, copy, Saved Messages, delete chat |
| Notes to Self | Nothing (`open_dm` refuses one's own ID) | |
| Files | Attach, drag and drop, several files, SHA-256 check, safe names, resume, speed, cancel, retry | Accept/decline, Documents/Received Files, a Received Files screen, time remaining, word back to the sender |
| Chat list | Unread count, preview, time, muted, pinned, kind, last sender, message search | Notes to Self on top, mark as unread, a menu per row, search by name |

Owner's decisions: the application's own popup window (§2); nothing is downloaded
before Accept, with a switch for pictures; department channels keep their members
from the directory; the new event kinds make this protocol version 5, and every
computer is updated together when that part is released.

## 2. Notification popups (stage 2)

### What the reader sees

A card at the bottom-right corner of the screen, above the task bar, while the main
window is not in front. It slides in from the bottom, stays six and a half seconds
(longer while the pointer is on it) and slides out. Up to three at once; a fourth
replaces the oldest. Each card shows:

- the category, in its own colour: Direct message, Group message, Channel message,
  Company / Department broadcast, Mention, Reply, Reaction, File;
- the group, channel or department it is in;
- who it is from, and up to two lines of the message; a message that is only a file
  shows the file's name.

A click opens the main window (from the tray, from minimized, or from behind other
windows; the one window, never a second) at that conversation, scrolled to that
message and highlighted. A broadcast opens on the Broadcast screen. The X dismisses
the card.

Each category has its own short sound. Sounds are played when the popup is shown and
also while the window is in front, unless the reader is looking at that very
conversation.

### Why a window of our own

The operating systems' notifications cannot be animated, and with the notification
plugin in use a click on one does not come back to the application on the desktop,
so it could not open the conversation. The popup is a second, small window of the
application: no frame, always on top, not in the task bar, and not focusable, so it
never takes the keyboard from whoever is typing elsewhere. It is as large as its
cards and hidden without any.

What that costs: the popup does not follow the operating system's own quiet modes
(Windows Focus Assist, macOS Focus). The application's Do not disturb does apply.
If the window cannot be created, the operating system's notification is used
instead, as before.

### Rules

- Never for one's own message.
- Do not disturb, a muted conversation, or "Show notification popups" off: nothing.
- A switch per kind: direct messages, groups, channels, broadcasts, files
  (Notifications ▸ Popups; this computer only).
- A mention, and an answer to one of the reader's own messages, are told whatever
  the switches of the kinds say. A mention also overrides mute, as before.
- Once per message: every notification has a key (`message:<id>`,
  `reaction:<id>`), and the shell shows one card per key however often the same
  news is reported (`ToastState::first_time`). The sync engine already counts an
  event as new only the first time it is applied.

### Where it is

| Part | File |
|---|---|
| What a notification carries, the switches | `crates/qtonz-core/src/chat.rs` (`notification_for`), `source.rs`, `config.rs` (`UiConfig`) |
| The popup window, its commands, once-only | `src-tauri/src/toast.rs`, `capabilities/toast.json` |
| Deciding to announce | `src-tauri/src/events.rs` (`announce`) |
| The popup's page | `src/toast/ToastApp.tsx`, `toast.css`; chosen by window label in `src/main.tsx` |
| Click and sound in the main window | `src/components/layout/NotificationBridge.tsx`, `src/lib/sounds.ts` |
| Preferences | `src/views/NotificationsView.tsx` |

The popup's page asks the core for nothing; it shows what the shell hands it. Its
capability allows events only.

### Not in stage 2

Popups for an incoming file request and for a transfer that finished or failed
arrive with the new transfer workflow in stage 6; the `file` category, its switch
and its sound are already there, and a message that carries a file is announced.

## Progress

### Stage 2 — 12 December 2026

**Automated.** `cargo fmt --check` and `cargo clippy -D warnings` clean (workspace,
and the shell in both builds); 308 Rust tests pass, 1 ignored; 20 frontend tests
pass; `tsc` clean. New tests:
`a_notification_says_what_it_is_and_follows_the_switches`,
`a_notification_is_filed_by_what_it_is_to_the_reader`,
`a_notification_is_announced_once_however_often_it_is_reported`.

**On screen**, Windows 11, release programs on scratch data (one Admin, one
employee):

| Checked | Result |
|---|---|
| Direct message while the receiver's window is hidden | card after about a second: "Direct message", sender, preview |
| Keyboard focus | the foreground window was the same before and after the card appeared |
| Place on the screen | bottom-right corner, above the task bar, round corners (screenshot of that corner) |
| Three messages in a row | three cards stacked, the window as tall as they are |
| Click on a card | the hidden main window came back at that conversation with the message on screen; the cards left |
| Cards left alone | gone after their time; the popup window hidden again |
| Group message | "Group message", the group's name, sender, preview |
| Groups switched off | no card for a group message |
| A mention with groups switched off | card "Mention" |
| Window in front | no card |

**Not checked.** The sounds by ear (they are played by the main window; nothing
here can listen). macOS and Linux: the popup window, that it does not take the
keyboard, and the corner it sits in need a person at such a computer. A popup
for a channel message, a broadcast and a reaction on screen (the same path with
another label; their wording is covered by tests).
