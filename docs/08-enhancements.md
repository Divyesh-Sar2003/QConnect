# QTONZ CONNECT — Enhancements: assessment and plan

Status: **approved; all modules E1 to E9 built** (2026-11-21), see "Progress" in section
6. Sections 1 to 5 are the proposal as it was approved, amended by the owner's
decisions in section 6. It answers the six points asked for before implementation: project
assessment, compatibility, database changes, networking changes, new screens, and
the implementation plan. It follows the same rule as the first twelve phases: one
module at a time, each approved before the next starts.

---

## 1. Current project assessment

Branch `phase-11-packaging-and-testing`, commit `2a90e1d`, working tree clean.
220 Rust tests pass. Tested on one Windows PC only (see
`tests/scenarios/RESULTS.md`); never built on macOS or Ubuntu.

What already exists and matters for these features:

| Requested | Already in the application | Missing |
|---|---|---|
| Broadcast | Signed event log, per-device queue with retry, acknowledgement after commit, duplicate rejection, delivery through other members, files over TLS with SHA-256 check | A conversation type with an audience, the sending rules, the screens |
| Active employees | Signed employee directory (name, ID, department, designation), presence from the heartbeat of authenticated connections, a basic Departments page with a text filter | Offline employees are listed but there is no status filter, last seen, device list, profile view or profile image |
| Reaction notifications | Reactions are signed events and already synchronize; a `notifications` table exists but nothing writes to it | Notification records, the bell and history, preferences |
| Department broadcast | Departments in the directory | Department administrators (a new permission in the signed directory) |
| Source identification | Every event carries a conversation id; conversations have a `kind` (`dm` or `group`) | Badges, notification wording, the broadcast kinds |
| Emoji | A small picker with six quick reactions | Full picker, search, recents, skin tones, consistent artwork |
| Startup screen | — | The window currently appears only after the engine has started |
| Deletion | "Delete for everyone" exists as a signed event: the author, or a group administrator, can delete; the text is removed and "This message was deleted" is shown | Delete for me, organization moderation with a reason, delivery status of a deletion |

So about half of the request is new screens on mechanisms that exist, and half is new
rules. No part of it needs a server.

## 2. Compatibility with the existing architecture

**Everything requested fits the existing design, with three points that need a
decision because they touch a promise the product currently makes.**

