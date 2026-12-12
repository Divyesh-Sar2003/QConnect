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

## 3. Group and channel management (stage 3)

### What the reader sees

The details panel beside a conversation now opens for a department channel as well
as for a group. It shows the picture, the name and description, who created it and
on which day (by name), and the member list with each member's role: Creator,
Administrator, Member.

- **Group.** An administrator sees "Add a picture" / "Change picture" / "Remove",
  the pencil for name and description, the member and role controls and the
  permission switches. A member sees the same panel read-only: no picture buttons,
  no pencil, no role or remove controls, the switches greyed, and a line saying who
  can change it.
- **Channel.** The creator of the channel and administrators of the organization
  see the picture buttons and the pencil. Nobody sees Add, remove, role, permission
  or Leave controls: a note says that the members are the people of the department
  in the organization directory.

The picture is the avatar in the chat list, in the chat header and in the panel. A
change of picture is a line in the conversation ("Asha changed the group picture"),
like a rename.

### The picture

The owner's decision: it travels inside the signed `GroupUpdated` event, so it
needs no file transfer and reaches members who were away with the ordinary event
synchronization.

- `GroupUpdated.avatar` (`Option` of bytes, absent in older events). Absent: not
  changed. Empty: removed. Otherwise a JPEG. The unused `image` field is untouched.
- Made on the sender's device from the file the user picks
  (`files::make_avatar`): JPEG, PNG, GIF, WebP or BMP; turned the right way up;
  the middle square; 128 × 128; transparent parts on white; JPEG quality lowered
  from 85 until it is at most 24 KiB (`MAX_AVATAR_BYTES`). A file that does not
  decode as an image is refused and nothing is sent.
- Checked again by every device that applies the event (`group::avatar_ok`): at
  most 24 KiB, JPEG signature, at most 512 pixels a side, and it must decode
  completely. An event whose picture fails is rejected as a whole and kept in the
  log unapplied.
- Stored in `conversations.avatar` (BLOB, NULL without one; migration 0012).
  Handed to the interface as a `data:` URL on `ConversationView.avatar` and
  `GroupInfo.avatar`.

### Rules, and where they are enforced

All in `qtonz-sync`, when an event is applied, the same on every device:

| Conversation | Who may rename, describe, set the picture | Where |
|---|---|---|
| Group | its administrators (unchanged; the picture joins the rule for the name) | `group.rs`, replay |
| Channel | the employee who created it, and an active administrator of the organization by this device's directory | `channel.rs` (`may_manage`, `apply_update`), called from `apply.rs` |

A channel had no event for this before: its name and description were fixed at
creation. It now takes `GroupUpdated` (kind 11) in its own conversation; no new
event kind. Such an event may carry no permissions. The author does not have to be
in the department (a creator may have made the channel for another department).
From anybody else the event is not applied: it waits, as a message of someone the
directory does not list does, because the directory that makes its author an
administrator may only be late. Their own device refuses to write it at all.

What a channel is called is its creating event plus every accepted change in
canonical order `(lamport, time, id)`, recomputed on each change, so the order of
arrival does not matter.

Renaming, a new picture and membership changes never touch the conversation id
(the id of the creating event), the member list or the messages.

### Stated, not hidden

- An administrator of the organization who is not in the channel's department does
  not hold that channel on their computer (channels are only given to the
  department), so they have nothing to open and rename. The rule accepts their
  change; the interface cannot offer it. An administrator inside the department can.
- A creator who is not in the department can rename the channel but receives
  nothing from it, so their own copy does not show later changes made by others.
- Whether someone is an administrator is read from each device's directory when
  the event is applied. A device that joins the department after that person
  stopped being an administrator leaves their old change waiting, and shows the
  name without it.
- The protocol version stays 4. A computer still running an older build ignores
  the picture in a group and refuses a `GroupUpdated` in a channel, so it keeps the
  old channel name until it is updated. This belongs with the version 5 release
  the owner has decided on, when every computer is updated together.
- "Created on" is the time of the creating event, by the clock of the computer
  that created it.

### Where it is

| Part | File |
|---|---|
| The field, the size limit | `crates/qtonz-proto/src/events.rs` |
| Group rule, picture check | `crates/qtonz-sync/src/group.rs` |
| Channel rule and recomputation | `crates/qtonz-sync/src/channel.rs`, `apply.rs`, `engine.rs` (`author`) |
| Column, reading and writing | `migrations/0012_conversation_avatar.sql`, `repo/groups.rs`, `repo/channels.rs`, `repo/conversations.rs` |
| Making the picture | `crates/qtonz-core/src/files.rs` (`make_avatar`) |
| Operations, panel data, notices | `crates/qtonz-core/src/groups.rs` (`group_info`, `group_update`, `group_set_picture`), `api/messaging.rs` (`GroupInfo`) |
| Command | `groups_set_picture` (common list); `groups_info` and `groups_update` now also serve channels |
| Panel, avatars | `src/components/chat/GroupPanel.tsx`, `Avatar.tsx`, `ChatPane.tsx`, `ConversationList.tsx` |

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

### Stage 3 — 12 December 2026

**Automated.** `cargo fmt`, `cargo clippy -D warnings` (workspace, and the shell
with `--features admin`) clean; 315 Rust tests pass, 1 ignored; 20 frontend tests
pass; `tsc` clean; both frontends build. New tests:

| Test | What it proves |
|---|---|
| `a_group_picture_is_set_by_administrators_and_reaches_the_members` (core, two devices) | an administrator sets a picture from a file and the other device stores the same bytes (128 × 128 JPEG under the limit); a member's attempts to set, remove or rename fail and leave both event logs as they were; a text file named `.jpg` is refused; after a rename and a second picture both devices still have one group with the same id, members and the earlier message; the picture, name and messages survive a restart; removal reaches the restarted device |
| `a_channel_is_renamed_by_its_creator_and_not_by_another_member` (core, three devices) | the creator renames, describes and sets a picture and the other member receives them; the other member is refused and nothing changes on either device; a channel takes no permissions and no member changes; same conversation, members and messages afterwards |
| `channel_is_managed_by_its_creator_and_administrators_only` (sync) | a creator outside the department; an administrator inside it; a device that wrongly believes its user is an administrator sends a rename and the others do not apply it until their directory agrees; a forged non-image picture signed with the creator's key is stored and not applied; two concurrent renames end the same everywhere |
| `a_group_picture_that_is_not_one_is_refused_on_receipt` (sync) | text and an oversized payload, signed by the administrator's own key, are rejected by the receiver, and the rename in the same event with them |
| `a_picture_is_set_by_administrators_and_must_be_a_small_jpeg` (sync, replay) | member refused; truncated JPEG, PNG, too many bytes, too many pixels refused; change, remove; an event from before the field existed still decodes |

**Not checked.** Nothing of this stage was looked at on screen: the application
was not started. The panel for a group and for a channel, the picture in the list
and the header, and the file picker are covered by the type check and the builds
only. A picture set by an administrator of the organization from outside the
department is covered at the rule (the sync test uses one inside the department);
the interface has no way to do it, as §3 says. A photograph with a rotation tag
was not tried. A computer on an older build beside an updated one was not tried.
