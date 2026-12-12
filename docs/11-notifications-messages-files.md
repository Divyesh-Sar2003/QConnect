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
- **Channel.** The creator of the channel, and whoever holds the permission to
  create channels (stage 8, §8), see the picture buttons and the pencil. Nobody sees Add, remove, role, permission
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
| Channel | the employee who created it, always; anyone else only if they held a channel grant (the permission to create channels) in the signed directory at the time the change states. Being an administrator of the organization gives no say. (Rewritten in stage 8, §8.) | `channel.rs` (`may_manage_at`, `apply_update`, `recompute`), `engine.rs` (`validate`), called from `apply.rs` |

A channel had no event for this before: its name and description were fixed at
creation. It now takes `GroupUpdated` (kind 11) in its own conversation; no new
event kind. Such an event may carry no permissions. The author does not have to be
in the department (a creator may have made the channel for another department).
From anybody else the event is refused when it arrives: not stored, not
acknowledged, so a device whose directory is only late is offered it again
(stage 8; before that it was stored and waited for ever). Their own device
refuses to write it at all.

What a channel is called is its creating event plus every accepted change in
canonical order `(lamport, time, id)`, recomputed on each change, so the order of
arrival does not matter.

Renaming, a new picture and membership changes never touch the conversation id
(the id of the creating event), the member list or the messages.

### Stated, not hidden

- A holder of the permission to create channels who is not in the channel's
  department does not hold that channel on their computer (channels are only
  given to the department), so they have nothing to open and rename. The rule
  accepts their change; the interface cannot offer it. One inside the department
  can.
- A creator who is not in the department can rename the channel but receives
  nothing from it, so their own copy does not show later changes made by others.
- Until stage 8, "an administrator of the organization" could also manage a
  channel, read from each device's directory at the moment the event was applied:
  two devices could disagree for good. §8 (findings 2 and 3) replaced that.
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

## 4. Message actions, forwarding, Saved Messages, deleting a chat (stage 4)

### What the reader sees

- **A menu on every message.** A right click on a message, or the "More" button in
  the row of buttons that appears over it, opens: Reply, Forward, Edit Message, Mark
  as Unread, Move to Saved Messages (Remove from Saved Messages on one that is
  saved), Copy Message, Copy Text, Delete Message — always these eight, in this
  order. One that cannot be used is grey and says why when the pointer rests on it.
  Escape closes it, the arrow keys, Home and End move, Enter activates. Everywhere
  else the right click still opens Back / Refresh; the two are never open together.
- **Forward.** A dialog lists the direct conversations, groups and channels one may
  write in (never a broadcast), with a search by name; one or several are ticked.
  Each receives a new message with the same text and files, with "Forwarded from
  <name>" above it.
- **Mark as unread.** The conversation is closed and shows as unread from that
  message on: badge, the Unread filter and the count on the rail. Also in the new
  "More" menu of the chat header, for the whole conversation.
- **Saved Messages** has taken the place of Starred, in the rail and as a screen.
  Every entry says which conversation it came from, who wrote it and when, with
  "Go to message" and "Remove". The bookmark button over a message saves it too.
- **Copy Message** puts `Sender name, date time: text` on the clipboard, with a
  `[File: name]` line per file. **Copy Text** copies what is selected inside that
  message, or the whole text when nothing is.
- **Delete Message** opens the dialog that existed (for me / for everyone); its
  wording is unchanged. On a message already deleted for everyone only "Delete for
  me" is offered.
- **Delete chat**, in the "More" menu of the chat header, asks first and says
  plainly: it only removes the chat from this computer, the others keep their copy,
  nothing is sent, in a group or channel one stays a member, and the chat returns
  with only the new messages when one arrives.

### Rules

| Action | Rule | Enforced in |
|---|---|---|
| Reply | not on a deleted message; only where one may write | `src/lib/messageMenu.ts`; the message itself by `qtonz-sync` as before |
| Edit Message | one's own message, with text, not deleted, while a member, inside the organization's edit window (`message_edit_window_min`, 0 = no limit) | offered by `messageMenu.ts`; decided by `edit_message` (window) and `qtonz-sync` (author), as before |
| On a deleted message | nothing but Delete Message, and there only "for me" | `messageMenu.ts`, `ChatPane.tsx` |
| Forward | the message is on this device, not hidden, not deleted; at most 30 targets; each target decides by its own rules whether this employee may post (member; in a group where only administrators post, an administrator); a broadcast is never a target; a target that refuses is reported and the others still receive it | `actions.rs` (`forward_message`), `qtonz-sync::apply` |
| Forwarded origin | names the first author: a forward of a forward keeps it; employee id of at most 64 characters, name of at most 128 without control characters, otherwise the whole event is rejected | `apply.rs` (`forwarded_ok`) |
| Forwarded files | only a file this device holds (`local`, still on disk, right size); the others are left out and named to the user; a message that is only such a file is not forwarded at all | `actions.rs` |
| Mark as unread | this device only; no event; ends when the conversation is read | `repo/conversations.rs`, `repo/messages.rs` (`recompute_unread`), `mark_read` |
| Saved Messages | this device only; a deleted message cannot be saved; an edit of the original changes the copy; a deletion for everyone removes the copy's text and file names and leaves the entry saying "This message was deleted" | `repo/saved.rs`, called from `messages::apply_edit` / `apply_delete` |
| Delete chat | this device only; no event is written or removed; not for a broadcast | `repo/conversations.rs` (`delete_chat`), `actions.rs` |

### Forwarding

`MessageCreated` has a new optional field, `forwarded_from { employee_id,
display_name }`. It is left out of every message that is not a forward, so such a
message is encoded exactly as before, and an event written before the field existed
decodes with it absent (both tested). An older build ignores the field: it shows a
forward as an ordinary message of the forwarder. No new event kind; the protocol
version stays 4.

The name travels with the id because the reader's directory may not list the
original author; where it does, the directory's name is shown instead. An employee
id is never shown.

**The origin is what the forwarder's device says.** The original message is not
part of the event and nobody else can check it. The forward is signed by the
forwarder and shown as sent by them.

**A forward is a new message of the forwarder.** Deleting the original for everyone
does not remove forwards of it, and their files stay with them.

**Who may fetch a forwarded file.** The file server gives a file to a trusted device
whose employee is a current member of the conversation named in the request, if a
live message of that conversation names the file and this device holds it
(`CoreAuthority::locate`, `attachments::servable`). The forward is such a message in
the target conversation, and the forwarder's device marks it as held at once because
the forwarder wrote that message and has the bytes under the same hash. (Only for
one's own message: since stage 8 a message of somebody else that names a file
already on this device is a request like any other; §8, finding 4.) So a member of the target conversation
who was never in the original one downloads the file from the forwarder (tested with
three devices).

### Mark as unread

One nullable column, `conversations.marked_unread_from`: the Lamport value the
conversation is unread from. `recompute_unread` counts other people's visible
messages after `min(read marker, mark − 1)`, and never returns 0 while the mark
stands. No `ReadMarker` is written, so the other members' "read" ticks do not move.
`mark_read` clears the mark first; if nothing new arrived since the last real read,
it writes no event either. `ConversationRow.marked_unread` tells the interface.

Commands for the list of stage 7: `conversations_mark_unread(conversation_id,
unread)` — true marks from the newest message somebody else wrote, false takes the
mark away without telling anyone that it was read.

### Saved Messages

Table `saved_messages`: message id, conversation id, title and kind at the time,
sender id and name at the time, text, sending time, saving time, a JSON list of the
files (hash, name, size, type), and `deleted`. The migration copies every starred
message that still has its text into it. `messages.is_starred` stays in the table
and is no longer read; `MessageRow.is_starred` became `is_saved`.

A file of a saved message is opened through the original message's attachment row,
so it opens while the file is still on this device and says "not on this computer"
otherwise. "Go to message" is offered while the chat is in the list and the message
is not hidden.

### Delete chat

`conversations::delete_chat` puts every message the conversation holds into
`hidden_messages` (the "delete for me" table), sets `is_archived` — the column
that existed unused; the list already left such rows out — and remembers the
Lamport value in `cleared_lamport`, up to which the group's change notices are left
out too. It also takes the pin and an unread mark away. The event log, the sync
frontiers and the membership are untouched.

`apply_pending` clears `is_archived` when it has applied a new message; nothing
else brings a chat back (a read marker, a reaction, an edit or a deletion of a
hidden message does not). Opening a direct conversation again from the directory
brings it back empty.

### Stated, not hidden

- A deleted group or channel chat with no new message cannot be opened from
  anywhere in the interface until somebody writes in it. The dialog says that it
  returns with a new message.
- A message that arrives late but was written before the chat was deleted (its
  author was offline) is new to this device and is shown.
- The files of a deleted chat stay on disk: other members may still fetch them from
  this device, and Saved Messages may still open them.
- Saved entries show the names as they were when the message was saved.
- "Edit Message" is offered by the edit window read when the list was loaded and
  again each time the menu opens; the core decides when the edit is made.
- On macOS a right click selects the word under the pointer before the menu opens,
  so "Copy Text" would copy that word there. Not tried.

### Where it is

| Part | File |
|---|---|
| The field, the name limit | `crates/qtonz-proto/src/events.rs` (`ForwardedFrom`) |
| Columns, table, stars to saved | `migrations/0013_message_actions.sql` |
| Saved Messages | `crates/qtonz-store/src/repo/saved.rs` |
| Unread mark, delete chat | `repo/conversations.rs`; unread count, forwarded columns in `repo/messages.rs`; `repo/attachments.rs` (`carried`) |
| Origin check, a chat coming back | `crates/qtonz-sync/src/apply.rs` |
| Operations | `crates/qtonz-core/src/actions.rs`; `messaging.rs` (`mark_read`, `open_dm`, `can_post`); `groups.rs` (notices) |
| Commands (common list) | `messages_forward`, `messages_mark_unread`, `messages_edit_window`, `conversations_mark_unread`, `conversations_delete`, `saved_add`, `saved_remove`, `saved_list`; `messages_star` and `messages_starred` are gone |
| Menu rules, copy formats | `src/lib/messageMenu.ts` (+ test) |
| Menu, dialogs, screen | `src/components/chat/MessageMenu.tsx`, `ForwardDialog.tsx`, `SavedList.tsx`, `ChatPane.tsx`, `MessageBubble.tsx`; `AppContextMenu.tsx` stands back for a message |

## 5. Swipe to reply and Notes to Self (stage 5)

### Swipe to reply

**What the reader sees.** A message can be pulled sideways with the mouse: press
on it and drag towards the free side of the conversation — somebody else's message
(on the left) to the right, one's own (on the right) to the left. The bubble
follows the pointer, a reply arrow appears where it was and grows; at 64 pixels
the arrow turns solid. Letting go there puts the composer into reply mode for that
message with the keyboard in the text box; letting go earlier lets the bubble go
back and does nothing. A sideways scroll with two fingers on a touchpad over a
message does the same, decided when the scroll has stopped. The Reply button over
a message and Reply in its menu work as before.

The reply preview above the text box names the sender and shows the text (the
file names for a message that is only files), has an X, and Escape ends reply
mode from the text box and from anywhere else in the conversation without
closing the conversation.