1. **A broadcast is a conversation, not a new transport.** Each broadcast becomes
   its own conversation of a new kind, created by one signed event that names the
   audience. That reuses, unchanged, the parts that are already tested: queueing for
   offline devices, retry, acknowledgement, duplicate rejection, relay through other
   recipients, and file authorization ("a device may fetch a file if its employee is a
   member of the conversation the message is in"). UDP is not used for content; it
   never has been.

2. **Presence is what this computer can see.** Presence comes from the heartbeat on
   an authenticated connection. In an office where every computer can reach every
   other, that is everyone. A computer that this one cannot reach directly shows as
   offline here even if it is on. "Last seen" likewise means *last seen by this
   computer*, and will be labelled so. Stale values are never shown as live: a status
   is "online/away/busy" only while the connection exists.

3. **Administrator moderation conflicts with a current guarantee.** Today an
   administrator's device holds only the conversations that administrator is in, and
   the administrator guide says administrators cannot read other people's messages.
   Removing an "inappropriate message" from a conversation the administrator is not
   part of requires either breaking that guarantee or a report step. See decision D3.

Other compatibility notes:

* **All devices must be updated.** New event kinds are ignored by old builds. The
  behaviour of an old build that receives them will be tested in module 2 and, if it
  drops rather than keeps them, the protocol version is raised so that mixed versions
  refuse each other cleanly instead of losing data.
* **Scale.** A broadcast to N employees is queued once per recipient device on the
  sender and also spreads recipient-to-recipient, as group messages do. Tested so far
  with 3 devices. "100+ peers" can be approached on one PC with many command-line
  instances; it is not the same as 100 computers and will be reported as what it is.
* **One department per employee**, as today. "Department memberships" in the request
  maps to the existing directory field; multiple departments per person is not
  proposed.

## 3. Database changes

One migration per module, added to `crates/qtonz-store/migrations/`, each additive:
no existing table is dropped or rewritten and no message history is touched.

The request lists ten models. How they map:

| Requested model | Plan |
|---|---|
| Broadcasts | **New** `broadcasts` (conversation id, audience type, department ids, recipient count, directory version it was written against) |
| BroadcastRecipients | **New** `broadcast_recipients` (broadcast, employee, delivered time, read time) — kept as a table rather than derived, so the status screen is one query |
| BroadcastAttachments | **Existing** `attachments` (a broadcast's files are attachments of its message) |
| MessageReactions | **Existing** `reactions` |
| Notifications | **Existing** `notifications`, extended: actor, emoji, source kind, and a unique key so the same reaction can never notify twice |
| MessageDeletions | **New** `message_deletions` (message, deleted by, reason, kind: author / group admin / moderation, event id) and **new** `hidden_messages` (delete for me; local only, never synchronized) |
| DepartmentMemberships | **Existing** `users.department_id` |
| DepartmentPermissions | **New** `department_admins` (department, employee), filled from the signed directory |
| DevicePresence | **New** `device_presence` (device, last heartbeat, last presence, last seen) so "last seen" survives a restart |
| SyncEvents | **Existing** `events` and `sync_queue` |

`conversations.kind` gains the values `broadcast_all`, `broadcast_dept` and
`broadcast_custom`. Indexes: recipients by broadcast and by employee; notifications by
unread and time; deletions by message. Foreign keys cascade from the conversation, as
the existing tables do.

## 4. Networking and protocol changes

No new ports, sockets or frame types. Changes are in what the signed events and the
signed directory say.

| Change | Where |
|---|---|
| New event `BroadcastCreated` (kind 30): audience type, department ids, the recipient list as it was when sent, text, attachments, directory version | `qtonz-proto/src/events.rs`, applied in `qtonz-sync` |
| Rule: only the author may post in a broadcast; recipients may react and mark it read | `qtonz-sync/src/apply.rs` |
| Rule: the author must be allowed to address that audience (D1). Checked by every receiving device against the signed directory. A device whose directory is older than the one the broadcast names keeps the event and applies it when its directory catches up, rather than refusing it | `qtonz-sync`, `qtonz-core` |
| Directory document: department administrators | `qtonz-identity/src/documents.rs` (new field, defaulted so older documents still verify) |
| New event `MessageModerated` (kind 16) with a reason, valid only from a device whose authorization carries the administrator role (D3) | `qtonz-proto`, `qtonz-sync` |
| Deletion status: the existing per-device acknowledgements are recorded against the deletion event, so the screen can say "removed on 7 of 9 devices" | `qtonz-store`, `qtonz-core` |
| Profile image (D5): a small signed profile record gossiped between devices | `qtonz-proto`, `qtonz-core` |

Unchanged: TLS 1.3 with pinned keys, enrollment, discovery, the file protocol, the
rate limits.

## 5. New screens

| Screen | Content |
|---|---|
| **Active Employees** (replaces Departments) | Everyone in the directory, online or not: picture, name, ID, department, designation, status, last seen, devices. Filters: all / online / away / busy / offline / department. Search. Start a message. Profile panel. |
| **Broadcast** | History of broadcasts sent and received, search, composer with audience choice (everyone / departments / chosen people), emoji, several files. Per broadcast: sender, time, recipient count, delivered and read counts, and the list of who has and has not. |
| **Department Broadcast** | The same screen filtered to department audiences, limited to the departments the user may address. |
| **Notifications** | Bell with unread count; history; click opens the conversation at the message; preferences (reactions on/off, sound). |
| **Source badges** | Direct / Group / Department / Everyone on the conversation list, header, message information, search results and desktop notifications ("New message in Android Development", "New company broadcast from Admin"). |
| **Emoji picker** | Categories, search, recently used, skin tones; in every composer and for reactions. |
| **Startup screen** | Logo, "Communication Without Boundaries.", the nine steps with real status. |
| **Delete dialog** | Delete for me / Delete for everyone; for moderators a reason field; afterwards the delivery status of the deletion. |

## 6. Implementation plan

Your proposed order is sound and is kept. Each module ends with: code, migration,
automated tests, a run of the desktop app against real command-line peers, updated
documents, and a stop for approval.

| # | Module | Main work | Automated tests |
|---|---|---|---|
| E1 | Active employee directory | `device_presence`, last seen, filters, profile panel, profile image (D5) | presence follows connect/disconnect; a dropped peer is offline within the heartbeat timeout; last seen survives restart |
| E2 | Source identification | conversation kinds end to end, badges, notification wording, search results; mixed-version check | every message row and notification carries the right kind; a group message can never render as direct |
| E3 | Company-wide broadcast | `BroadcastCreated`, sending rules, `broadcasts` tables, Broadcast screen, delivered/read status | broadcast reaches all; offline recipient gets it on return; a resend never duplicates; an unauthorized sender is refused by receivers |
| E4 | Department broadcast | department administrators in the directory, admin screen for them, audience limits | a department admin can address only their departments; held-until-directory-catches-up case |
| E5 | Broadcast file sharing | several files per broadcast, allowed types, progress per file | only recipients can fetch; corrupted copy detected; four files at once |
| E6 | Reaction notifications | notification records, bell, history, preferences, 🔥 and 😢 added | one notification per reaction even after resend or view rebuild; none for your own reaction |
| E7 | Emoji picker | library and bundled artwork (see risk below), recents, skin tones | storage is plain Unicode; round trip of sequences with skin tones and flags |
| E8 | Deletion | delete for me, moderation (D3), deletion status, file copies removed with the message | unauthorized deletion refused; deletion reaches a device that was offline; conflicting edit and delete converge |
| E9 | Startup screen | start the engine after the window shows; time-boxed steps; offline indicator | start with no network interface reaches the main screen and shows stored conversations |

### Decisions taken by the owner (2026-11-21)

These replace the defaults in the table below and the text above where they differ.

| | Decision |
|---|---|
| D1 | **Any enrolled employee may broadcast** to everyone, to any department, or to chosen people. There are no department administrators; the `department_admins` table and the directory change for it are dropped. Receiving devices still check that the sender is an active employee of the organization. |
| D2 | Recipients can react to a broadcast. A reply goes to the sender as a direct message. |
| D3 | **No administrator moderation.** Senders delete their own messages and group administrators delete in their groups, as today. `MessageModerated` is not built; the privacy statement in the guides is unchanged. |
| D4 | **Department channels are built.** A channel is a standing conversation for one department whose members follow the directory. Creating one needs a permission that an administrator grants to chosen employees in the signed directory (departments themselves stay in the directory, which only administrators can sign). Scheduled as module E4b, after department broadcast. |
| D5 | **No profile images.** The application keeps the coloured initials. The "profile image" column in Active Employees shows those. |

### Progress

#### E1 — Active Employees — built 2026-11-21

**Built**: migration `0003_device_presence.sql` and `qtonz-store/src/repo/presence.rs`
(this device's own record of when it last had an authenticated connection to each
device); `qtonz-core/src/employees.rs` (`employees_active`: every active employee of
the directory with live presence, last seen and devices), recorded on connect, on a
presence change, on disconnect and on shutdown; desktop command `employees_active`;
`src/views/ActiveEmployeesView.tsx` replacing the Departments page (route
`/employees`; `/departments` redirects): search, filters All / Online / Away / Busy /
Offline with counts, department filter, message button, profile panel with devices.
"Busy" in the filter includes Do not disturb. No profile images (decision D5).

**How presence is decided**: an employee shows a status other than Offline only while
an authenticated connection to one of their devices is open, with the value that
device reported on it; with several devices the most available one is shown. A stored
value is never shown as live. Last seen is the moment this device's connection to
them ended.

**Verified**: `active_employees_follow_live_connections_and_remember_last_seen` (three
real cores: listing, a status change, a device leaving, last seen surviving a restart
while presence does not) and `connect_then_seen_never_goes_backwards`; 224 Rust tests,
clippy, rustfmt, TypeScript and the frontend build pass. The screen was run in the
desktop app against two command-line peers on one PC: all three listed; after one peer
was stopped it showed Offline with a last-seen time within seconds; the status and
department filters, search, the empty result, the profile panel and the Message
button worked.

**Not verified**: more than three employees; several devices for one employee (the
choice of the shown status is covered only by code, not by a test); Away from idle
detection as seen from another computer; a peer on a different computer; macOS and
Ubuntu.

**Known limit**: if this application is killed instead of closed, last seen for the
peers connected at that moment is the time they connected or last changed status, not
the time of the kill.

**Try it**: `cargo test -p qtonz-core active_employees`, then in the app open Active
Employees from the side bar.

#### E2 — Source identification — built 2026-11-21

**Built**: `qtonz-core/src/source.rs`, the one place that turns a stored conversation
kind into a source (`direct`, `group`, and `department` / `everyone` / `selected` for
the broadcast kinds that E3 and E4 will create) and words a notification title from
it. Only `dm` is ever direct; a kind this build does not know becomes `unknown`
("Other"). `ConversationView.source`; `NotificationContent.source`; search results
carry the kind and stored title of their conversation (`SearchHit.conversation_kind`,
`conversation_title`, by a join in `messages::search`). In the desktop app
`src/components/chat/SourceBadge.tsx` (icon and word, so it does not depend on colour)
on the conversation list, the conversation header, search results and starred
messages. The command line shows the source in `dump` and `tail`. No migration and no
change on the wire.

**Notification wording**: "Direct message from Asha Mehta"; "New message in Android
Development" with the body starting "Bob Shah: "; "Asha Mehta mentioned you in
Design"; a group whose name has not arrived yet is "New group message". The wording
follows the stored kind, not whether a group name happens to be known. Titles for
broadcasts ("New company broadcast from …") are written and tested but nothing sends
them until E3.

**Mixed versions (the check promised in section 2)**: a build that receives a batch
containing an event kind it does not know cannot decode the batch at all. It stores
nothing from it, including the events it does know, and sends no acknowledgement, so
the sender keeps the whole batch queued and retries. Nothing is lost and nothing is
shown wrongly, but that conversation stops arriving on the old build for as long as
the unknown event is in the queue. Pinned by the test
`a_batch_with_an_unknown_event_kind_is_refused_whole`. Consequence for E3: the first
new event kind raises `PROTOCOL_VERSION`, so that old and new builds refuse each other
at connection time with a clear reason instead of stalling silently, and all devices
are updated together. The owner's installed copy (Phase 11 build) will therefore need
reinstalling when E3 is deployed. E2 itself changes nothing on the wire and works
against the installed build.

**Found and fixed on the way**: the test `event_flood_is_slowed_then_disconnected`
(Phase 12) failed about every second run. A peer that is cut off for exceeding the
hard event limit redials at once; when the new connection arrived before the old one
was cleaned up, it replaced it, no disconnect was reported, and the `rate_limited`
entry was not written to the security log. The connection manager now reports
`PeerEvent::RateLimited` whenever the limit closes a connection, and the log entry is
written from that. Ten runs in a row pass.

**Verified**: `only_dm_is_direct`, `notification_titles_name_the_source`, the extended
group test (source, title, body and search result of a group message) and direct
test in `qtonz-core`; 227 Rust tests, clippy, rustfmt, TypeScript and the frontend
build pass. In the desktop app, against two command-line peers on one PC: a direct
message and a group message from the same person arrived; the list, a search for a
word that is in both, and both conversation headers each showed the right badge.

**Not verified**: the notification as Windows actually displays it (the title and body
are tested as text; no toast was observed); starred messages in the app (same
component as search results); macOS and Ubuntu; a second computer.

**Known limits**: there is no "message information" view in the application, so the
badge is shown at the conversation, not per message. With the badge, a long group
name is cut off sooner in the conversation list (about 17 characters at the default
width); the full name is in the header.

**Try it**: `cargo test -p qtonz-core source`, `cargo test -p qtonz-proto unknown_event_kind`;
in the app, look at the conversation list and search for a word.

#### E3 — Company-wide broadcast — built 2026-11-21

**Built**: event kind 30 `BroadcastCreated` and `PROTOCOL_VERSION` 2 (`qtonz-proto`);
migration `0004_broadcasts.sql` and `qtonz-store/src/repo/broadcasts.rs`;
`qtonz-sync/src/broadcast.rs` (the rules) with `SyncEngine::create_broadcast`, and the
broadcast cases in `apply.rs` and `engine.rs`; `qtonz-core/src/broadcasts.rs`
(`broadcast_everyone`, `broadcasts`, `broadcast_status`); desktop commands
`broadcasts_list`, `broadcasts_send_everyone`, `broadcasts_status`;
`src/views/BroadcastsView.tsx` and `src/stores/broadcasts.ts` (route `/broadcasts`,
megaphone in the side bar with a count of unread broadcasts); command line
`broadcast send | list | status | read | react | delete`, and `tail` prints broadcasts.

**How it works**: a broadcast is its own conversation, created by one signed event
whose id is the conversation id. The event names the recipients (every active
employee of the sender's directory at that moment, without the sender) and carries
the text. From there it is an ordinary event: sent over the authenticated TLS
connection, queued per recipient device until that device acknowledges it, passed on
by recipients that already hold it, and stored once however often it arrives. Nothing
of it is sent by UDP.

**Rules every device applies**: the sender must be an active employee of the
directory (any employee may broadcast, decision D1); the recipient list is fixed, not
empty, without duplicates and without the sender, at most 5,000 people; the text is
at most 8,000 characters. In the broadcast's conversation nobody can post a message,
not even the sender; the sender may delete it; every member may react and mark it
read (decision D2: a reply is a direct message to the sender, which is what the
"Reply privately" button opens). A device accepts an unknown broadcast only if the
creating event names its employee as a recipient or was written by its own employee.

**Delivery and reading, and what the numbers mean**: `broadcast_recipients` holds,
per recipient, when *this device* first learned that one of their devices stores the
broadcast (their acknowledgement, their sync frontier showing the sender's first
event, or a read marker from them) and when they first read it. The screen says
"Confirmed on 3 of 5", never "delivered to 3": a recipient who got it through a
colleague's computer shows as "not confirmed" on the sender's until the two computers
have talked. Read markers are events and reach every member, so the read count is the
same everywhere once devices are in sync. A received broadcast counts as read after
it has been on screen for two seconds while the window has focus.

**Not conversations**: broadcasts are left out of `conversations()`, so they never
appear in the conversation list and cannot be written in from there. Search finds
them (badge "Everyone") and opens the Broadcast screen. The notification reads "New
company broadcast from Asha Mehta".

**Mixed versions**: as announced in E2, this module raises the protocol version.
Version 1 and version 2 devices ignore each other's discovery announcements and
refuse each other's connections with "incompatible protocol version". Every computer,
including the owner's installed Phase 11 copy, has to be updated together; until
then the installed copy and a new build do not see each other. The new build also
migrates the database to version 4, which the old build refuses to open.

**Verified**: 239 Rust tests, clippy, rustfmt, TypeScript and the frontend build
pass. New tests: `creation_rules` and `kinds_and_audiences_line_up_with_the_store`
(sync), `create_status_and_first_time_wins` (store),
`broadcast_reaches_everyone_once_and_tracks_delivery_and_reading` (a lost
acknowledgement causes a resend and no duplicate; a recipient that was off gets it
from another recipient; delivery is claimed only on proof),
`broadcast_rules_only_the_sender_writes_and_only_members_take_part`,
`broadcast_from_someone_who_is_not_an_active_employee_is_refused` (also a forged
recipient list), and in `qtonz-core`
`company_broadcast_is_delivered_queued_read_and_never_a_conversation` (three real
devices over TLS on one host: one switched off before sending and started
afterwards). Two older tests that hard-coded "kind 30 is unknown" and "version 2 is
foreign" were updated to what they mean now.

In the desktop app, against two command-line peers on one PC: a broadcast written and
confirmed on the Broadcast screen reached the running peer ("Confirmed on 1 of 2",
the other listed as not confirmed, one pending message in the status bar); that peer
could not answer inside it ("not allowed"); its read marker and reaction appeared in
the app ("read by 1", a thumbs-up from Bob Shah); the peer that was off received the
broadcast when started and the app went to "Confirmed on 2 of 2"; a broadcast sent by
a peer raised the unread count on the megaphone, showed "New", was found by search
with the "Everyone" badge, became read after being on screen, and the sending peer
then showed it as read; "Reply privately" opened the direct conversation.

**Not verified**: the notification as Windows displays it (title and body are tested
as text); a second computer, macOS and Ubuntu; more than three employees (the fan-out
of a broadcast to 100 or more devices has not been run, in tests or otherwise); two
devices of the same employee; the upgrade of the installed Phase 11 copy to this
build (the migration ran on the test data folders only); the Delete button in the app
(deletion is covered by the engine and core tests and was not clicked).

**Known limits**: only "everyone" can be sent in this module; departments and chosen
people are E4, files are E5. A broadcast cannot be edited from the screen. Someone
who joins the organization later does not receive earlier broadcasts. Every read
marker and reaction goes to every recipient, as in a group: for N recipients that is
up to N small events to each of N devices. A recipient deactivated in the directory
after sending still counts in "of N". While a broadcast has reached nobody yet and
the sender's computer is switched off, nobody can receive it: there is no server.
The sender's own other devices show delivery only as far as they have heard
themselves.

**Try it**: `cargo test -p qtonz-sync broadcast`, `cargo test -p qtonz-core company_broadcast`;
in the app, the megaphone in the side bar.

#### E4 — Department and selected-people broadcast — built 2026-11-21

**Built**: `AppCore::broadcast_send` with `SendBroadcastRequest { audience,
departments, recipients, text }` (`qtonz-core/src/broadcasts.rs`); desktop command
`broadcasts_send` (it replaces `broadcasts_send_everyone`);
`src/components/broadcast/BroadcastComposer.tsx` with the choice Everyone /
Departments / Selected people; an audience filter on the Broadcast list (choosing
"Departments" is the Department Broadcast view of the plan); command line
`broadcast send --department <id>` and `--to <employee>`, each repeatable. The
notification for a department broadcast names the departments. Nothing changed on
the wire or in the database: the event and the tables have carried all three
audiences since E3, so E3 and E4 builds work together.

**Who may send what**: any enrolled employee, any audience, including a department
they are not in (decision D1). There are no department administrators and no
permission to grant. What every device still checks is what E3 checks: the sender is
an active employee and the recipient list is well formed.

**How the audience becomes a list**: the sending device resolves it once, from its
own copy of the directory, when sending. "Departments": the active employees whose
department is one of those chosen. "Selected people": the people named, each of whom
must be an active employee. The sender is never included. That list is signed into
the broadcast and never changes: someone who joins a department later does not
receive earlier department broadcasts, and someone who has moved department still has
the ones they received. A request that names an unknown department, an unknown or
deactivated person, or that would reach nobody, is refused before anything is stored.

**Verified**: 241 Rust tests, clippy, rustfmt, TypeScript and the frontend build
pass. New: `department_and_selected_broadcasts_reach_exactly_their_audience` (three
real devices over TLS: a department broadcast from someone outside the department
reaches both of its people; an ordinary employee addresses a department that is not
theirs; a broadcast to one's own department does not come back to the sender; a
selected-people broadcast reaches only the person chosen; the people not addressed do
not have the text on their device at all, checked by list, by search and by reading
the conversation; seven kinds of invalid request are refused). The rules for the
department list in the event itself are covered by `creation_rules` from E3.

In the desktop app, against two command-line peers on one PC: the department chips
showed each department with its number of other people, and the one with nobody else
was disabled; the Broadcast button stayed disabled until a department or a person was
chosen; a broadcast to "Android Team" arrived on Bob's peer only and one to Carol
alone on Carol's peer only, each with the right badge (Department, Selected people);
the audience filter showed only the department broadcast; Bob, who is not an
administrator, sent to "QA Testing" from the command line and it arrived on Carol's
peer and not in the administrator's app; an unknown department was refused by name.

**Not verified**: an employee without a department; a department broadcast to more
than two people; a directory change (someone moving department) between two
broadcasts; the notification as Windows displays it; a second computer, macOS and
Ubuntu.

**Known limits**: an employee has one department (as in the directory), so "several
departments" means choosing several chips, not people who belong to several.
Recipients see which departments were addressed and how many people, and anyone in the
broadcast can see the list of recipients in its details. A broadcast is carried only
by its sender and its recipients: if the sender's computer and a recipient's computer
cannot reach each other, it gets there through another recipient or not until they
can. In the test setup the two peers at first knew only the administrator's device,
who was not a recipient, and the broadcast from one to the other waited until they
were pointed at each other; in an office, discovery connects them.

**Try it**: `cargo test -p qtonz-core department_and_selected`;
`qtonz-cli broadcast send "text" --department DEV`; in the app, Broadcast, then
Departments or Selected people.

#### E4b — Department channels — built 2026-11-21

**Built**: `ChannelGrant` and `DirectorySnapshot.channel_grants` (`qtonz-identity`);
event kind 31 `ChannelCreated` and `PROTOCOL_VERSION` 3 (`qtonz-proto`); migration
`0005_channels.sql` and `qtonz-store/src/repo/channels.rs`;
`qtonz-sync/src/channel.rs` with `SyncEngine::create_channel` and
`SyncEngine::directory_changed`; `qtonz-core/src/channels.rs` (`channel_create`,
`channel_can_create`, `admin_set_channel_creator`, and the hook that runs after every
directory is applied); desktop commands `channels_create`, `channels_can_create`,
`admin_set_channel_creator`; `src/components/chat/NewChannelForm.tsx`, a "Channel"
badge, the channel header in the chat pane, and a "Channels" column under
Administration ▸ Employees; command line `channel create | list | send` and
`admin channel-creator <employee> [--revoke]`.

**What a channel is** (decision D4): a conversation of kind `channel` bound to one
department. It has no member events. On every device its members are the active
employees of that department in that device's copy of the signed directory, and the
list is rewritten each time a directory is applied. Moving an employee, or
deactivating one, is therefore all it takes; there is nothing to add or remove in the
channel, and no channel administrators (decision D3: only the author can delete a
message).

**The permission**: the signed directory carries a list of channel grants (employee,
granted at, revoked at). Only an administrator can change it, because only the
organization key signs the directory. Nobody holds a grant by default, administrators
included. A grant is never deleted, only marked revoked. The rule every device
applies to a `ChannelCreated` event is: its author held a grant that was in force at
the time the event states (with ten minutes of tolerance for the clocks of two
computers). Because old grants stay in the directory, that answer is the same for a
device that first sees the channel a year later, after the grant was withdrawn.

**Who receives what**: a device sends channel events only to the devices of current
members, answers a sync offer for a channel only if the asking employee is a member,
and itself accepts channel events only while its own employee is in the department.
When someone leaves, what was still queued for their devices is deleted. When
someone joins, every device that holds the channel tells its connected peers what it
holds, and the newcomer is sent the whole log. A message, edit, reaction or read
marker counts only if its author is a member by the applying device's directory; if
not, it is kept and tried again when the directory changes (the directory that makes
the author a member may simply not have arrived yet).

**Mixed versions**: protocol version 3. As with E3, the reason is the new event
kind. No version 2 build was installed anywhere outside this development machine, so
in practice the step for the office is still one: from the installed Phase 11 build
(version 1, database 3) to this one (version 3, database 5), all computers together.

**Verified**: 249 Rust tests, clippy, rustfmt, TypeScript and the frontend build
pass. New: `members_follow_the_directory` and
`a_grant_covers_the_time_it_was_in_force` (store); `creation_form`,
`channel_members_follow_the_directory` (someone outside the department cannot be
handed the channel; a queued message for someone who then leaves is dropped; a sender
with an old directory still tries and the leaver's device refuses; a newcomer gets
the history; a message of someone who left waits and appears when they return) and
`channel_needs_a_grant_that_was_in_force` (a revoked grant, a self-declared grant,
and a grant revoked after creation but before delivery) in `qtonz-sync`; and
`department_channel_needs_permission_and_follows_the_directory` in `qtonz-core`
(three real devices over TLS, the administrator granting, moving people and revoking
through the real signed-directory path).

In the desktop app, against two command-line peers on one PC: the Channels column
granted the permission to two people; the Channel option then appeared when starting
a conversation; a channel created for "Management" opened with the badge Channel and
"Management · 1 member from the directory"; after Bob was moved into Management his
peer received the channel with the message written before he joined, Carol's peer did
not; Bob's reply appeared in the app under his name; Bob created a channel for a
department he is not in and Carol, who is in it, received it; Carol, without the
permission, was refused with a message saying who can grant it; after Bob was moved
back, the app showed one member, Bob's peer listed the channel as "not a member" and
his attempt to post was refused.

**Not verified**: the permission checkbox being *unticked* in the app (revocation is
covered by the core test); the "You are no longer in this department" state in the
desktop app (seen on the command line only); a deactivated employee and channels;
more than three people; two channels for one department; a second computer, macOS and
Ubuntu; the upgrade of the installed copy.

**Known limits**:
* A channel cannot be renamed, given a new description, or removed.
* A newcomer does not see earlier messages of people who have left the department.
  They are on the newcomer's device, unapplied, and appear if that person returns.
* Leaving does not erase: someone moved out keeps the messages already on their
  computer, can read them, and cannot be made to delete them.
* Membership follows each device's own copy of the directory. For the moments between
  an administrator's change and its arrival everywhere, devices disagree. A message
  sent in that window by someone just moved out may be shown on devices that had not
  yet heard, and stays shown there; one sent to someone just moved out is refused by
  that person's device if it has heard, accepted if it has not.
* The creation time in the permission rule is the creator's own clock. Someone whose
  permission was withdrawn and who runs a modified program could date a channel back
  to before the withdrawal. The standard program does not do this.
* The creator of a channel for a department they are not in sees it listed as "not a
  member" on the device that created it, with no messages.
* Read markers and reactions go to every member, as in a group.

**Try it**: `cargo test -p qtonz-sync channel`, `cargo test -p qtonz-core department_channel`;
in the app, Administration ▸ Employees ▸ Channels, then the pencil button ▸ Channel.

#### E5 — Files in broadcasts — built 2026-11-21

**Built**: `SendBroadcastRequest.files` and `BroadcastView.attachments`;
`AppCore::import_attachment` (the hashing, copying, type detection and preview that
`send_file` already did, now shared) and the file handling in
`AppCore::broadcast_send`; the allowed-types rule in `qtonz-sync/src/broadcast.rs`;
a **Files** button and file chips in `BroadcastComposer.tsx`; the files of a broadcast
on its card in `BroadcastsView.tsx`, each drawn by the existing `AttachmentView` (so
state, progress, cancel, open and show-in-folder are the same as in a conversation),
with **Download all**; command line `broadcast send --file <path>` (repeatable) and
the files listed by `broadcast status`. Nothing changed on the wire or in the
database: the broadcast event has carried an attachment list since E3 and the files
are ordinary rows of `attachments`.

**How it works**: as for any message, only the description of each file travels with
the broadcast (SHA-256, name, size, type, and a small preview for pictures). A
recipient fetches the bytes over the file port, TLS with pinned keys, from the
sender's device or from any connected recipient that already has them, and the result
counts as received only if it hashes to what the signed broadcast says. Small
pictures are fetched without asking, as in conversations; everything else on request.
The file server gives a file only to a device whose employee is a member of the
conversation the file belongs to, which for a broadcast is the sender and the
recipients. Deleting the broadcast ends access to its files.

**Allowed types**: any file except programs and scripts. The sending device refuses
one by its name (`.exe`, `.bat`, `.ps1`, `.msi`, `.js`, `.jar` and the rest of the
list in `qtonz-files/src/safe.rs`) and by what its content is (a program renamed to
`notes.txt` is recognized), before copying anything. Every receiving device refuses a
broadcast whose attachment list names a program or script by name or stated type.
In a conversation such files can still be sent and are never opened from the app;
in a broadcast they are not accepted at all, because one message would put them in
front of many people at once. At most ten files per broadcast, the same limit as for
a message; the same content named twice counts once; there is no size limit. A
broadcast may consist of files only.

**Verified**: 250 Rust tests, clippy, rustfmt, TypeScript and the frontend build
pass. New: `broadcast_files_reach_recipients_only_and_are_verified` (three real
devices over TLS: four files to one person, the picture arriving by itself with its
preview, the other three requested at once and compared byte for byte; the employee
who was not addressed refused by both the sender's and the recipient's file server
although she knew both ids; a program, a program renamed to `.txt`, a script, eleven
files, a missing file and an empty broadcast all refused; a files-only broadcast to
everyone; the sender's copy damaged on disk and the third device getting a correct
copy from the second; access ended by deleting the broadcast). `creation_rules` was
extended with the attachment rules every receiver applies.

In the desktop app, against a command-line peer on one PC: a broadcast with four
files (88 KB, 176 KB, a picture, and 60 MB of random bytes) arrived with the picture
already fetched and "Download all 3" for the rest; one click fetched them; the 60 MB
file on the app's side had the same SHA-256 as the original. A `.bat` file was
refused by name from the command line and through the app's own send command. A
broadcast with two files sent through the app's send command showed both on its card.

**Not verified**: the **Files** button's file-picker dialog and the file chips (a
native dialog cannot be driven by the test script; the send command behind it was
called directly); progress while a transfer is running (on one PC 60 MB arrives
between two looks at the screen); a transfer across a real network, a cancelled or
interrupted transfer, and four *large* files at once; a second computer, macOS and
Ubuntu.

**Known limits**: files cannot be dropped onto the Broadcast screen, only picked. A
file is available while the sender's computer, or that of a recipient who fetched it,
is on. Recipients who have not fetched a file before the broadcast is deleted cannot
fetch it afterwards; copies already fetched stay on their owners' computers. The
"programs and scripts" rule on the receiving side goes by the name and type the
sender states; a modified sending program could mislabel a file, which is why nothing
is ever opened automatically and why each device re-examines the content after
download and marks a disguised program.

**Try it**: `cargo test -p qtonz-core broadcast_files`;
`qtonz-cli broadcast send "text" --file a.pdf --file b.png --wait 60`; in the app,
Broadcast ▸ Files.

#### E6 — Reaction notifications — built 2026-11-22

**Built**: migration `0006_reaction_notifications.sql` (three columns and a unique
key on the `notifications` table that has existed, unused, since migration 0001) and
`qtonz-store/src/repo/notifications.rs`; the recording step in
`qtonz-sync/src/apply.rs`; `qtonz-core/src/notifications.rs` (`notifications`,
`notifications_unread`, `notifications_mark_read`, `reaction_toast`); the event
`CoreEvent::NotificationsChanged`; the preference `ui.reaction_notifications` and a
use for `ui.notification_sound`, which existed and did nothing; desktop commands
`notifications_list`, `notifications_unread`, `notifications_mark_read`; a bell with
a count in the side bar, `src/views/NotificationsView.tsx` and
`src/stores/notifications.ts`; 🔥 and 😢 among the quick reactions (six are offered
on a message, eight on a broadcast); command line `react` and `notifications`.
Nothing changed on the wire: a notification is this device's own record and is never
sent.

**When a notification is made**: when the sync engine applies a reaction to a message
that this device's employee wrote, from somebody else, and the reaction takes effect.
Not for one's own reaction, not on a deleted message, not for a reaction that had
already been taken back when it arrived. Messages in conversations, groups, channels
and broadcasts are all covered, because a broadcast's text is a message too.

**Once per reaction**: the record carries a key made of message, person and emoji,
and the database refuses a second one. So the same event received twice (a lost
acknowledgement), a conversation view rebuilt from the log, and a reaction taken back
and given again all leave exactly one notification, and one that has been read stays
read. A reaction given and taken back before this device applied either tells nobody.
A reaction that arrives more than thirty days after it was made (a device that was
away, a restore from an old backup) is recorded as already read.

**What the employee sees**: the bell shows the number unread. The Notifications
screen lists who reacted with what, the beginning of the message as it reads now, the
source badge and where it is; a click opens the conversation at that message (or the
Broadcast screen) and marks it read; "Mark all as read". While the window is not in
front, a desktop notification: "Bob Shah reacted 🔥 to your message", "… to your
message in Android Development", "… to your broadcast".

**Preferences** (this device): "Tell me when someone reacts to my message" and "Play
a sound for a reaction". With the first one off the bell shows no count, nothing pops
up and no sound plays, and the reactions are still listed in the history. Do not
disturb and a muted conversation suppress the pop-up and the sound whatever the
preferences say. The sound is two short notes generated by the application; no sound
file is shipped.

**Verified**: 256 Rust tests, clippy, rustfmt, TypeScript and the frontend build
pass. New: `a_reaction_notifies_once_and_read_state_is_kept` (store);
`a_reaction_notifies_the_author_of_the_message_exactly_once` (in a group of three:
only the author is told, not the third person; the same event again; one's own
reaction; another emoji and another person; taken back and given again; the view
rebuilt from the log; a reaction that lost against a removal; a deleted message) and
`an_old_reaction_arriving_now_is_history_not_news` (sync);
`reaction_notifications_history_preferences_and_toast` (two real devices over TLS:
the content of the record and of the desktop notification, exactly one UI event per
reaction, Do not disturb, mute, the preference off and on, the sound flag, reading
one and all, a reaction to a broadcast, a message deleted afterwards, a restart).

In the desktop app, against a command-line peer on one PC: the peer reacted to a
direct message and to a broadcast; the bell went to 2; the screen listed both with
the badges Direct and Everyone and the quoted text; clicking the first opened the
conversation with Bob and the bell went to 1; clicking the second opened the
Broadcast screen and the count went away; with the preference switched off a further
reaction was listed as unread while the bell showed no count, and switching it on
again showed 1.

**Not verified**: the desktop notification as Windows displays it and the sound as it
is heard (the text of the first and the decision to play the second are tested; I
cannot see a toast or hear a speaker); reactions in a group or channel in the app
(covered by the engine test); two devices of the same employee; macOS, Ubuntu, a
second computer. In the first scripted run, the click on the direct-message
notification ended on the Active Employees page instead of the conversation; three
further runs of the same script, including one that traced every address change, went
to the conversation each time and I could not reproduce or explain the first. It is
recorded here rather than dismissed.

**Known limits**: only reactions notify; mentions and new messages keep their
existing desktop notification and are not in this history. Read state is per device:
with two computers, reading on one does not clear the other. The history keeps the
newest 300 and has no delete. The notification of a reaction that is later taken back
stays in the history. Clicking a notification whose conversation is no longer on the
computer marks it read and goes nowhere.

**Try it**: `cargo test -p qtonz-sync reaction`, `cargo test -p qtonz-core reaction_notifications`;
in the app, have a colleague react to your message and look at the bell.

#### E7 — Emoji picker — built 2026-11-22

**Built**: `src/components/chat/EmojiPicker.tsx` rewritten (same name and same two
properties, so every place that used the small picker now has the full one: the
message composer, reactions on a message, the broadcast composer) and a "More
reactions" button on broadcast cards; `src/lib/emoji.ts` (search, skin tones,
recently used; no React, no DOM) with `src/lib/emoji.test.ts`;
`scripts/gen-emoji-font-css.mjs` and the generated `src/emoji-font.css`; the emoji
font placed first in the application's font stack (`src/index.css`); the two licence
texts in `public/licenses/`. New packages, both pinned to an exact version:
`@emoji-mart/data` 1.2.1 (MIT; only its Unicode 15 list is used, 1,870 emoji) and
`@fontsource/noto-color-emoji` 5.3.2 (SIL Open Font License 1.1). Nothing changed in
the engine, on the wire or in the database.

**The picker**: eight categories with a tab each, "Recently used" in front once
something has been picked (24 remembered); search over names and keywords, every
word must match, the emoji called exactly that first, Enter picks the first result;
six skin-tone swatches, the choice remembered; the name of the emoji under the
pointer. Recently used and the tone are kept in the WebView's local storage on this
computer. The list of emoji is loaded the first time a picker opens, not at start.

**What is stored**: the plain Unicode text of the emoji and nothing else. Ids,
categories and tone numbers stay inside the picker. A thumbs-up with a medium tone is
the two code points U+1F44D U+1F3FD in the message, in the search index and in the
reaction table.

**Same artwork everywhere, as far as it goes**: Google's Noto Color Emoji is shipped
inside the application (one file, 5.8 MB) and used for every emoji in every text, not
only in the picker. Two things were found on the way and are worth knowing:

* The package also offers the font split into small subsets (4 MB in all). Those
  contain only the OpenType-SVG colour format, which the WebView on Windows does not
  draw: with them every emoji in the application was **blank**. The single file
  carries both COLRv1 (drawn by Chromium, so by WebView2 on Windows) and OpenType-SVG
  (the format WebKit draws), so that file is used. The generator script refuses to
  run if the file is missing and records why the subsets are not used.
* The font also contains the plain digits and the signs # * © ®, because keycap
  emoji start with them. Put first in the font stack as it is, it would draw every
  digit in the application. Its character range is therefore cut so that those
  always come from the text font. The price: the twelve keycap emoji (1️⃣, #️⃣ …)
  are drawn by the operating system's own emoji font, not by Noto.

On Windows this was measured, not assumed: drawn on a canvas with the bundled font,
a face and the flag of India come out coloured; the same flag with Windows' own emoji
font comes out as two grey letters (Windows has no flag emoji at all, so flags are a
visible gain); a digit is not touched by the emoji font; a heart in running text is
coloured.

**Verified**: 257 Rust tests, 7 frontend tests (`npm test`, Node's own test runner,
no new test framework), clippy, rustfmt, TypeScript (application and tests) and the
frontend build pass. New: `emoji_sequences_round_trip_as_plain_unicode` in
`qtonz-sync` (a toned thumbs-up, the flag of India, a four-person family joined with
zero-width joiners, a heart with its variation selector, the flag of England as a tag
sequence, a keycap and a toned technologist: in a message they arrive byte for byte
and the words around them are still found by search; as reactions they are stored,
notified and taken back by the same code points; the longest emoji in use fits the
16-code-point limit on a reaction and 17 characters of text do not). The frontend
tests check, for all 1,870 emoji and every skin-tone form, that the text handed out
is exactly the code points the data names and fits the reaction limit; skin tones
including a tone inside a joined sequence; flags; search ranking; recently used; and
that damaged stored preferences fall back to defaults.

In the desktop app on this PC: the picker opened from the message composer with all
eight categories and 1,870 emoji; the medium tone changed the thumbs-up to U+1F44D
U+1F3FD and that is what landed in the composer; "india" found the flag first;
"zzzz" found nothing; the tone and the recently used list were stored and "Recently
used" appeared on reopening; the Flags tab showed real flags; the picker for a
reaction on a message opened fully inside the window and a rocket picked there
appeared as a reaction; on a broadcast, searching "india" and pressing Enter added
the flag as a reaction and closed the picker; Escape closed an open picker.

**Not verified**: macOS and Ubuntu. Whether their WebViews (WebKit) draw this font is
the open question of this module: the file contains the format WebKit is documented
to draw, but I could not run either system. If one of them does not draw it, emoji
there would be blank, as they were on Windows with the wrong file, and the fix would
be to leave the font out of the stack on that platform (one line). **This must be
looked at on a Mac and on Ubuntu before those builds are given to anyone.** Also not
verified: keyboard-only use of the grid (Tab reaches every emoji, there is no arrow-key
movement); a screen reader; emoji newer than Unicode 15.

**Known limits**: keycap emoji use the system's artwork (above). The picker has no
arrow-key navigation. An emoji typed with the operating system's own emoji panel is
drawn with the same font, but is not added to "Recently used". Recently used and the
skin tone are per computer. The data set is Unicode 15; newer emoji received from
elsewhere are drawn if the font has them and are simply not offered in the picker.
The application is 5.8 MB larger.

**Try it**: `npm test`, `cargo test -p qtonz-sync emoji`; in the app, the smiley in
any composer, or "More reactions" on a message or a broadcast.

#### E8 — Deletion — built 2026-11-22

**Built**: migration `0007_deletions.sql` and `qtonz-store/src/repo/deletions.rs`
(`hidden_messages`, `message_deletions`, `deletion_targets`); the recording of a
deletion in `qtonz-sync/src/apply.rs` and of its confirmations in `engine.rs`;
`qtonz-core/src/deletion.rs` (`delete_message_for_me`, `deletion_status`,
`purge_deleted_files`); desktop commands `messages_delete_for_me` and
`messages_deletion_status`; a delete dialog with both choices in the chat pane,
`src/components/chat/DeletionProgress.tsx` on the tombstone of a message or broadcast
this computer deleted, "Remove for me" on broadcasts; command line `delete` (with
`--for-me`) and `deletion-status`. Nothing changed on the wire: deleting for everyone
is the `MessageDeleted` event of Phase 7, deleting for me sends nothing.

**Delete for me**: the message is hidden on this device: in the conversation, in
search, in starred messages, in the unread count and in the preview of the
conversation list; a broadcast leaves the Broadcast list. Nothing is sent and nothing
is removed from the event log, so every other device, including the same employee's
other computer, is unaffected. It cannot be undone from the application.

**Delete for everyone**: unchanged in who may do it: the author of the message, or in
a group one of its administrators. Every device decides that for itself when it
applies the event, and an event from anyone else is refused. No administrator of the
organization can delete in conversations they do not administer (decision D3). The
message stays as a line "This message was deleted": nothing disappears from the
history, only its content does.

**Files go with the message**: when a device applies a deletion for everyone it
removes the message's files from its attachment store, unless another message that
is not deleted names the same file. This also runs at start, for files that could not
be removed at the time. Before this module the files were no longer served but stayed
on disk.

**What the sender is told, and no more**: the device that issues a deletion writes
down every device it is queued for. A device counts as confirmed when it acknowledges
the deletion event, or when a sync offer from it shows that it holds the sender's
events up to and including the deletion. The message then reads "Removed on 1 of 2
other devices", and a click lists each device: "removed", "not confirmed yet", or
"not reachable, not confirmed". Only when every device has confirmed does it say
"Removed on all 2 other devices". On every other device the tombstone makes no claim
about anyone else. A revoked device is taken off the list, since it will never
confirm.

**Verified**: 266 Rust tests and 7 frontend tests, clippy, rustfmt, TypeScript and
the frontend build pass. New: `targets_confirm_once_and_status_lists_them` (store);
`deletion_for_everyone_reports_only_confirmed_devices` (an unauthorized deletion is
refused and leaves no trace; 0 of 2, then 1 of 2 after an acknowledgement; a received
deletion whose acknowledgement was lost is *not* counted until the frontier shows it;
a group administrator's deletion is recorded as that; a revoked device leaves the
count), `deletion_reaches_a_device_that_was_off_and_beats_a_concurrent_edit` (an edit
and a deletion made at the same moment, delivered in both orders: every device ends
deleted and identical) and `delete_for_me_stays_on_this_device` (nothing written to
the log, nothing queued, the sender unaffected, a later edit still not shown) in
`qtonz-sync`; `deletion_for_me_for_everyone_files_and_status` in `qtonz-core` (three
real devices over TLS: the file is gone from the sender's and the recipient's disk;
the device that was off is listed as not confirmed and, after it returns, confirmed).

In the desktop app, against two command-line peers on one PC: the dialog offered both
choices on my own message and only "Delete for me" on somebody else's in a group I do
not administer; after "Delete for everyone" with one peer off, the tombstone read
"Removed on 1 of 2 other devices" and listed Bob's laptop as removed and Carol's PC
as not reachable; the running peer showed the message as deleted; after the second
peer was started the line became "Removed on all 2 other devices"; "Delete for me" on
Bob's message removed it from the app while Bob's peer still had it, and the
conversation list's preview moved to the previous message.

**Found on the way**: my first wording for a device that is off was "still has it".
That is a claim about another computer which the sender cannot support (in the app
check the device had never received the message at all). It now says "not reachable,
not confirmed".

**Not verified**: "Remove for me" and the deletion status on a broadcast in the app
(same code path as messages, covered by the tests of both); file removal in the app
(covered by the core test); a file that is open in another program when its message
is deleted (the removal is retried at the next deletion and at the next start, which
I did not exercise); two devices of one employee; macOS, Ubuntu, a second computer.

**Known limits**: "Delete for me" cannot be undone, and applies to one device.
A deleted message leaves a tombstone, which itself cannot be removed for me from the
app. The status exists only on the device that issued the deletion; the same
employee's other device shows the tombstone without it. A device that was off is
"not confirmed" until it reconnects *to the device that issued the deletion* or its
frontier reaches it. Copies a recipient saved outside the application, and
screenshots, cannot be recalled; the dialog says so. There is still no moderation.

**Try it**: `cargo test -p qtonz-sync delet`, `cargo test -p qtonz-core deletion_for_me`;
in the app, the bin on any message.

#### E9 — Startup screen — built 2026-11-22

**Built**: `qtonz-core/src/startup.rs` (the nine steps, their states, the reporter,
the two time-boxed steps) and `AppCore::start_with`; in the desktop shell
`StartupState`, the event `startup://progress` and the commands `startup_status` and
`startup_quit` (`src-tauri/src/startup.rs`, `commands/session.rs`), and a reworked
`setup` in `src-tauri/src/lib.rs`; `src/views/StartupScreen.tsx`, a gate in
`src/App.tsx` that mounts the application only when the core is running, and an
offline banner. `AppCore::start` is unchanged for the command line and the tests: it
reports to nobody and waits for nobody.

**What changed in how the application starts**: before, the whole engine was started
before any window existed, so a slow or failing start showed nothing at all. Now the
window is shown first and the engine starts behind it, on a background task. A start
at sign-in still stays in the tray; the engine starts just the same.

**The steps are real**: each line on the screen is reported by the code that does
the work, with what happened: "Opened, schema version 7", "1 of 4 usable: Ethernet
192.168.70.53", "2 other devices in the directory", "messages on TCP 37021 ·
discovery on UDP 37020". Nothing is timed or simulated. The only presentation choice
is that the screen stays for at least 0.7 s so that it can be read.

**Order**: the nine steps of the requirement, with two carried out the other way
round: the trusted devices are loaded *before* the listeners and UDP discovery start,
because a device that announces itself has to be checked against that list from the
first packet. The screen shows the order in which things really happen.

**Never waiting for what may not come**: "Establish available peer connections" waits
at most 3 s for a first connection and "Synchronize pending messages" at most 2 s for
the queue; both then report how things stand ("None of 2 devices reachable right now;
this keeps trying in the background") and the main screen opens. With no network, no
enrollment, or nobody else in the directory they do not wait at all.

**Offline**: with no usable network interface the interface step shows a warning, the
connection step is skipped, the main screen opens with the conversations stored on
the computer, and a banner says "Offline: no network connection…" for as long as that
is the case. Messages written offline are queued as always.

**If it cannot start**: the step that failed is marked with the reason, the rest stay
untouched, and the screen offers to close the application. Before this module a
failed start meant no window and no message.

**Branding** (added at the owner's request during this module): the application icon
is the Qtonz mark in white on the company navy (`#151F38`), generated at every size
from `assets/brand/app-icon-1024.png` with `npx tauri icon`; the startup screen shows
the Qtonz logo (`src/assets/qtonz-logo.png`) on the same navy, in both themes. The
two files as supplied are kept in `assets/brand/`. The mark was supplied in white on a
transparent background at 127 x 145 pixels; as an icon that would be invisible on a
light taskbar and too coarse for the large sizes, so it was placed on the navy, and
its shape was taken from the larger logo picture, which contains the same mark (the
two differ in 2% of pixels, at the edges).

**Verified**: 273 Rust tests and 7 frontend tests, clippy, rustfmt, TypeScript and
the frontend build pass. New in `qtonz-core`:
`startup_reports_every_step_in_order_and_does_not_wait_when_there_is_nobody` (each of
the eight core steps begins once, ends once and ends before the next begins; a start
allowed to wait 40 s takes under 5 s when there is nobody),
`startup_without_a_network_still_opens_stored_conversations` (no usable interface:
warning, no waiting, the stored conversation with both messages, search, and a new
message accepted and queued), `startup_gives_absent_peers_a_bounded_time` (peers off:
not less than the time allowed and not much more; peer on: reported as connected) and
`startup_failure_names_the_step` (a directory where the database should be).

In the desktop program on this PC, started directly with the page already compiled:
the startup screen was on screen 0.4 s after launch with six steps done and the
connection step running; with both peers off the main screen opened after 3.7 s with
the connection step marked as a warning; with one peer on, after 2.9 s with "1 of 2
devices connected"; with no usable interface (the test configuration allowed none),
after 1.0 s with the warning, the offline banner and all four stored conversations;
with a directory in place of the database, the database step was marked failed with
the reason and the Close button ended the program. The icon embedded in the rebuilt
program is the new one.

**A trap found while checking**: under `tauri dev` the first page after every start
is compiled on demand by the development server, which takes about four seconds, so
there the startup screen appears only when the engine is already ready. It looked
like the engine blocking the window; a plain reload (0.1 s to the screen) and a start
against a warm server (0.4 s) showed that it is not. In an installed build the page
is read from disk and the screen is immediate; that was not measured on an installed
build, because none was made.

**Not verified**: an installed (release) build, including the icon in the installer,
the Start menu, the taskbar and the tray; a start at sign-in with `--minimized`; the
real loss of the network cable (the offline case was produced by a configuration that
allows no interface, which exercises the same code path but not the operating
system); the network coming back while the banner is shown; the light theme of the
main application behind the navy startup screen; macOS and Ubuntu.

**Known limits**: the startup screen is always dark navy, also for someone who uses
the light theme. A failed start can only be closed, not retried, from the screen.
Windows keeps its own cache of icons: after installing the new build the old icon may
still be shown on existing shortcuts until that cache refreshes. The side bar of the
main screen still shows the earlier "Q" tile, which was not part of the request.

**Try it**: `cargo test -p qtonz-core startup_`; start the application.

### After E9

All nine enhancement modules are built and none is committed. What stands between
this tree and the office:

1. The owner's installed copy is the Phase 11 build: protocol version 1, database
   version 3. This tree is protocol version 3, database version 7. Every computer is
   updated together; a data folder opened by the new build cannot be opened by the
   old one again.
2. Nothing has been run on a second computer, on macOS or on Ubuntu. On those two the
   bundled emoji font must be looked at before a build is handed out (module E7).
3. No installer has been built from this tree.

### Decisions originally asked (kept for the record)

Each had a default.

| | Question | Default |
|---|---|---|
| D1 | Who may send which broadcast? | Organization administrators: any audience. Department administrators: their own departments. Chosen-people broadcasts: administrators and department administrators only. Ordinary employees cannot broadcast. |
| D2 | May recipients reply to a broadcast? | No. They can react and it shows as read; a reply goes to the sender as a direct message. |
| D3 | How far does administrator moderation reach? | Only conversations the administrator is a member of, and all broadcasts. An administrator still cannot see or remove messages in other people's conversations. (Alternative: a "Report" button that sends the reported message to administrators, who can then remove it everywhere. That changes the privacy statement in the guides.) |
| D4 | "Department Channel" appears in the list of sources but nowhere else. Build department channels (a standing group whose members follow the directory)? | No; the badge type is reserved, the feature is not built. |
| D5 | Profile images | Each employee sets their own, stored small (256 px), shared between devices as a signed record. |

### Risks and limits, stated now

* **Emoji artwork.** Windows, macOS and Ubuntu each draw emoji in their own style.
  Making them identical means bundling Google's Noto emoji artwork (open licence)
  either as a colour font or as images. Colour-font support differs between the three
  web engines the application uses, and I can only check Windows here. The module will
  start by testing both approaches; if neither is reliable on an engine, that platform
  falls back to its own emoji and I will say so.
* **"Deleted" is a claim about other people's computers.** The application will say
  how many of the devices have confirmed the deletion and never more. A device that is
  off keeps the message until it returns; a file someone already saved elsewhere, or a
  screenshot, cannot be recalled.
* **Testing.** Scenario 1 (100+ peers) and "all three operating systems" cannot be
  done on this one Windows PC. Each module will state exactly what was run. macOS and
  Ubuntu still have no build (that needs a GitHub repository or WSL, as discussed).
* **Size.** This is roughly as much work as original phases 7 to 10 together.