**Rules** (`src/lib/swipeReply.ts`, pure; fed by `useSwipeReply.ts`):

| Situation | Outcome |
|---|---|
| Within 10 px of the press (`SWIPE_DEAD_ZONE_PX`) | nothing decided, nothing moves |
| Held still for more than 600 ms | a press, not a swipe; stays so until released |
| Leaving the dead zone less than 1.6 times further sideways than up or down | scrolling: never a swipe, however the pointer moves afterwards |
| Sideways, but the other way | not a swipe |
| The browser has begun to select text in the message since the press | cancelled, also in the middle of a swipe: selecting wins |
| Decided as a swipe | only the sideways distance counts from then on; the bubble follows to the threshold, then at a third of the speed up to 92 px |
| Released at 64 px or more (`SWIPE_REPLY_THRESHOLD_PX`) | reply; less: nothing |
| Escape, the window losing focus, a context menu, the pointer being cancelled | the bubble goes back, no reply |
| Touchpad: a scroll step larger than 48 px, with Shift or Ctrl, or mostly vertical | left alone (a mouse wheel, zoom, ordinary scrolling) |

A press on a button, a link, a file, a reaction, the row of buttons over the
message, the emoji picker or a text field never starts a swipe; nor does any
button but the primary one, so the context menu is untouched. No swipe on a
deleted message, on one being edited, or where this employee may not write. The
pointer is captured only once the gesture is decided to be a swipe, so an
ordinary click stays an ordinary click; the click a finished drag would produce is
swallowed. The ease back uses a CSS transition, which the existing
`prefers-reduced-motion` rule of `index.css` switches off.

Text in a message is the only part of it that can be selected, so a drag that
begins on the text itself selects, and a swipe begins beside it: on the bubble's
edge, its files, the time, or the empty part of the row.

### Notes to Self

**What the reader sees.** The first entry of All Messages, with a notebook
picture, the title "Notes to Self" and the badge "Notes" (never "Direct"). The
header says "Only you can see this". Text, links and files (attached or dropped)
are written there as in any chat; a note can be replied to, edited (with its
history), reacted to, saved, forwarded, copied and found by the search. The
Forward dialog offers Notes to Self first. There is no pin, mute, "Mark as
unread" or "Delete chat" there, no unread count, no typing or presence line, no
"read" ticks, and never a notification.

A tick on a note says where it is kept, never "pending": "Saved on this computer";
with another computer of the same employee, "…your other computer gets it when it
is reachable", then "Saved here and on your other computer".

**Deleting a note** is one action, "Delete": the note and its files are removed,
and no "This message was deleted" line is left. It is the signed deletion every
chat uses, so the employee's other computers remove it too when they receive it.

**What it is.** A conversation of its own stored kind, `notes`, whose only member
is its owner. Its id is a UUIDv5 of the owner's employee id in a namespace of its
own (`ConversationId::for_notes`, `NOTES_NAMESPACE`), so every device of the
employee names the same conversation and the id can never be that of a direct
conversation. `open_dm` still refuses one's own id. No migration: `kind` is free
text, and nothing new is stored. No new event kind; the protocol version stays 4.

It is created by `notes_open` (the interface calls it when the chat list is
loaded) or by the first note arriving from another device of the same employee.

**Who gets its events — what was verified in the code and by test.**

- *Queue.* `SyncEngine::author` queues an event for the active devices of the
  conversation's members, minus this device (`conversations::member_devices`).
  The only member is the owner, so the targets are the owner's other devices; with
  one device there are none and the message is `stored` at once. For a notes
  conversation the targets are additionally cut down to the author's own devices,
  whatever the member table says.
- *Offers.* A device offers another employee's device only the conversations that
  employee was ever a member of (`shared_conversations`), now also never one of
  kind `notes`; a device of the same employee is offered everything, as before.
  That existing path is what carries notes between an employee's own devices.
- *Receipt.* `engine::validate` refuses, before anything is stored, an event in a
  notes conversation (or with this employee's notes id) unless the conversation
  is this employee's own, the author is this employee and the device that handed
  it over belongs to this employee. A refused event is not stored, not
  acknowledged, and logged in the audit log as `events_rejected`.
- *View.* `apply::try_apply` rejects an event in a notes conversation whose author
  is not its member, should one have reached the log another way.
- *Files.* The file server gives a file only to a device whose employee is a
  member of the conversation (`CoreAuthority::locate`, unchanged).

**Other rules**

| Rule | Where |
|---|---|
| First in the list, above pinned and newer conversations | `repo/conversations.rs` (`list`), `messaging.rs` (`conversations`), `src/lib/chatList.ts` |
| In "All" only; not in Unread, Direct Messages, Groups | `src/lib/chatList.ts` |
| Unread count always 0; out of the total on the rail | no message there is somebody else's (`recompute_unread`); `conversations()` reports 0; `chatList.ts` (`unreadTotal`) |
| Cannot be deleted as a chat, muted, pinned, marked as unread | `actions.rs`, `chat.rs`, and again in `repo/conversations.rs` |
| Never notifies | `chat.rs` (`notification_for`) |
| No typing signal, no read marker | `chat.rs` (`set_typing`), `messaging.rs` (`mark_read`), `Composer.tsx` |
| A deleted note is hidden on every device that applies the deletion | `apply.rs` |
| Called "Notes to Self" in the list, the search and Saved Messages | the stored title, `conversations::NOTES_TITLE` |

### Stated, not hidden

- An employee's other computer on a build older than this one refuses notes
  ("unknown conversation") and does not acknowledge them: they wait in the queue
  of the computer that wrote them until that computer is updated.
- A note that waits for another computer of the same employee counts in
  "messages waiting" on the Network page like any queued event.
- `network_status` aside, nothing says how many computers an employee has; the
  tick's tooltip speaks of "your other computer" whenever there is at least one.
- The message menu still has its eight entries in Notes to Self; "Mark as
  Unread" is grey there with its reason.
- Deleting a note with a second computer switched off: it is removed there when
  that computer is next on the network, as any deletion for everyone.
- The swipe uses its own side for each message (towards the middle), not one
  direction for all: a bubble pulled outwards would leave the window.

### Where it is

| Part | File |
|---|---|
| Swipe rules, and their test | `src/lib/swipeReply.ts`, `swipeReply.test.ts` |
| Pointer and wheel handling | `src/components/chat/useSwipeReply.ts`, `MessageBubble.tsx` |
| Reply preview, Escape | `Composer.tsx`, `ChatPane.tsx` |
| The id and its namespace | `crates/qtonz-proto/src/ids.rs`, `consts.rs` |
| The kind, creation, order, guards | `crates/qtonz-store/src/repo/conversations.rs` |
| Targets, offers, receipt, view | `crates/qtonz-sync/src/engine.rs` (`ensure_notes`, `author`, `shared_conversations`, `validate`), `apply.rs` |
| Operations, the list | `crates/qtonz-core/src/messaging.rs` (`notes_open`, `conversations`), `actions.rs`, `chat.rs`, `source.rs` (`NOTES`), `api/messaging.rs` (`ConversationView.is_notes`) |
| Command (common list) | `notes_open` |
| List order and filters, and their test | `src/lib/chatList.ts`, `chatList.test.ts` |
| Interface | `ConversationList.tsx`, `ChatPane.tsx`, `Composer.tsx`, `ForwardDialog.tsx`, `Avatar.tsx` (`NotesAvatar`), `SourceBadge.tsx`, `MessageBubble.tsx` (`NoteReceipt`), `stores/chat.ts` |

## 6. Accepting a file, transfer states, Received Files (stage 6)

### What the reader sees

- **A file is a request.** A message that carries a file shows a card: "Asha wants
  to send you a file", the name, the kind and the size, with **Accept** and
  **Decline**. Nothing of the file is fetched before Accept. (The small preview of
  a picture is part of the message itself and is shown.) Decline can be taken back:
  the card then offers "Accept anyway", because the sender still holds the file.
- **One set of states**, on both sides: Preparing → Waiting for acceptance →
  Accepted → Transferring → Completed, and beside them Paused, Declined,
  Cancelled, Failed, Interrupted.
- **While it transfers**: a bar, "1.5 MB of 6.0 MB · 25% · 800 KB/s · 6 s left",
  **Pause** and **Cancel**. Paused and Interrupted say how much is kept and offer
  **Resume** / **Try again** (they continue from what arrived) and Cancel. Cancel
  discards what arrived; the file can be accepted again from the beginning.
- **The sender's bubble** says what the other side answered: "Waiting for Bina to
  accept", "Accepted by Bina", "Received by Bina", "Declined by Bina", "Failed for
  Bina", "Cancelled by Bina". In a group or channel it shows counts ("2 received ·
  1 declined · 3 waiting") and, behind the arrow, who is under which.
- **Several requests**: each file has its own card and controls. With two or more
  unanswered in a conversation, a bar above the text box offers "Accept all N".
- **Sending**: while a file is copied and checked before its message exists, its
  chip in the text box says "Preparing…". That work runs in the core; the window
  stays usable.
- **Received Files** in the rail: every file accepted on this computer with its
  name, size, sender, conversation, the time it was downloaded and where it
  stands (Saved / Removed from the folder / Not copied / Missing); a search by
  name; Open, Show in folder, Go to message, "Download again" for a file that is
  gone, and "Open Received Files folder". On the same screen: the folder files
  are saved to (Change… / Reset to default) and the switch "Accept pictures
  without asking".

### The states

`attachments.state` on the receiving device (free text; no column was changed):

| Stored | Shown as | Meaning |
|---|---|---|
| `remote` | Waiting for acceptance | only the description is here |
| `declined` | Declined | the user declined here; nothing is on disk |
| `downloading` | Accepted (waiting for one of the 4 slots) or Transferring | |
| `paused` | Paused | the user stopped it; the `.part` file is kept |
| `interrupted` | Interrupted | it stopped by itself part-way; the `.part` file is kept |
| `cancelled` | Cancelled | the user stopped it; the `.part` file was deleted |
| `failed` | Failed | no copy that matches could be had |
| `local` | Completed | here, with its SHA-256 and size checked |

What ends a transfer decides between Failed and Interrupted
(`files::state_after`): bytes that do not hash to the attachment id, a holder
that refuses or is not the expected device → Failed. A connection or disk error
with something already on disk → Interrupted; with nothing on disk → Failed.
The application closing during a transfer → Interrupted.

The stage shown is worked out in one function, `fileStage` in
`src/lib/fileTransfer.ts`, from the stored state, the running transfer and the
answers; the buttons of each stage in `recipientActions`; the progress line and
the time remaining in `progressLine` / `etaSeconds` (nothing is shown for the
time while the speed is unknown or zero). The speed is the half-second sample
smoothed in the core (`files::smoothed_speed`).

**What survives a restart.** The state and `partial_bytes` are columns of the
attachment row, so Paused stays Paused; a transfer that was running reads
Interrupted (`reset_interrupted` at start, with the reason). The `.part` file is
where it was. The unused `transfers` table of the first schema is still unused:
the attachment row already has one state per file, and a second table would
have had to be kept in step with it.

### Telling the sender

A new signed event, `FileResponse`, kind **9**: `{ message_id, attachment_id,
status }` with status 1 accepted, 2 declined, 3 completed, 4 failed, 5 cancelled.
It is written by the recipient in the conversation of the message and travels
like any event of that conversation, so a sender who is away learns it when the
queue reaches them. (Cancelled was added to the four the plan named: without it
a sender would read "Accepted" for ever after the recipient cancelled.)

Rules, applied by `qtonz-sync` on every device (`apply.rs`):

| Rule | Outcome otherwise |
|---|---|
| the author is a member of the conversation (in a group: at that point of its history; in a channel: by the directory) | not accepted on receipt (direct) / rejected (group) / waits (channel) |
| the message exists in that conversation | waits for the message; rejected if it is in another conversation |
| the message carries that file | rejected |
| the author is not the sender of the message | rejected |
| not in a broadcast | rejected |
| per (file, message, employee) the answer with the highest `(lamport, created_ms, event id)` stands | an older one arriving later changes nothing |

It is never a message: not counted as unread, no `new_messages`, no entry in the
list preview. The answers of a message go when the message is deleted for
everyone, and are rebuilt with the view of a group.

When each is written (`files::respond`): Accepted on Accept (and on "Accept
anyway", "Accept again", "Try again" after a failure — not on Resume, which was
accepted before); Declined; Completed after the verified file is recorded and
its copy attempted; Failed; Cancelled. Never the same answer twice in a row,
never for one's own message, in Notes to Self or in a broadcast.

**Protocol version 5.** A build that does not know kind 9 cannot decode a batch
that contains it (the reason versions 2 and 3 existed), so `PROTOCOL_VERSION` is
now 5. Version 4 and version 5 computers refuse each other's connections with
"incompatible protocol version" and ignore each other's announcements: **every
computer is updated together.** Nothing else of the handshake changed; the hello,
discovery and probe all read the one constant.

### Pictures

`ui.auto_accept_images`, off by default and off for an existing installation
(the field is absent from its settings file). On: a picture that arrives is
accepted without asking if it is at most the organization's `auto_download_mb`
and its name is not a program's; the sender is told as for any accept. Off:
pictures wait like every file.

### Received Files

After a download is verified and recorded, a copy is placed in
`<root>/<conversation>/<name>` (`crate::received::place`):

- **Root**: `Received Files` in the operating system's Documents folder
  (`dirs::document_dir()`; the home folder's `Documents` where the system names
  none), or the folder the user chose (`ui.download_dir`, a full path). A change
  applies to files received afterwards. An application started on an explicit
  data folder (`--data-dir`, `QTONZ_DATA_DIR`, every test) uses `Received Files`
  inside that folder instead, so a test or a second instance never writes into
  the user's Documents.
- **Conversation folder**: the other person's name for a direct conversation, the
  name of the group or channel, "Notes to Self", "Broadcasts". Nothing deeper.
- **Names**: `sanitize_name` for the file (the last path component only) and for
  the folder (slashes become `_` first). After creating the folder its real path
  must be a direct child of the root's real path, or nothing is written.
- **Never overwrites**: the file is created with "create new". If the name is
  taken by a file with the same SHA-256, that file is the copy; by a different
  one, `name (2).ext`, `name (3).ext` … up to 999.
- **A real copy, not a hard link.** The application's content-addressed store is
  what other members download from; a link would let an edit of the user's copy
  change those bytes and fail their checks. The price is the file's size on disk
  twice. "Open" opens the user's copy when there is one, so editing a received
  document no longer touches the stored one either.
- **Failure does not fail the transfer**: no Documents folder, read-only, disk
  full, path too long — the state is Completed, `copy_error` holds the reason,
  the card says "Could not copy to Received Files: …", and "Show in folder" leads
  to the application's own copy.
- Recorded per (file, message): `received_path`, `downloaded_ms`, `copy_error`.
- A message deleted for everyone takes its copy in Received Files with it, as it
  takes the stored file, unless the copy no longer has the file's SHA-256 (the
  user changed it): then it is theirs and stays.

### Notifications

| News | Card (category `file`) | Who |
|---|---|---|
| a message that is only a file arrives | "Asha wants to send you report.pdf (1.2 MB)" (and "and 2 more files") | the recipient; from `notification_for`, key `message:<id>` |
| a transfer completed here | "Received report.pdf" | this device; key `file-received:<message>:<file>` |
| a transfer failed / was interrupted here | "Could not receive …" / "Receiving … was interrupted" | this device; a new key per attempt |
| the other person of a direct conversation declined, or could not receive, a file of ours | "Bina declined report.pdf" / "Bina could not receive report.pdf" | the sender; key `file-response:<event id>` |

Accepted and Received are never popped up for the sender, and nothing is in a
group: the bubble shows them. All follow "Show notification popups", the Files
switch, Do not disturb and mute; a click opens the conversation at the message.
The core decides and emits `CoreEvent::FileNotice`; the shell announces it once
per key.

### Stated, not hidden

- **Accept needs the sender (or another member who has the file) to be reachable
  at that moment.** Otherwise Accept answers "nobody who has this file is
  reachable right now", the request stays as it was and the sender is not told
  anything. There is no "accept now, fetch when they return".
- (Until stage 8 the state of a file was one per file on a device. It is now one
  per file *and message*: the same file in two conversations is two requests,
  each answered, listed in Received Files and reported to its sender on its own.
  A file that is already here when somebody else's message names it still waits
  for Accept, and is then complete at once. §8, findings 4 and 6.)
- With "Accept pictures without asking" on, a new message in a conversation also
  takes the earlier pictures of that conversation that nobody had answered
  (never ones that were declined, cancelled or failed).
- Broadcasts: their files wait for Accept too, but no answer is written and the
  sender sees none. A broadcast keeps its own delivered / read account, and with
  a large audience every answer would have travelled to every recipient.
- Notes to Self: a file written on one's other computer is accepted like any
  other; there is nobody to tell.
- The sender's bubble never says "Receiving…": another computer's progress is
  not known here. Between Accepted and Received it says Accepted.
- Interrupted transfers are not retried by themselves.
- Files received before this version are not listed in Received Files and have
  no copy there (their rows have no download time). Declining is per device.
- "Cancel" on a failed transfer mostly changes what the card says (and tells the
  sender): usually nothing is left to discard by then.
- The time remaining is an estimate from the smoothed speed; on a fast LAN most
  files finish before the first half-second sample, and then none is shown.

### Where it is

| Part | File |
|---|---|
| Event kind 9, its body, the version | `crates/qtonz-proto/src/events.rs`, `consts.rs`; `docs/02` §4.2 and §13 |
| Columns, the answers table | `migrations/0014_file_workflow.sql`; `repo/attachments.rs` (`stop`, `set_received`, `received`, `record_response`, …); `repo/messages.rs` (rebuild, deletion) |
| The rules of an answer | `crates/qtonz-sync/src/apply.rs`; `engine.rs` (`ReceiveOutcome.file_responses`) |
| Accept, decline, pause, cancel, the states, the answers, the popups | `crates/qtonz-core/src/files.rs` |
| Placing the copy, names, collisions | `crates/qtonz-core/src/received.rs`; the default folder in `paths.rs` |
| Preferences | `config.rs` (`ui.auto_accept_images`, `ui.download_dir`: personal, saved without an administrator session) |
| The request wording of the popup | `chat.rs` (`notification_for`) |
| Commands (common list) | `files_download` (accept, resume, retry), `files_decline`, `files_pause`, `files_cancel(attachment_id, message_id?)`, `files_received`, `files_received_dir`, `files_open_received_folder`, `files_restore_received`; `files_open` / `files_reveal` now prefer the copy in Received Files |
| Stage, buttons, progress, wording, and their test | `src/lib/fileTransfer.ts`, `fileTransfer.test.ts` |
| Interface | `AttachmentView.tsx`, `MessageBubble.tsx`, `ChatPane.tsx` (Accept all), `Composer.tsx` (Preparing), `views/FilesView.tsx`, `NavRail.tsx`, `App.tsx` (`/files`), `BroadcastsView.tsx` |

## 7. Navigation and the chat list (stage 7)

### What the reader sees

**The rail** lists places, each with an icon and its name beside it:

Chats · Groups · Channels · Broadcasts · Employees · Saved Messages · Received
Files · Notifications — in the Admin application then Network Devices, Network
Settings, Administration (each under the condition it had) — and at the bottom
Profile and Settings.

- The current place has the brand colour and a bar on its left edge
  (`aria-current="page"`). Counts: unread messages on Chats, unread broadcasts,
  unread notifications, files waiting for an answer on Received Files, requests
  waiting for approval on Administration.
- "Unread" and "Direct Messages" are no longer entries: they are the filter chips
  **All / Unread / Direct** above the list of Chats. Groups and Channels are
  separate entries (Groups used to show both).
- In a window narrower than 1180 pixels or lower than 720 the rail collapses to
  icons; the name of each is its tooltip. The middle part scrolls when the window
  is too low for every entry; the brand and Profile / Settings never scroll away.

**Settings** is a new screen with this user's own preferences on this computer:
Appearance (theme), Starting (start at sign-in, stay in the tray), Notifications
(popups, the switch per kind, sound with "Hear", reactions) and Files (the folder
with Change… / Reset to default, "Accept pictures without asking", "Open Received
Files folder"). Profile keeps personal information, device identity and
installation details. Notifications is the history with a link to the settings;
Received Files shows the folder, keeps "Open Received Files folder" and links to
the settings. Every switch exists once and reads and writes the one stored
configuration (`useNetworkStore().config` / `saveConfig`); only its `ui` part is
touched, so nothing about the network is shown, in either application.

**The chat list**

- **Row menu**: a right click on a conversation, the menu key, or the "…" button
  that takes the place of the time while the pointer is on the row: Mark as
  unread / Mark as read, Pin to the top / Unpin, Mute / Unmute, Delete chat (the
  dialog and wording of stage 4, now one component for the header and the list).
  Notes to Self have no menu: the core refuses all four there, so a right click
  opens Back / Refresh as anywhere else.
- **Search**: one box, two labelled groups. "Conversations" — by the person's
  name or the name of the group or channel (and a channel's department), at once,
  without regard to case, accents or extra spaces, every word in any order, names
  that begin with the query first. "Messages" — the full-text search, from two
  characters on; a result opens the conversation at that message. Both look
  through everything, whatever filter is on.
- **A row** says: who wrote last in a group or channel by first name, "You:" for
  one's own; "📎 report.pdf" (or "… and 2 more") for a message that is only files;
  "Forwarded:" before a forward; "This message was deleted" in italics; "typing…";
  a small amber count of files waiting for Accept or Decline; the unread count,
  or a dot when the chat is only marked as unread; the kind badge; pinned and
  muted icons. A muted row is drawn quieter. The time is the time for today, the
  weekday for the six days before, a date before that, with the year when it is
  not this year.
- **Empty lists** say so in their own words for each filter.

### Rules

| Rule | Where |
|---|---|
| Order: Notes to Self, pinned, then by the latest message; equal ones keep their order | the store's query, and again `orderConversations` when a list is taken into the store |
| A list answer older than one already shown is dropped (answers can arrive out of order) | `stores/chat.ts` (`reloadList`) |
| A chat that left the list is closed if it was open, and its cached messages are dropped, so it shows only the new ones when it returns | `listChange`, `stores/chat.ts` (`withList`) |
| Unread = a count or a mark; Notes to Self are in All only | `chatList.ts` (`isUnread`, `conversationsFor`) |
| Row menu entries and labels; none for Notes to Self or a broadcast | `chatRowMenu.ts` |
| Marking the open conversation as unread closes it first (open counts as read); deleting closes it on confirmation | `chatRowMenu.ts` (`closesOpenChat`), `stores/chat.ts` |
| "Mark as read" is `conversations_mark_read`: it takes a mark away and reads what is unread | `stores/chat.ts` |
| The row menu and Back / Refresh are never open together: the row prevents the event's default (the mechanism of the message menu), and a press outside closes whichever is open | `ConversationList.tsx`, `PopupMenu.tsx`, `AppContextMenu.tsx` |
| Old paths: `/messages/unread` and `/messages/dm` open Chats with that chip; `/messages/starred` → Saved Messages; `/departments` → Employees; an unknown `/messages/…` → All | `navigation.ts` (`chatRoute`, `LEGACY_REDIRECTS`), `MessagesView.tsx`, `App.tsx` |
| The administrator's entries are left out of the employee application when it is built | `NavRail.tsx` (`ADMIN_NAV` behind `IS_ADMIN_APP`); the shared list in `navigation.ts` names none of them |

### What the core adds

No migration, no event kind, no command; the protocol version stays 5. The list
row (`ConversationRow`, so `conversations_list`) has four more fields, all read:

| Field | Meaning |
|---|---|
| `last_forwarded` | the latest message is a forward and is not deleted |
| `last_file_count`, `last_file_name` | how many files the latest message carries, and the name of the first |
| `pending_files` | files of this conversation in state `remote` (nobody answered here) on a message neither deleted for everyone nor hidden on this device |

They are filled by one pass over the attachments table per list
(`repo/conversations.rs`, `list`). The sender's own files are `local` from the
start, so nothing waits on the sender's side.

### Stated, not hidden

- The count on Received Files is of requests that are answered in their
  conversations, not on that screen; the screen names the conversations they are
  in and opens them.
- A file somebody declined is not counted as waiting, although it can still be
  accepted.
- The search finds conversations that are in the list. It does not offer people
  one has no conversation with (the pencil button does), and a chat deleted from
  this computer is not found until it returns.
- The chips show a number only on Unread; the others say theirs as a tooltip.
- With the Unread chip on, a conversation leaves the list the moment it is opened
  (opening reads it).
- A conversation of a kind this version does not know is in All and Unread only.
- The theme is still kept twice, as before: in the window's own storage (so the
  first paint has it) and in the configuration. Settings writes both.
- `dist/` holds whichever frontend was built last.

### Where it is

| Part | File |
|---|---|
| Places, old paths, the current place, badge text, and their test | `src/lib/navigation.ts`, `navigation.test.ts` |
| Filters, order, chip counts, empty texts, the row's preview and unread marker, the time, search matching, and their test | `src/lib/chatList.ts`, `chatList.test.ts`; `format.ts` (`formatListTime`) |
| Row menu rules, and their test | `src/lib/chatRowMenu.ts`, `chatRowMenu.test.ts` |
| The rail and its styles | `src/components/layout/NavRail.tsx`; `.nav-*` in `src/index.css` |
| Routes | `src/App.tsx` (`/settings`, old paths), `src/views/MessagesView.tsx` |
| Settings | `src/views/SettingsPage.tsx`; what left `ProfilePage.tsx`, `NotificationsView.tsx`, `FilesView.tsx` |
| List, chips, search groups, row, row menu | `src/components/chat/ConversationList.tsx` |
| The menu itself, the shared dialog | `src/components/ui/PopupMenu.tsx`, `src/components/chat/DeleteChatDialog.tsx` (also used by `ChatPane.tsx`) |
| List reload, row actions | `src/stores/chat.ts` |
| The four fields | `crates/qtonz-store/src/repo/conversations.rs`; `src/lib/types.ts` |

## 8. Review and fixes (stage 8)

A security review of stages 3 to 7 found the defects below. For each one a test
was written first that failed because of the defect, then the defect was fixed.
No new event kind, no new command, no migration; the protocol version stays 5.

### Finding 1 (critical) — a group on the id of somebody's Notes to Self

**The defect.** The id of an employee's Notes to Self (`ConversationId::for_notes`)
and of a direct conversation (`for_dm`) is computed from employee ids, so anybody
can compute it. Another employee could sign a `GroupCreated` whose id was the
victim's notes id, naming the victim as a member. A device that had not opened its
notes yet accepted it as a group; `ensure_notes` then found "a row with that id"
and used it; the notes were written into a group that included the attacker. The
same with a group on the id of a direct conversation between two other people.

**The fix.**

- A conversation that an event creates (group, broadcast, channel) has the id of
  that event, drawn when it is created (UUID version 7). That equality was
  already checked in all three; now also `conversation_id` in the group rule. New:
  such an id is never one that is computed from names (UUID version 5,
  `ConversationId::is_derived`). Refused in `group::valid_creation` (so also in
  the replay), `broadcast::valid_creation`, `channel::valid_creation`,
  `engine::bootstrap_groups`, and on receipt in `engine::validate` for any of the
  three creating kinds. Checking the version covers the notes and direct ids of
  every employee, known to this device or not.
- `conversations::ensure_notes` and `ensure_dm` fail if a row of another kind is
  stored under the id ("… is stored as "group", not "notes"; nothing was written
  to it"). `SyncEngine::ensure_notes` / `ensure_dm` pass that on, and the core's
  `notes_open`, `open_dm`, `send_dm` return it as their error.
- A row of another kind that already sits on such an id (written by a build
  before this one) is inert (`engine::squatted`): nothing is accepted into it,
  authored in it, or offered from it to any device.
- Other places that look a conversation up by a computed id: `notes_id` and
  `SyncEngine::author` ask for the kind (`is_notes`); `validate` reaches
  `ensure_notes` / `ensure_dm` only after the check above. No other was found.

### Findings 2 and 3 (medium) — who may manage a channel, and what is kept of the rest

**The defects.** A change to a channel's name or picture was judged by "is its
author an administrator of the organization in this device's directory right
now". A device that applied an administrator's rename before their demotion kept
it; one that received it afterwards left it waiting for ever. And a change by
anybody at all was stored and waited: its picture was decoded before authority
was looked at, again on every pass and every directory change, inside the write
transaction, and every accepted picture was decoded again for each new change.

**The rule now** (`channel::may_manage_at`): a channel may be renamed, described
and given a picture by

1. the employee who created it, always;
2. anyone else only if a channel grant of theirs (the permission to create
   channels) covered the time the change states:
   issued by then (with the ten minutes of clock tolerance that creating a
   channel has) and not revoked by then.

Both are signed records every device ends up holding, and neither depends on when
the question is asked. "Administrator of the organization" is no longer part of
it: the directory records that as a fact about now, not for a point in time.

- **On receipt** (`engine::validate`): a channel `GroupUpdated` whose author fails
  the rule is not stored and not acknowledged — what the engine already does with
  a channel whose creator had no grant. A device whose directory is only late is
  offered the change again and takes it then. Nothing of the event is decoded.
- **When applied** (`channel::apply_update`): authority, then the form, then the
  picture, once. An event that reached the log some other way and fails the rule
  is rejected.
- **When the directory changes** (`channel::recompute`, from
  `directory_changed`): every accepted change is judged again. One that a device
  accepted before it knew that the author's grant had been revoked *before* the
  change was made is marked rejected and drops out. No picture is decoded here.
- **Waiting events are bounded**: at most 2000 (`MAX_WAITING_PER_CHANNEL`) events
  of authors the directory does not put in the department wait in one channel;
  beyond that they are not accepted (and are offered again later).
- The interface's "can edit" for a channel (`GroupInfo.can_edit`) is the same
  rule asked for now, and the panel says: "Only the person who created this
  channel, or someone who has permission to create channels, can change its name
  and picture."

### Finding 4 (medium) — naming a hash was enough to obtain a file

**The defect.** A new attachment row became `local` whenever this device already
held that SHA-256 from any conversation, and the file server gave a `local` file
to every member of the row's conversation. A changed program that knew a hash
could post a message naming it to the victim and fetch the bytes from the
victim's device: a file from the victim's notes or from a group the attacker was
removed from, without the victim accepting anything.

**The fix** (`repo/attachments.rs`, `files.rs`). A row is `local` only if

1. this device's own employee wrote the message (they attached or forwarded the
   file themselves) — at once, as before; or
2. the user accepted it there and it was fetched from a member of that
   conversation and verified; or
3. the user accepted it there and the bytes were already on this device: then it
   is complete at once, from those bytes, with nobody contacted (also with
   nobody reachable). The user's copy is placed in Received Files and the sender
   is told "received", as for any file.

The file server gives a file out only through a row of kind 1 or 2
(`attachments::servable` asks for `verified_ms`, which only those set).

**Done differently from the review's suggestion, and why.** The suggestion was
that after Accept the row be servable like any other. Then a victim who is
talked into accepting "holiday.jpg" — or who has "Accept pictures without
asking" switched on — would hand the attacker the file after all. So a request
completed from bytes that were already here (kind 3) is not given out in that
conversation: nobody there has shown that they hold the file. What that costs:
in a group, a member who accepted this way cannot be the one another member
fetches the file from; the sender, or anyone who really fetched it there, can.
Forwarding it makes a message of one's own (kind 1), which is a decision to
share it.

### Finding 5 (low) — the migration to Saved Messages brought hidden messages back

Migration 0013 copied every starred message into `saved_messages`, including
ones the user had deleted "for me". **This migration was edited in place** — the
one exception to "never edit an existing migration", made because 0013 had only
ever run on development data and is in no released installer: the copy now has
`AND NOT EXISTS (SELECT 1 FROM hidden_messages h WHERE h.message_id =
m.message_id)`. A development database that already ran the old 0013 keeps what
it copied (remove such an entry in Saved Messages by hand).

### Finding 6 (low) — the state of a file was kept per file

Declining or cancelling a file in one conversation showed it as declined in
every conversation that named the same file, while the sender of only the first
was told. `attachments::stop`, `set_local` and `set_state` now change one row
(file, message); the running transfers are kept by (file, message); the
interface finds a card's transfer by both. The partial file on disk is still one
per file: only one transfer of a file runs at a time (a second Accept of the
same file while one runs answers "this file is already being received through
another message…"), and cancelling or declining one request leaves the partial
file alone while another request still needs it.

### Hardening

- **A decoder that panics.** `group::avatar_ok` now checks size and signature,
  then the dimensions the header states, and only then decodes; all of it inside
  `catch_unwind`, so a picture that makes the decoder panic is "not a picture"
  and its event is rejected once, instead of aborting the receive transaction on
  every retry. (The release profile unwinds; this would be void under
  `panic = "abort"`.)
- **The name in a forward.** `apply::forwarded_ok` refuses a name or id that
  contains a hidden character (`apply::is_hidden_char`): control characters, the
  bidirectional controls (U+061C, U+200E/F, U+202A–E, U+2066–9), zero-width and
  invisible format characters (U+00AD, U+034F, U+180B–F, U+200B–D, U+2060–F,
  U+FEFF, U+FFF9–B, U+1D173–A), the line and paragraph separators, and the tag
  characters. Still at most 128 characters. A forwarding device strips them
  (`apply::visible_name`) so its message is not refused. `AppCore::messages`
  replaces the carried name by the directory's current name whenever the
  employee is in this device's directory; the carried name is shown only for
  somebody it does not list.
- **Received Files on Windows.** Each new copy gets a `Zone.Identifier`
  alternate data stream, `[ZoneTransfer]` / `ZoneId=3` — what a browser writes
  for a download. Zone 3 ("Internet") is the cautious choice: Explorer asks
  before running such a program, SmartScreen checks it, Office opens such a
  document in Protected View; the user can lift it in the file's Properties
  ("Unblock"). Nothing is written into the file itself. It is lost on file
  systems without such streams (FAT, most network shares); if it cannot be
  written the copy is made all the same. Nothing is done on other systems. The
  application's own stored file is not marked.

### Stated, not hidden

- **A grant holder can backdate.** The rule trusts the time an event states, as
  creating a channel already does: somebody whose grant was revoked can sign a
  change with a time before the revocation, and every device accepts it (all of
  them alike).
- **A change refused for a late revocation stays in the log** of the devices
  that had accepted it, marked rejected; devices that never took it are offered
  it again by those on each synchronization and refuse it again. The views agree;
  the logs differ by that event.
- **A creator outside the department** still receives nothing of the channel, so
  the Lamport values of their changes lag behind: a rename by them can sort
  before a newer one by somebody inside and lose to it. Not changed here.
- **An administrator of the organization who relied on the old rule** can no
  longer rename a channel they did not create unless they are given the
  permission to create channels.
- **Old rows.** Attachment rows that an earlier development build marked `local`
  through the old shortcut stay as they are, but are no longer served unless
  they were fetched or sent (`verified_ms`). One exception the other way: a row
  of one's own message from another of one's computers that the old shortcut
  marked `local` is no longer served from this computer until the file is sent
  or fetched there again.
- **A group's pictures are still decoded on every replay** of its control
  events, after the administrator check. Only the channel path was reworked.
- **The check for a derived id is "UUID version 5".** An id of a kind a future
  version might derive differently would need its own rule.
- The mark on received files was verified by reading the stream back in a test;
  Explorer's and SmartScreen's reaction to it was not tried.

### Where it is

| Part | File |
|---|---|
| Derived ids | `crates/qtonz-proto/src/ids.rs` (`is_derived`) |
| Creation rules, squatted rows, receipt | `crates/qtonz-sync/src/group.rs`, `broadcast.rs`, `channel.rs` (`valid_creation`); `engine.rs` (`bootstrap_groups`, `validate`, `squatted`, `author`, `shared_conversations`) |
| Kind checks | `crates/qtonz-store/src/repo/conversations.rs` (`ensure_notes`, `ensure_dm`, `kind_of`) |
| Channel authority | `crates/qtonz-sync/src/channel.rs` (`may_manage_at`, `apply_update`, `recompute`); `engine.rs` (`validate`, `directory_changed`, `MAX_WAITING_PER_CHANNEL`) |
| File rows, serving | `crates/qtonz-store/src/repo/attachments.rs` (`insert`, `held`, `accept_held`, `servable`, `stop`, `set_local`, `part_wanted_elsewhere`); `crates/qtonz-sync/src/apply.rs`, `broadcast.rs` (`own`) |
| Accepting, transfers by request | `crates/qtonz-core/src/files.rs` (`accept_held`, `download_attachment`, `discard_part_of`), `app.rs` (`transfers`) |
| Migration | `migrations/0013_message_actions.sql` |
| Picture check, forward names | `crates/qtonz-sync/src/group.rs` (`avatar_ok`, `without_panic`), `apply.rs` (`is_hidden_char`, `visible_name`, `forwarded_ok`); `crates/qtonz-core/src/messaging.rs` (`messages`), `actions.rs` |
| Mark on received files | `crates/qtonz-core/src/received.rs` (`mark_received_from_elsewhere`) |
| Interface | `src/components/chat/AttachmentView.tsx` (transfer by file and message), `GroupPanel.tsx` (who may change a channel) |

## 10. One reaction per person; clearing the Broadcast screen (stage 10)

(There is no §9: stage 9 was the on-screen check, recorded under Progress.)

### One reaction per person and message

**What the reader sees.** On any message — direct, group, channel, broadcast,
Notes to Self — a person has one reaction. Choosing another emoji puts it in the
place of the one before; choosing the same one again takes it back. One's own
reaction is highlighted in the chips under the message and in the row of quick
reactions over it (and on a broadcast card); the tooltips say "click to take
yours back" / "React 🔥 instead of 👍". The change is shown at once and
confirmed by the core. The count beside each emoji is the number of people.

**The rule, and where it is decided.** No new event kind and no change to the
protocol (version 5): reactions are still `ReactionAdded` / `ReactionRemoved`.

- The `reactions` table keeps what it kept: one row per (message, employee,
  emoji), each decided by its own last-writer-wins rule on `(lamport,
  created_ms)`, a removal winning a tie. That part never depended on the order
  of arrival.
- **Which row counts is worked out when the rows are read**
  (`messages::REACTION_IN_FORCE`): of the rows of one employee on one message
  that are not removed, the one with the highest `(lamport, created_ms, emoji)`
  is in force; the others count as removed. In words: the latest reaction given
  that was not taken back by a later removal of the same emoji.
- Because it is a function of rows that are themselves independent of the
  order of arrival, every device shows the same single reaction for the same
  events, whatever build wrote them and in whatever order they came, also after
  a view is rebuilt from the log (the rebuild fills the same rows). There is one
  place that reads reactions for display, `messages::load_reactions`, and
  everything goes through it (chat, search, broadcast list and status).
- **Existing data** needs no change for the same reason: a message that
  carries several reactions of one person shows the winning one from the first
  start of this version. The rows stay as the events wrote them.
- **What the core writes** (`AppCore::react`): before the new reaction, a
  `ReactionRemoved` for every other emoji of this employee on that message that
  still stands; then the `ReactionAdded`, last and with the highest Lamport
  value. Taking the reaction back removes the others too. So a build from
  before the rule, which shows every emoji not removed, ends with the same
  picture. The order of arrival does not matter: the new emoji alone wins
  already, and the removals only tidy up. The interface is told once, after the
  last event, so the message is never shown for a moment without a reaction.

**Notifications.** One entry per person and message (it was one per person,
message and emoji). The entry shows the reaction in force. Replacing 👍 by ❤️
corrects the entry there is and announces nothing again — no second popup, no
second bell count — whether it had been read or not; a read entry stays read.
A reaction given and taken back within one step still tells nobody; a reaction
replaced within one step is announced once, as it stands at the end. When a
person takes their reaction back later, the entry stays in the history as it
last read (as before). The popup takes its text from the same record, so it and
the history say the same. Migration **0015** folds the entries an installation
already has into one per person and message (the one of the reaction in force,
otherwise the newest) and makes it show the reaction in force.

### Stated, not hidden (reactions)

- **The tie-break is the emoji, not the event id.** The rows do not record
  which event wrote them. Two reactions of one person with the same Lamport
  value and the same millisecond (two computers of one employee, neither having
  heard of the other) are decided by comparing the emoji text; every device
  decides the same.
- **Events of an older build, with nothing removed in between:** if the
  latest is taken back, the one given before it is in force again (👍, then ❤️,
  then ❤️ removed: 👍). That is what "the latest that was not taken back" says,
  and what the older build shows too. This build never leaves such a row
  behind: it removes them all.
- An older build still lets its own user add several; those people see several
  on their own computer and one on every updated computer.
- A replacement is two or more events instead of one; they are queued and
  delivered like any others.
- A popup for a changed reaction is never shown a second time, also when the
  first one was read long ago.

### Clearing the Broadcast screen

**What the reader sees.**

- **Remove from this computer** on every broadcast card (it was "Remove for
  me"), with a confirmation.
- **Clear** in the header of the Broadcast screen: a confirmation that says how
  many broadcasts will be removed and, if any are unread, how many of them;
  grey while the list is empty.
- **Clear after 12 hours**, a switch in the same header and under Settings ▸
  Broadcasts. Off unless the user switches it on.
- Every confirmation says the same: only this computer is affected, nothing is
  sent, everyone else keeps their copy, it does not come back, and files
  received through it stay in Received Files.

**Rules.**

| Rule | Where |
|---|---|
| Removing is local: the broadcast's one message is put into `hidden_messages` (the "delete for me" table); no event is written or removed, nothing is queued | `repo/broadcasts.rs` (`remove`), `broadcasts.rs` (`remove_broadcasts`) |
| It does not come back: the list leaves out what is hidden, and receiving the event again, a reaction, a read marker or an offer changes nothing about that | `repo/broadcasts.rs` (`list`) |
| Sent and received alike | the same function |
| Unread counts drop: the conversation's count is recomputed without hidden messages, and the rail and the task bar count the list | `messages::recompute_unread`; `stores/broadcasts.ts` |
| Automatic clearing: only with `ui.broadcast_auto_clear` on; a broadcast that has been on this computer for **more than** 12 hours and is **not unread**. "On this computer since": the time it was received here; for one this employee sent, the time it was sent. An unread broadcast is never removed by itself, however old | `repo/broadcasts.rs` (`auto_clear_due`, pure; `clear_candidates`) |
| When it is looked at: at start, every 10 minutes while the application runs (also in the tray), and whenever the list is loaded | `broadcasts.rs` (`spawn_broadcast_auto_clear`, `broadcasts`) |
| The switch is a personal preference (`UiConfig.broadcast_auto_clear`, absent in an existing settings file = off), saved without an administrator session | `config.rs`; `lock::merge_unprivileged` |
| Files stay: Received Files lists a file whatever became of its message | `attachments::received` (unchanged) |

**What refers to a removed broadcast.** The broadcast is still stored, so its
status, reactions and read markers keep being applied. A notification about it
(somebody reacted to a broadcast one sent and has since cleared) is still
recorded and shown; `NotificationRow.message_hidden` tells the history, which
says "The broadcast was removed from this computer" and does not navigate. A
click on a popup leads to the Broadcast screen, which says "That broadcast was
removed from this computer…" instead of showing nothing.

### Stated, not hidden (broadcasts)

- **There is no way to bring a removed broadcast back** on that computer.
- "Clear" removes every broadcast on this computer, whatever filter or search
  is on, including ones beyond the 500 the screen lists.
- A sender who clears a broadcast can no longer open its details (who has it,
  who read it) or delete it for everyone from that computer.
- Removing an unread broadcast by hand means the sender is never told that it
  was read.
- Automatic clearing waits for the 10-minute look: a broadcast goes up to ten
  minutes after its twelve hours, sooner if the list is loaded.
- The twelve hours are by this computer's clock; a clock set back delays it.
- Reactions to a cleared broadcast one sent are still announced.

### Where it is

| Part | File |
|---|---|
| The reaction in force, the rows an older build shows | `crates/qtonz-store/src/repo/messages.rs` (`REACTION_IN_FORCE`, `reaction_in_force`, `reactions_given`, `load_reactions`) |
| Notifications: one per person and message, the step rule, `message_hidden` | `crates/qtonz-store/src/repo/notifications.rs` (`record_reaction`, `settle_since`, `list`); `crates/qtonz-sync/src/apply.rs` |
| Migration | `migrations/0015_one_reaction.sql` |
| Writing a reaction | `crates/qtonz-core/src/messaging.rs` (`react`) |
| Choosing, grouping, tooltips, and their test | `src/lib/reactions.ts`, `reactions.test.ts` |
| Interface (reactions) | `MessageBubble.tsx`, `ChatPane.tsx`, `stores/chat.ts` (`react`), `BroadcastsView.tsx`, `stores/broadcasts.ts` (`react`) |
| Removing, the due decision | `crates/qtonz-store/src/repo/broadcasts.rs` (`remove`, `listed`, `is_removed`, `auto_clear_due`, `clear_candidates`, `AUTO_CLEAR_AFTER_MS`) |
| Operations, the timer | `crates/qtonz-core/src/broadcasts.rs` (`broadcast_remove`, `broadcasts_clear`, `broadcasts_auto_clear_at`, `spawn_broadcast_auto_clear`); `config.rs` |
| Commands (common list) | `broadcasts_remove(conversation_id)`, `broadcasts_clear()` → number removed |
| Confirmation wording, and its test | `src/lib/broadcastClear.ts`, `broadcastClear.test.ts` |
| Interface (clearing) | `BroadcastsView.tsx`, `components/broadcast/ClearBroadcastsDialog.tsx`, `SettingsPage.tsx`, `NotificationsView.tsx`, `stores/broadcasts.ts`, `lib/events.ts` |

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

### Stage 4 — 12 December 2026

**Automated.** `cargo fmt`, `cargo clippy -D warnings` (workspace, and the shell
with `--features admin`) clean; 328 Rust tests pass, 1 ignored; 28 frontend tests
pass; `tsc` clean; both frontends build. New tests:

| Test | What it proves |
|---|---|
| `a_forward_names_the_first_author_and_carries_the_file` (core, three devices) | a forward reaches the target as a message of the forwarder naming the original author by id and name; a file the forwarder has not downloaded is left out and named, the text still goes; once downloaded it travels, and a device that was never in the original conversation downloads it from the forwarder and gets the same bytes; a forward of the forward still names the first author; a group where only administrators post refuses a member's forward, writes no event, and the other target named with it still receives it once; an administrator can forward into that group; `can_post` says the same in the list; no target, an unknown message and a message deleted for everyone are refused |
| `unread_marks_saved_messages_and_a_deleted_chat_stay_on_this_device` (core, two devices, two restarts) | marking unread counts from the marked message, writes no event on either device, leaves nothing queued and leaves the other device's "read up to" where it was; reading again clears it and writes nothing; the conversation-level command; a mark survives a restart; saving is local, idempotent, shows on the message and names a direct conversation after the other person; delete chat empties the list, the view and the search here while the other device keeps all three messages and the same event log; it stays deleted across a restart; a saved copy survives it and loses its text when the original is deleted for everyone, the entry staying; that deletion does not bring the chat back; a new message does, alone, unread 1; the reply reaches the other device, which still has the whole history; deleted again and opened from the directory it is back, empty |
| `deleting_a_group_chat_does_not_leave_the_group` (core) | both devices still list two members; the earlier change notices are gone from this view; the next message arrives alone and a reply is accepted |
| `a_forward_carries_the_first_author_and_a_bad_origin_is_refused` (sync) | the origin is stored on the receiver; a name of 129 characters, a control character, or an empty id is refused and nothing is stored; an event from before the field decodes; a message that is not a forward is encoded byte for byte as before |
| `a_deleted_chat_returns_with_only_what_is_new` (sync) | the log is untouched and nothing is queued; a read marker does not bring the chat back, a message does |
| `a_mark_as_unread_is_local_and_counts_from_the_marked_message` (sync) | the count from the mark, on top of new messages, never 0 while marked; no event, nothing queued, the other side's read state unchanged |
| `a_saved_message_is_a_snapshot_that_follows_edits_and_deletion`, `the_migration_turns_stars_into_saved_messages` (store) | the snapshot, its files and whether they are here; edit and deletion reach it, a late edit does not restore a deleted text; a database at schema 12 with stars migrates: the starred message with its text and file is saved, the unstarred and the deleted one are not |
| `messageMenu.test.ts` (8 tests) | the eight entries and their order; the saved label; who may edit and until when; only Delete on a deleted message, with one reason; Reply where one cannot write; both copy formats; the forwarded label never shows an id |

**Not checked.** Nothing of this stage was looked at on screen: the application was
not started. So the menu itself — where it opens, that Back / Refresh stays away
while it is open and returns elsewhere, the keyboard in it, the "More" buttons —
the Forward dialog, the Saved Messages screen, the two confirmation dialogs and the
"Forwarded from" line are covered by the type check, the builds and the tests of
their rules only. Writing to the clipboard from the WebView was not tried (the same
call is already used by the firewall help; a fallback is in place). A forward
between an updated computer and one on an older build was not tried. A channel as
a forward target is covered by the same rule as a group but has no test of its own.
macOS and Linux were not tried.

### Stage 5 — 12 December 2026

**Automated.** `cargo fmt`, `cargo clippy -D warnings` (workspace, and the shell
with `--features admin`) clean; 332 Rust tests pass, 1 ignored; 46 frontend tests
pass; `tsc` clean; both frontends build. New tests:

| Test | What it proves |
|---|---|
| `notes_to_self_stay_with_their_owner_and_come_first` (core, two employees, one restart) | created once, the same id again, and `open_dm` with one's own id still refused; kind and source `notes`, the owner the only member; a text and a file are kept, `stored` and never `pending`, found by the search (in all and in that conversation), replied to, edited with history, saved under "Notes to Self"; nothing is queued for it; after A's full offer and after B asks for the conversation by its id, B holds no such conversation and no event of it, and B's search finds nothing; A's file server refuses B the file; B's own notes are another conversation and A gets nothing of them; B writes A's notes into its own database as a conversation of the two and sends a properly signed message there: A records `events_rejected`, shows nothing new and keeps nothing in its log; with a pinned, newer direct conversation the notes are still first; the unread total is the one message B wrote; no notification; delete chat, mute, pin and both ways of marking unread are refused, and reading writes no event; a forward into the notes names its author and queues nothing; deleting a note removes it, its file on disk and its search hit, with no line left; after a restart the same id, first place, texts, search and saved entry |
| `notes_go_to_the_owners_devices_and_are_taken_from_nobody_else` (sync, two devices of one employee and a third of another) | the target is the owner's other device only; another employee is not offered the conversation and gets nothing by asking for it, in a partial or a full offer; the genuine event handed on by the other employee's device is refused and creates nothing; from the owner's first device it arrives and creates the conversation with kind `notes` and one member; delivered, never unread on either device; the second device passes it on to nobody; a message signed by the other employee into these notes, and one into their own notes, are refused and leave the log as it was; an edit and a deletion made on the second device reach the first, the deleted note leaving nothing in either view; both logs equal, nothing pending |
| `a_forged_first_note_does_not_create_the_conversation` (sync) | on a device that has not opened its notes, a forged first note is refused and no conversation appears; with a member table tampered to include another employee, a note is still queued for nobody and the conversation is not offered to them |
| `notes_conversation_id_is_per_employee_and_never_a_dm_id` (proto) | the same id for the same employee, another for another, and neither the direct conversation with oneself nor with anyone |
| `only_dm_is_direct` (core, extended) | the `notes` source and its label; never "Direct" in a label or a title |
| `swipeReply.test.ts` (13 tests) | the dead zone; a held press; following from the edge of the dead zone; one pixel short of the threshold and at it; resistance and the limit; taking a reply back and pulling past the start; vertical, diagonal and unclear movement never swipe and stay cancelled; drifting after the decision; the other way, and each side's own way; a text selection before and during; a cancelled gesture and a plain click never reply; the touchpad: pulling, taking back, the other side, and vertical steps and wheel notches left alone |
| `chatList.test.ts` (4 tests) | Notes to Self first in All whatever order the list arrives in, the rest in their order; in no other filter, even with a count; out of the unread total |
| `messageMenu.test.ts` (1 more) | "Mark as Unread" unusable in Notes to Self with its reason, the other seven as anywhere |

**Not checked.** Nothing of this stage was looked at on screen: the application
was not started. So the swipe itself was never performed: that the bubble
follows the pointer, the arrow, the ease back, that a click, a text selection,
vertical scrolling, the context menu and the buttons over a message are
undisturbed in the WebView, and that the text box takes the keyboard, are covered
by the tests of the rules, the type check and the builds only. The two-finger
touchpad scroll was written from how such scrolls are reported (small sideways
wheel steps) and never tried on a touchpad; whether the WebView delivers them, in
which direction on each system, and how momentum feels, is unknown. A touch
screen was not tried. Notes to Self on screen — the first row, its picture, the
header, the one-button delete dialog, the placeholder, the Forward dialog — were
not seen. Two computers of one employee are covered by the sync test only, not
by two running applications; the file of a note fetched by the employee's other
computer goes through the unchanged download path and has no test of its own.
A computer on an older build beside an updated one was not tried. macOS and
Linux were not tried.

### Stage 6 — 12 December 2026

**Automated.** `cargo fmt`, `cargo clippy -D warnings` (workspace, and the shell
with `--features admin`) clean; 348 Rust tests pass, 1 ignored; 59 frontend tests
pass; `tsc` clean; both frontends build. New tests:

| Test | What it proves |
|---|---|
| `a_file_waits_for_accept_and_lands_in_received_files` (core, two devices, one restart) | after a file message arrives and a second and a half pass: state `remote`, no partial file, no stored file, not even the file's folder, no transfer, no Received Files folder; the popup reads "Admin wants to send you Q3 report.txt (684 KB)"; decline tells the sender (`declined`) and raises one card there, adds no unread and no message, and a second decline writes no event; "accept anyway" completes, the sender learns `completed`, the event logs of both are equal; the copy is at `Received Files/Admin/Q3 report.txt` with the right bytes and is a different file from the stored one (overwriting the copy leaves the stored file intact); the sender has no received files; a second file of the same name becomes `Q3 report (2).txt`; a deleted copy is listed as removed and put back from the store; with both copies gone it is listed as missing and fetched again; a relative folder is refused; a chosen folder is a personal preference (passes `merge_unprivileged`) and takes the next file only; a folder that cannot be created leaves the transfer Completed with `copy_error`, no path, the file readable from the store, and the sender told `completed`; with the Files switch off a finished transfer is quiet; a message deleted for everyone takes its unchanged copy and leaves a changed one; list, state, answers and preferences are the same after a restart |
| `a_transfer_is_paused_resumed_cancelled_and_interrupted` (core, two devices, two restarts; transfers slowed by a test hook) | pause keeps a partial file that stops growing, `partial_bytes` matches it, the sender reads `accepted`; still paused with the same bytes after a restart; resume completes and the stored file and the copy equal the original; cancel while running leaves no partial file and tells the sender `cancelled`; a paused transfer can be cancelled; accepted again it completes from the beginning; the application closed mid-transfer leaves `interrupted` with a reason and a partial file, and the retry completes with the right bytes and writes one event only (the completion) |
| `a_damaged_or_short_file_fails_and_is_never_copied` (core, two devices) | the sender's copy damaged (same size): the transfer ends `failed` with the checksum reason, nothing stored, no partial file, no Received Files folder, `open` refused, the sender told `failed`, one card on each side; the sender's copy cut short: `failed` again and news again; with the real file back a retry completes and the copy is made |
| `pictures_wait_for_accept_unless_the_user_allows_them` (core, two devices) | a settings file from before the switch reads as off; off: a picture stays `remote` with its preview and nothing on disk; on: the next picture arrives by itself, is copied and the sender learns `completed`, while a picture the user declined stays declined; with the organization's limit at 0 the switch fetches nothing |
| `files_send_fetch_verify_and_safety`, `broadcast_files_reach_recipients_only_and_are_verified` (core, changed) | the picture is fetched by itself only after the switch is on, and a program still never is; in a broadcast all four files, the picture included, wait for Accept |
| `a_file_response_reaches_the_sender_and_only_a_recipients_counts` (sync, three devices) | the sender cannot answer for its own file; an answer about a file the message does not carry, or a message that does not exist, is refused and stores nothing; an accepted answer reaches the sender as an answer (no message, no unread) and is news once; `declined` arriving after a later `completed` changes nothing and both logs are equal; an answer properly signed by an employee outside the conversation is not accepted from them or from a member; a member's device that skips its checks and signs an answer about another file: stored, marked rejected, not applied; after the message is deleted for everyone its answers are gone and a late one adds none |
| `file_responses_in_a_group_follow_membership_and_a_rebuild` (sync, four devices) | each member's own answer reaches the others; a non-member's signed answer counts for nothing; the view rebuilt from the log has the same answers; after a member is removed their device refuses to write one and one signed by it all the same does not count |
| `the_latest_answer_of_each_recipient_stands`, `states_serving_rules_and_shared_files` (store) | order of answers; the answers go with a deleted message; a restart turns `downloading` into `interrupted` and leaves `paused`; a file that is here is not downgraded by a late stop; the received columns, the first download time standing, the list leaving out a deleted message |
| `received.rs` (4 tests) | the copy by conversation; the same file is reused; another of the same name is numbered, also without an extension; an edited copy is left and a new one written; a real copy; `..`, absolute paths, slashes, device names and non-ASCII in the folder and file names all end exactly two levels inside the root, and nothing is written outside; a folder that cannot be created and a missing source are errors and leave no empty file |
| `a_broken_connection_is_interrupted_and_a_wrong_file_is_failed`, `the_speed_shown_follows_the_samples_without_jumping` (core) | which ending is Failed and which Interrupted; the smoothing |
| `robustness.rs` (proto, extended) | kind 9 is known, synchronized, round-trips; an unknown status does not decode; the version is at least 5 |
| `fileTransfer.test.ts` (13 tests) | the stage for every stored state with and without a running transfer; Preparing; the sender's stage for one and for several recipients; one's own file on another computer; one answer per person, silence is waiting; the bubble's wording, never an employee id; the buttons of each stage, and no Open before Completed; the "Accept all" wording; percent; time remaining only when it can be said (no speed, zero, negative, NaN, done, more than a day); its wording; speed; the progress line without invented numbers; the kind of a file |

**Not checked.** Nothing of this stage was looked at on screen: the application
was not started. So the request card, its buttons, the progress bar and line
while a real transfer runs, the sender's status and its details, "Accept all",
the "Preparing…" chip, the Received Files screen, the folder picker and the popup
cards for files are covered by the tests of their rules, the type check and the
builds only. Opening a file, "Show in folder" and "Open Received Files folder"
start the system's file manager and are not called by any test; their refusal
of programs is. A connection that drops in the middle of a transfer is covered
at the rule (`state_after`) and by the application closing, not by a cable
pulled between two running computers. Do not disturb and mute for the file
cards share one check with the Files switch, of which only the switch was run.
The default folder is the real Documents folder only in an installed build: every
test uses a folder beside its scratch data, so `dirs::document_dir()` itself was
not exercised, nor a read-only or full disk (a folder that cannot be created
stands in for them), nor a path longer than Windows allows. On the development
computer `Documents\Received Files` already exists and holds files of another
program directly in it; this application adds its own folders per conversation
there and overwrites nothing, which was not tried on that folder. Channels: an
answer there is covered by the group rules and has no test of its own. A
computer on protocol 4 beside one on protocol 5 was not tried (the refusal is
the existing version check). macOS and Linux were not tried.

### Stage 7 — 12 December 2026

**Automated.** `cargo fmt`, `cargo clippy -D warnings` (workspace, and the shell
with `--features admin`) clean; 349 Rust tests pass, 1 ignored; 91 frontend tests
pass; `tsc` clean; both frontends build. The built employee bundle (`dist/` after
`npm run build`) was searched for `/network/devices`, `/network/settings`,
`/admin`, "Network Devices", "Network Settings" and "Administration": none of
them is in it; all are in the Admin bundle. New tests:

| Test | What it proves |
|---|---|
| `the_chat_list_names_files_forwards_and_waiting_requests` (core, two devices) | a text has no file, no forward mark, nothing waiting; a message that is only a file is named by its file on both sides and waits on the recipient only (the sender has 0); a second request is counted with the first; a declined one is no longer waiting; a later text leaves the request waiting and names no file; a forward is marked on both devices; deleted for everyone it is no forward; after "Delete chat" the row is gone, and a new message brings it back alone, unread 1, with nothing waiting |
| `navigation.test.ts` (7 tests) | the entries and their order, none of them a filter; no administrator's name or path in the shared list; every old path (`unread`, `dm`, `groups`, `starred`, `direct`, unknown, `/departments`) and where it leads, never to another redirect; the chips' paths; the current place for every path, old and new, including a path below Network Settings and paths that only begin alike; trailing slash, query, fragment; badge text and the label read aloud |
| `chatRowMenu.test.ts` (6 tests) | the four entries and their order for a direct conversation, a group, a channel and an unknown kind; each label and action by the state (read / unread / marked, pinned, muted); nothing for Notes to Self whatever is reported for them, nor for a broadcast; which action closes the open conversation; where the menu opens from the pointer and from the keyboard |
| `chatList.test.ts` (23 tests, 19 new) | Groups and Channels apart, `dm` still Direct, an unknown kind in All and Unread only; marked as unread without a count is unread and shows a dot, a count wins and is capped; chip counts equal what each chip shows; a text of its own for every empty filter; waiting files added up; the order (notes, pinned, latest, none last), how a new message, a pin and a returning chat move a row, equal ones keep their order, the input untouched; a chat that left the list is forgotten and closed only if it was open, one opened before the list arrived is left; the preview for a direct conversation, a group and a channel (first name, "You:", never an id, nothing for a blank name), a file with one or several files, without a known name, with a caption, a forward, a deleted message (never a forward or a file), typing, Notes to Self, and a conversation without a message; the time for today, yesterday just before midnight, six and seven days back, another year, a later day, across a new year; the search without case, accents, full-width letters and extra spaces, every word in any order and across fields, names beginning with the query first, a channel by its department, nothing for an empty query |

**Not checked.** Nothing of this stage was looked at on screen: the application
was not started. The whole layout is reasoned, not seen. In the order in which
it is most likely to need adjustment:

1. **The rail at 960 × 640 in the Admin application** (13 entries). By the
   arithmetic it fits without scrolling with 16 pixels to spare (rows of 34,
   status bar 40); if the window's inner height is less than 640 the middle part
   scrolls, and a scroll bar of 8 pixels then narrows the 48-pixel entries.
2. **Where the rail collapses** (below 1180 wide or 720 high): a guess at where
   the conversation needs the room. The wide rail is 212 pixels; "QTONZ CONNECT
   Admin" beside the logo may be cut with an ellipsis.
3. **The "…" button of a row**: it sits on the top-right corner over the time,
   which is hidden while the pointer is on the row. Whether that reads well, and
   whether it should stay visible on the open row, is a matter of seeing it.
4. **A row at 320 pixels** with a long title, the kind badge, pin, mute and time
   in one line, and in the second line the preview with "Forwarded:", the amber
   file count and the unread count: the title and preview give way first.
5. **The three chips** share the width of the list; the Unread chip also carries
   its count.
6. **Badges on the collapsed rail** (top-right corner of a 48 × 34 entry) may
   touch the icon for "99+".
7. **Settings**: the popup kinds are indented under their main switch with a
   line; the three folder buttons wrap; long folder paths break anywhere.
8. **Received Files**: the folder line with its link, and the amber line of
   waiting requests with one button per conversation.
9. **The page headers** of Notifications (a link and a button beside a
   two-line subtitle) at the narrowest width.
10. The focus ring inside the scrolling part of the rail (8 pixels of padding
    were left for it), and the row menu's place when opened from the keyboard.

Also not tried: the row menu against Back / Refresh in the WebView (the
mechanism is the one the message menu uses, and its rules are tested); Escape in
the menu and in the dialog opened from the list; the tooltip of a collapsed
entry; the folder picker from Settings; the theme buttons. `ConversationRow`
gained fields, and the generated files in `src/lib/bindings` were not
regenerated (`src/lib/types.ts`, kept by hand, has them). The pass over the
attachments table for the list was not measured on a large database. macOS and
Linux were not tried.

### Stage 8 — 12 December 2026

**Automated.** `cargo fmt`, `cargo clippy -D warnings` (workspace, and the shell
with `--features admin`) clean; 359 Rust tests pass, 1 ignored; 91 frontend tests
pass; `tsc` clean; both frontends build. Each test below was written before its
fix and seen to fail: the sync and store ones in this tree, the four core ones
against a copy of the last commit with only the tests added.

| Finding | Test | What it proves |
|---|---|---|
| 1 | `nothing_is_created_on_the_id_of_notes_or_of_a_direct_conversation` (sync, three devices) | a `GroupCreated`, `BroadcastCreated` and `ChannelCreated` signed by B on the id of A's notes, of the direct conversation of A and C, and of A and B, handed over by B and by C: nothing is made of the first two, the third is at most a direct conversation of two with no message; the rules that need only the event refuse too; A's notes are then of kind `notes` with one member and sent to nobody, and the conversation with C has A and C; on a device that already holds a group row on its notes id nothing is taken into it, `ensure_notes` fails, nothing can be authored in it and it is not offered |
| 1 | `a_row_of_another_kind_is_never_taken_for_notes_or_a_direct_conversation` (store) | `ensure_notes` / `ensure_dm` fail on a group or channel row and add no member; the real ones are made once; neither is taken for the other |
| 1 | `a_conversation_squatting_on_a_computed_id_is_an_error` (core) | `notes_open`, `open_dm` and `send_dm` return the error and write no event |
| 1 | `computed_ids_are_told_from_ids_drawn_at_creation` (proto) | version 5 ids and no others |
| 2, 3 | `channel_changes_are_judged_the_same_on_every_device` (sync, four devices) | a grant holder's rename applied by one device before the revocation and received by another after it is the same on both; a rename made after the revocation is shown by a device that has not heard of it, refused by one that has, and drops out of the first when the directory reaches it, with no directory edited to reconcile; a forged change by the revoked holder and one by an administrator of the organization are refused by every device, unacknowledged, with the log unchanged and no picture decoded; a device whose directory is late refuses and then takes the change when the directory arrives; later renames and directory changes decode nothing; a manager's malformed picture is stored, rejected once and not looked at again |
| 2 | `channel_is_managed_by_its_creator_and_administrators_only` (sync, rewritten) | the creator from outside the department; an ordinary member refused; a device made to believe its user holds a grant: the others refuse its rename on receipt and stay in agreement without anything being done to them; an administrator of the organization refused; grant holders rename and remove the picture; two concurrent changes end the same everywhere |
| 3 | `the_events_waiting_in_a_channel_are_bounded` (sync) | of 2040 messages by somebody outside the department exactly 2000 are kept; members' messages still arrive; when the author joins, what waited is shown and the rest is taken when offered again |
| 4 | `a_file_is_not_given_to_someone_who_only_names_its_hash` (core, three devices) | a message of Carol's naming the hashes of a file Newbie received from Admin and of one in Newbie's notes: both wait on Newbie's device (2 waiting in the list); Carol's requests to Newbie's file server end `failed` with nothing on her disk; Newbie accepts one: complete at once, copied to Received Files, Carol told `completed`, and Carol's next request still fails; the other conversations unchanged; with nobody connected, accepting the other still completes |
| 4, 6 | `states_serving_rules_and_shared_files` (store, extended) | somebody else's message naming a held file is `remote` and not servable; declined there leaves the first row; accepted from held bytes is `local` and not servable; one's own message naming it is `local` and servable, naming an absent file stays `remote` |
| 4 | `a_forward_names_the_first_author_and_carries_the_file` (core, changed) | a forward of a file its recipient already has waits, and is complete at once on Accept; forwarding and fetching from the forwarder as before |
| 5 | `the_migration_turns_stars_into_saved_messages` (store, extended) | a starred message hidden on this device is not saved by the migration |
| 6 | `a_file_answered_in_one_conversation_is_not_answered_in_the_other` (core) | the same file sent directly and in a group: declined in one, the other still waits and its sender-side answer list is empty; received in the group, the direct one stays declined; "accept anyway" there completes at once; two entries in Received Files |
| Hardening | `a_picture_is_set_by_administrators_and_must_be_a_small_jpeg` (sync, extended) | too many bytes, wrong signature and too many pixels are refused with nothing decoded; a check that panics answers "no" |
| Hardening | `a_forward_origin_with_invisible_or_direction_characters_is_refused` (sync) | eight names with an override, isolates, zero-width characters, a line separator, a soft hyphen, a tag character: not written by the sender, and when signed all the same, never shown; names in Latin with accents, Devanagari, Arabic and Chinese accepted |
| Hardening | in `a_forward_names_the_first_author_and_carries_the_file` (core) | a forward claiming to be from the administrator under another name is shown with the directory's name; one from an unknown employee with the carried name |
| Hardening | `a_copy_is_marked_as_received_from_elsewhere` (core) | on Windows the copy has the stream with `ZoneId=3`, the stored file has none, the copy's content is unchanged; a mark that cannot be written fails nothing |

**Not checked.** Nothing was looked at on screen: the application was not
started. The channel panel's new sentence and the card's transfer lookup are
covered by the type check and the builds only. The directory-name test of a
forward and the panic guard were written with their change, not seen failing
first (the first shows a new preference, the second cannot be provoked without a
decoder bug). A real hostile JPEG that panics the decoder was not found or
tried. Explorer's and SmartScreen's behaviour towards a marked file, a FAT
volume and a network share were not tried. A real second Accept of a file while
its transfer runs through another message is covered by the code path only, not
by a test. The waiting-event bound was not measured on a large database (one
`COUNT` per event of an author outside the department). macOS and Linux were
not tried.

### Stage 9 — on screen, 12 December 2026

Windows 11, release programs of version 0.4.0 on scratch data (one Admin, one
employee), driven through the real commands and with real mouse input.

| Checked | Result |
|---|---|
| Navigation rail, 1280 px and at the minimum 960x640 | labels at full width; icons with badges when narrow; nothing cut off with all Admin entries |
| Chat list | Notes to Self first; All / Unread / Direct chips; file name and "Forwarded" in previews; waiting-file and unread counts |
| Chat-row menu | Mark as unread, Pin, Mute, Delete chat |
| File request | Accept / Decline card, nothing fetched before Accept; after Accept the file verified and copied to Received Files\<conversation>; the sender reads "Received by <name>" |
| Group details | picture set on one computer and shown on the other; "Created by"; Creator / Admin / Member badges |
| Message menu | the eight actions in order; Edit off on somebody else's message; only this menu open |
| Forward dialog, Saved Messages, Settings, Received Files | open and show the expected content |
| Swipe to reply (real drags) | 30 px: nothing; 120 px: reply mode with the cursor in the box; Escape cancels; a vertical drag: nothing; a drag on the text selects text |

Found on screen and fixed: an error in the employee application's status bar
(it asked for the Admin-only connection log; present since 0.3.0); role badges
running over the designation in the group panel; the Admin name cut off in the
rail.

**Not checked.** Sounds by ear. macOS and Linux on a real desktop. Two physical
computers. An installed copy (the installers were built, not run). A channel on
screen (needs a second department and a grant). Touchpad two-finger swipe. A
connection dropping in the middle of a transfer. Explorer's reaction to the zone
mark on received files. An update from 0.3.0 with real data (covered by the
migration tests only).

### Logo and loading screen — 12 December 2026

The owner's new logo, with round corners, replaces the application icon and the
logo inside the application. The loading screen shows the logo, the name and a
loading bar only; a failed start still shows its reason. Seen on screen: the
loading screen from 0.8 s to 5.7 s after start with no step list, the logo in the
rail and on the sign-up screen, and the new icon inside both built programs.

### Stage 10 — 13 December 2026

**Automated.** `cargo fmt`, `cargo clippy -D warnings` (workspace, and the shell
with `--features admin`) clean; 366 Rust tests pass, 1 ignored; 105 frontend
tests pass; `tsc` clean; both frontends build. No new event kind; the protocol
version stays 5; migration 0015. New and changed tests:

| Test | What it proves |
|---|---|
| `one_reaction_per_person_whatever_order_the_events_arrive_in` (sync, six devices in a group) | an older build's events (👍, ❤️ with no removal between, 🔥 given and taken back) handed to five devices in five different orders, one by one and as one batch: every device shows ❤️ alone, the same after its view is rebuilt from the log, and only the author of the message is told, once; this build's replacement (removals, then 🎉) in five orders: 🎉 alone everywhere, announced to nobody again, and no other row left standing; another person's reaction counts beside it; the same emoji again leaves none; two rows with equal Lamport value and time written in opposite orders give the same answer |
| `replacing_a_reaction_leaves_one_notification` (sync) | the heart arriving before the thumbs-up it replaced, the written order, and all three events in one step: one notification each, showing the heart, unread; given and taken back (also replaced and taken back) within one step: none; changed after it was read: corrected and still read |
| `a_reaction_notifies_the_author_of_the_message_exactly_once`, `emoji_sequences_round_trip_as_plain_unicode` (sync, changed) | another emoji of the same person corrects the entry instead of adding one; each emoji in turn is the one reaction, code point for code point, and taking the last back brings the one before forward (older build's events) |
| `several_reactions_of_one_person_become_one_when_the_database_is_updated` (store) | a schema-14 database with several reactions and notifications per person: after the update one reaction per person is shown, the rows are untouched, one notification per person is left (the one in force, or the newest), and a second run changes nothing |
| `a_reaction_notifies_once_per_person_and_read_state_is_kept` (store) | one entry per person and message; another emoji corrects it; read stays read; old entries are folded |
| `a_person_has_one_reaction_on_a_message` (core, two devices, one restart) | replace is shown at once and reaches the other device; exactly `ReactionRemoved` + `ReactionAdded` are written; the rows an older build shows are the one emoji; the same emoji takes it back; two emojis written the old way show the later one, choosing the hidden one makes it the only row, and taking the shown one back leaves none; each person has their own; the same in Notes to Self and on a broadcast; the same after a restart |
| `reaction_notifications_history_preferences_and_toast` (core, changed) | a changed reaction: one entry, the popup text and the history agree, nothing announced after it was read |
| `clearing_broadcasts_is_local_and_never_takes_an_unread_one_by_itself` (core, three devices, one restart) | switch off: nothing goes at +100 h; the switch passes `merge_unprivileged`; on: nothing unread goes at +100 h, a read one stays at +11 h and goes at +13 h; the interface is told; the event log and the queue are as before and the sender and the third device keep all three, the sender still knowing it was read; the received file stays listed and on disk; an unread one removed by hand and the unread count drops; a second removal and a non-broadcast are refused; removed ones stay removed across a restart, a reconnect, a new reaction arriving in one and a fresh offer; Clear removes all three on the third device, count 0, log unchanged, the others untouched; a new broadcast arrives as usual; sent ones go by the time they were sent while recipients keep theirs; a reaction to a cleared broadcast is recorded with `message_hidden` and brings nothing back |
| `automatic_clearing_takes_read_broadcasts_older_than_twelve_hours`, `a_removed_broadcast_leaves_the_list_and_nothing_else` (store) | the boundary (12 h + 1 ms goes, exactly 12 h stays), unread kept, switch off = nothing, a clock set back; the sent/received time, the unread total, what stays stored |
| `reactions.test.ts` (8 tests), `broadcastClear.test.ts` (3 tests) | add, replace, take back, several of one's own from before the rule, counts per emoji, one's own marked, tooltips by name; the counts and wording of the Clear confirmation |

**Not checked.** Nothing was looked at on screen: the application was not
started. The highlight of one's own reaction, the optimistic change, the Clear
button and switch in the header (their place and width at 960 pixels), the
confirmation dialogs, the Settings section, the "removed from this computer"
lines in Notifications and on the Broadcast screen are covered by the tests of
their rules, the type check and the builds only. The 10-minute timer itself was
not waited for (the function it calls is tested with the time passed in). A real
computer on the older build beside an updated one was not tried (its events were
written by hand in the tests). A channel has no reaction test of its own (same
read path as a group). The taskbar badge was not seen dropping; it counts the
same list the test counts. macOS and Linux were not tried.

### Stage 10 on screen — 13 December 2026

Version 0.4.1, release programs on scratch data (one Admin, one employee).

| Checked | Result |
|---|---|
| Three reactions in a row by one person on one message | after each, exactly one stands; the other computer shows only the last; one notification, not three |
| The reacting person's own choice | marked in the quick row and on the chip |
| Broadcast screen | "Clear after 12 hours" switch (off) and "Clear" in the header; "Remove from this computer" on each broadcast |
| Clear with two unread broadcasts | the dialog says "Remove all 2" and that 2 are unread; after it the list is empty and the count on the rail is gone |
| The sender's computer after that | still has both broadcasts |

Not checked on screen: the automatic clearing after 12 hours (covered by tests
with the time passed in), and the same on macOS and Linux.
