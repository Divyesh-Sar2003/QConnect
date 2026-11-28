# QTONZ CONNECT — User panel, admin security and profile: assessment and plan

Status: **design approved; modules are being built in order (see "Progress"). On 2026-11-28 the owner approved all remaining modules at once.**
Date: 2026-11-27. Base: commit `84bb96c` (protocol 3, database schema 7).

The request has ten sections. The text received stops in the middle of section 10
("Designation, if assigned"); anything after that has not been seen.

The rules of the earlier rounds still apply: design first, one module at a time,
approval between modules, no mock data, no central server, existing features and
message history preserved.

## 1. What the code does today

| # | Request | Today | Gap |
|---|---------|-------|-----|
| 1 | Network Settings behind an administrator password | Open to everyone. `config_get` / `config_update` and all `network_*`, `discovery_*`, `diag_*` commands have no check. | Everything. There is no administrator password at all: an administrator is "the device that holds the organization key". |
| 2 | Network Devices for administrators only | In the navigation rail for everyone. `devices_list`, `peers_connected`, `connections_recent`, `diagnostics_export` are unguarded. Active Employees also returns each device's name, platform and fingerprint. | Everything. |
| 3 | Right-click menu: Back and Refresh only | The WebView's default menu appears. | Everything. |
| 4 | Edit own messages | **Already built** (event kind 2 `MessageEdited`): author only, newest edit wins by (lamport, time, id), an "edited" mark, an edit window from the signed policy (60 minutes by default), works in direct chats, groups and channels. | The editor is the composer, not inline. No edit history is kept. Broadcasts cannot be edited. Label reads "edited", not "(Edited)". |
| 5 | Automatic employee ID `QPL001…` | The joining employee types the ID (`JoinRequest.employee_id`); so does the organization's creator. Nothing prevents two people asking for the same ID except the administrator noticing. | Everything. |
| 6 | Employee ID visible to administrators only | Shown in Profile, Active Employees, chat details, member lists, the broadcast recipient picker. | Remove from every non-admin screen. |
| 7 | Installation details in Profile | "About this installation" shows version, protocol, OS family, hostname, folders. | OS version, build number, installation type and date, first-run date, last update, status. |
| 8 | Device identity and fingerprint | **The identity already exists and already meets the requirements**: an Ed25519 key generated on first run, kept in the OS keychain (Windows Credential Manager / macOS Keychain / Secret Service), device id = SHA-256 of the public key, fingerprint derived from it. It does not depend on IP, name or hardware serials. The fingerprint is shown in Profile, but not the registration, authorization and connection status. | A proper section; no new identity mechanism. |
| 9 | Employee edits their display name | The name is inside the device authorization and the directory, both signed by the organization key. An employee cannot change it. | A new signed "name change" record. |
| 10 | Profile layout | One flat page. | Re-arrange into sections. |

## 2. Design

### 2.1 Administrator password and the settings lock (sections 1 and 2)

**Where the password lives.** There is no server to ask, and an employee's computer
does not hold the organization key. So:

- The administrator sets a **settings password** in Administration.
- Only its **Argon2id** hash (PHC string, random salt; crate `argon2` 0.5, already a
  dependency) is put in the organization-signed policy document, which every device
  already receives and verifies. The password itself is never stored or sent.
- A device verifies an entered password locally against that hash.

**Session.** A successful check opens an *administrator session* held only in memory
by the Rust core: never written to disk, gone when the application closes.
It expires after N minutes without an administrator action (N comes from the policy,
default 5, range 1–60). Every guarded call renews it; the page also locks itself when
the timer ends and asks again.

**Wrong passwords.** Five failures, then a wait that doubles (30 s, 60 s, … up to
15 min). Every failure and every unlock is written to the audit log.

**Enforced in Rust, not in the page.** These commands refuse without a live session:

- `config_update` when any network field differs from the stored one (theme,
  notifications and startup toggles stay free);
- `network_list_interfaces`, `network_refresh_interfaces`, `platform_firewall_guidance`;
- `devices_list`, `devices_forget`, `discovery_refresh`, `discovery_stats`;
- `diag_loopback`, `diag_broadcast`, `diag_ports`, `peers_test`;
- `peers_connected`, `peers_disconnect`, `connections_recent`, `diagnostics_export`.

`config_get` returns the network part only inside a session; otherwise only the
personal preferences. `network_status` is cut down for ordinary users to
"connected / not connected" and a count, with no addresses. Active Employees keeps
presence and last-seen but no longer returns device names, platforms or fingerprints
outside a session.

**Screens.** Network Settings stays in the rail; clicking it opens the password
dialog. Network Devices leaves the rail for employees and appears only on an
administrator device or while a session is open. Both screens show a "Lock now"
button and the time left.

**Limits, stated plainly.**

- The hash is present on every computer. Someone who copies the data folder can try
  guesses offline. Argon2id makes each guess slow; the password must be at least
  10 characters. A stronger scheme would need the administrator's computer to be
  reachable every time, which defeats the purpose on a broken network.
- An employee with Windows administrator rights can still edit the configuration
  file on disk by hand. The application cannot prevent that. The existing signed
  policy already overrides ports, broadcast addresses and seed peers on every
  device, and that remains the real control.
- If no password has been set yet, employee devices refuse (locked), and the
  administrator device shows a prompt to set one.

### 2.2 Right-click menu (section 3)

One listener on the whole window cancels the WebView menu and shows our own with
two entries:

- **Back** — previous screen of the application's own history; disabled when there is none.
- **Refresh** — reloads the data of the current screen from the Rust core (the same
  calls the screen makes when opened). The page itself is not reloaded, so a
  half-typed message, an open editor or an unsaved form stays.

It applies everywhere, including text boxes and images. The keyboard menu key and
Shift+F10 open the same menu. Left clicks, typing, Ctrl+C / Ctrl+V and the other
shortcuts are untouched. Developer tools are not included in release builds
already; this is checked in the installer build.

### 2.3 Message editing (section 4)

Kept: the existing event, the author-only rule, the conflict rule and the edit window.

Added:

- **Inline editor** in the message bubble (Enter saves, Esc cancels) in place of
  loading the text into the composer.
- **"(Edited)"** after the text, with the edit time on hover.
- **Edit history**: a new table records every applied revision (text, time,
  revision number), and the original text. Any participant can open "View edit
  history" on an edited message. The revision number is the count of edits applied
  in conflict order, so every device shows the same number.
- **Broadcasts**: the sender can edit the text of a broadcast; recipients get the
  new text and the "(Edited)" mark. Attached files cannot be changed.
- An edit that loses the conflict is still kept in the history, never applied over
  a newer one.

A device that is offline shows the old text until it reconnects; the sender's
delivery view already shows who has received what.

### 2.4 Automatic employee IDs (section 5)

**Registration authority = one administrator device.** Every new employee already
needs an administrator's approval, and the administrator's device signs the
directory. The ID is allocated in that same step:

- The joining form no longer has an ID field; the enrollment request carries none.
- On approval the authority takes the next number from a counter stored **inside
  the signed directory** (`next_employee_seq`), writes the employee record with a
  unique registration record (id, time, approving device) and the incremented
  counter into one new signed directory version. The ID reaches the employee inside
  their signed authorization.
- Format `QPL001`, `QPL002`, … three digits minimum; after `QPL999` comes `QPL1000`.
  Numbers are never reused, including those of deactivated employees.
- Two requests at the same moment are approved one after the other under a lock on
  the authority device.

**More than one administrator device.** The organization key can be imported on a
second computer. Two devices allocating independently could both hand out the same
number, so the directory names **one** device as the registration authority (the
organization's creator at first). Other administrator devices can do everything
else, including approving a *further device of an existing employee*, but cannot
create a new employee. The authority can be moved to another administrator device
by a signed directory change.

**If the authority is not reachable**, a new employee's request waits and says so.
No ID is produced anywhere else.

**Conflict detection.** Every device refuses a directory in which an employee ID is
attached to a different registration record than before, and raises an audit entry
shown to administrators.

**Second device of the same person.** Without a typed ID, the administrator chooses
at approval: "New employee" or "Another device of …". Pre-authorization tokens keep
working and already name the employee.

**Employees who already have an ID** (`QT-0001` style): none will remain, because
the organization is created afresh (decision D1). The creator is `QPL001`.

### 2.5 Employee ID visibility (section 6)

Removed from Profile, Active Employees, chat headers, member lists, pickers, the
broadcast screens and notification text. Kept in Administration (employees,
registrations, devices, audit).

Stated plainly: the ID remains the technical key inside every signed message, so it
is still present in the data the screens work with. It is never displayed outside
Administration, and release builds have no developer tools.

Since names become the only thing employees see, two active employees with the same
display name get their department shown beside the name.

### 2.6 Profile: installation details (section 7)

| Field | Source |
|-------|--------|
| Application name, version | build metadata |
| Build number | git commit and build date embedded at compile time |
| Operating system and version | read from the OS at run time |
| Installation type | Windows: NSIS or MSI (from the uninstall registry entry), else "not installed (portable / development)"; Linux: deb, rpm or AppImage; macOS: application bundle |
| Installation date | Windows: the installer's registry entry. macOS / Linux: shown only when the package manager reports it, otherwise "not available" |
| First run on this computer | recorded by the application on its first start (from now on; for existing installations the creation time of the database, labelled as such) |
| Last update | recorded when the application first starts with a new version |
| Application directory | folder of the executable |
| Status | engine running / offline, enrolled or not, number of connected devices |

All read-only. Installation date and first-run date are separate rows.

### 2.7 Profile: device identity (section 8)

Read-only: fingerprint, device id, device name, operating system, registration
status (not enrolled / waiting / enrolled), authorization status (active / revoked /
expired, serial, issue date), connection status, and where the key is protected
(OS keychain or file). Approval and revocation stay in Administration.

The device name becomes read-only here (section 9 says only the display name is
editable); an administrator can still change it inside the settings lock.

### 2.8 Display name change (section 9)

A new signed record, **name change**: employee ID, new name, revision number, time,
signed by one of that employee's authorized devices.

- Sent to connected devices over the authenticated channel and passed on like the
  other organization documents, so offline devices get it when they reconnect.
- A device accepts it only if the signing device holds a valid, unrevoked
  authorization for that same employee. The highest revision wins.
- The accepted name is used wherever a name is drawn: directory, chat headers,
  groups, notifications, broadcast sender. Messages store the sender's ID, so old
  messages show the new name too.
- The administrator's device folds the new name into the next signed directory, so
  devices that join later get it.
- Validation: 2–60 characters, no control characters, trimmed; refused if another
  active employee already has that name (compared without case). One change per
  10 minutes.
- Audit: every change (old name, new name, time, device) is kept on every device
  and shown in Administration.

Employee ID, fingerprint, device identity, department, designation and
administrator rights cannot be changed this way: the record has no such fields.

### 2.9 Profile layout (section 10)

A. Personal information — avatar (initials), display name with Edit, department,
designation. B. Device identity. C. Installation details. D. Preferences
(appearance, notifications, startup). E. Updates (where the build supports them).
To be adjusted when the rest of section 10 is received.

## 3. Database and protocol

As built (the plan had a second protocol step for F7; both changes ship together,
so there is one):

| Module | Migration | Wire |
|--------|-----------|------|
| F1 | none | none |
| F2 | none | two new optional policy fields (older policies still decode) |
| F3 | none | none |
| F4 | 0008 `message_revisions` | none (existing edit event) |
| F5 | 0009 `employee_registrations` | enrollment request sent with an empty ID, which the administrator's device ignores in any case; directory gains counter, authority and registration records. **Protocol 4** |
| F6 | 0010 `app_versions` | none |
| F7 | 0011 `name_changes`, `name_change_history` | new frame `NameChanges` (0x52) carrying records signed by employees' devices; employee record gains `name_revision`. Part of protocol 4 |

Database schema is now 11. All migrations are additive. Every computer must be
updated together: protocol 4 does not talk to protocol 3, and an updated data folder
cannot be opened by an older build.

## 4. Modules, in order

| Module | Content | Size |
|--------|---------|------|
| F1 | Right-click menu | small |
| F2 | Settings password, guarded commands, Network Settings dialog, Network Devices for administrators, auto-lock | large |
| F3 | Employee ID hidden outside Administration | medium |
| F4 | Inline editing, edit history, broadcast editing | medium |
| F5 | Automatic IDs and the registration authority | large |
| F6 | Profile: installation details, device identity, new layout | medium |
| F7 | Display name change | large |

Each module: code, tests, a check in the running application on this PC with
command-line peers, an entry under "Progress" below, then stop for approval.

## 5. Decisions

### Taken by the owner (2026-11-27)

- **D1 — start the organization afresh.** The organization is created again with
  the new build; its creator becomes `QPL001` automatically and every computer
  enrolls again. Existing chats are not carried over. Consequence for the design:
  no handling of old-style IDs is built, and the "create organization" form loses
  its ID field too. Before the new build is installed, the old data folder on each
  computer has to be set aside (the deployment guide will give the exact steps);
  nothing is deleted by the application itself.
- **D2 — name changes take effect at once**, with an audit record and refusal of a
  name already used by another active employee.
- **D3 — no profile pictures.** Avatars stay as initials; no module F8.
- **D4 — Network Settings is open until the device is enrolled**, then locks.

Still open: **the rest of section 10**, which was cut off.

### As originally asked (kept for the record)

- **D1 — existing IDs.** Employee IDs are part of every signed message and of each
  direct conversation's identity. Renumbering an existing employee would orphan
  their history. Either (a) existing employees keep their current ID and only new
  ones get `QPL…`, or (b) the organization is created afresh with the new build so
  everyone is `QPL001+`, and existing chats are not carried over.
- **D2 — name changes.** Effective at once with an audit record, or held until an
  administrator approves.
- **D3 — profile pictures.** Sections 6 and 10 mention them; the earlier decision
  was "no profile images". Keep initials, or add pictures as an extra module F8.
- **D4 — before enrollment.** A new computer may need a manual administrator
  address to enroll at all, and has no policy (so no password hash) yet. Either
  Network Settings is open until the device is enrolled, or it is always locked and
  addresses come only from the installer defaults.
- **The rest of section 10**, which was cut off.

## 6. Progress

#### F1 — Right-click menu — built 2026-11-27

**What it does.** A right click anywhere in the application (and the menu key or
Shift+F10) shows one menu with two entries, Back and Refresh. The WebView's own
menu no longer appears on any screen, text box or image.

- **Back** goes to the previous screen of the application. It is greyed out on the
  first screen, where there is nothing of ours to go back to.
- **Refresh** asks the Rust core again for the data of the screens (conversations
  and the open conversation, starred messages, broadcasts, notifications, the
  directory and connected devices, network status, the connection log, the security
  log). The page is not reloaded and no screen is rebuilt, so unsaved input stays.
  A short "Refreshed" note confirms it.
- Keyboard: arrow keys move between the enabled entries, Enter chooses, Esc or Tab
  closes and gives the focus back to where it was.
- It closes on a click elsewhere, on scrolling, on a window resize and when the
  screen changes. A left click elsewhere still does its own job.

**Files.**

| File | Change |
|------|--------|
| `src/lib/contextMenu.ts` | new: the two entries, "is there a screen to go back to", placement inside the window, arrow-key order |
| `src/lib/contextMenu.test.ts` | new: 4 tests |
| `src/lib/refresh.ts` | new: `refreshApp()` reloads every store |
| `src/components/layout/AppContextMenu.tsx` | new: the menu |
| `src/App.tsx` | mounts the menu once, above the startup screen and the application |
| `src/stores/ui.ts` | `refreshTick` for screens that fetch for themselves |
| `src/stores/network.ts` | an unchanged configuration keeps its object on reload, so the settings form does not lose unsaved input |
| `src/views/AdminPage.tsx` | the security log reads again on Refresh |
| `package.json` | `npm test` runs the new test file too |

No Rust, database or protocol change.

**Commands.**

```
npm run typecheck
npm test
npm run build
```

**Results.** Typecheck clean; 11 frontend tests pass (7 before); production build
clean. Rust was not touched and its tests were not rerun.

**Checked in the running application** (development build on this PC, scratch data,
not enrolled, driven over the WebView's debugging port):

- On all eight screens, on a text box and on the page body the default menu was
  cancelled and the menu showed exactly "Back, Refresh".
- A real right click (mouse input, not a scripted event) opened it; screenshot taken.
- Opened in the bottom-right corner it stayed wholly inside the window.
- After walking Broadcast → Active Employees → Network Settings → Discovery tab,
  Back returned one screen at a time; on the first screen it was disabled and a
  click on it did nothing.
- Refresh sent 17 commands to the core; a port number typed into the settings form
  and not saved was still there afterwards, and the page had not been reloaded.
- Esc closed the menu; a left click on a navigation entry closed it and navigated.

**Not checked.**

- A conversation with a half-typed message during Refresh (the scratch device was
  not enrolled, so there was no conversation). The composer keeps its text in its
  own state, which Refresh does not touch.
- Administration with data, macOS, Ubuntu, a second computer.
- The installed build: that release builds offer no developer tools is to be
  looked at when the next installer is made.

**Known limits.**

- F5 and Ctrl+R still reload the whole page, as before; the request says keyboard
  shortcuts are not to be changed.
- Text boxes lose the right-click Copy / Paste entries, as asked; Ctrl+C, Ctrl+X
  and Ctrl+V work as before.

**Incident during the check.** The command-line tool takes its data folder from
`--data-dir`, not from the `QTONZ_DATA_DIR` variable. One `config set-ports` call
made with the variable therefore wrote ports 47840–47842 into the owner's real
settings file (`%APPDATA%\Qtonz\Connect\config.json`). It was noticed in the next
command and the three ports were put back to 37020 / 37021 / 37022 by hand about
six minutes later. The installed application was running throughout and reads that
file only at start, so it was not affected. The same call may also have added the
line `"reaction_notifications": true` to the file; the installed build ignores it.

#### F2 — Administrator password and the settings lock — built 2026-11-28

**What it does.** Network Settings and Network Devices open only inside an
administrator session, on every enrolled computer including the administrator's own.

- The administrator sets the password under Administration, Policy ("Network
  settings lock"). Only its Argon2id hash (64 MiB, 3 passes, random salt, PHC
  string) is published, inside the signed policy. The password is not stored.
- Entering it on a computer opens a session held in the memory of the Rust core.
  It ends after the policy's minutes without activity (default 5, 1 to 60), on
  "Lock now", when the password is replaced, and when the application closes.
- Wrong passwords: five are free, then a wait of 30 s that doubles up to 15 min.
  The count survives a restart. Every failure, unlock and lock is in the security
  log; the password never is.
- A computer that is not enrolled is not locked (decision D4).
- Network Devices is listed in the rail only on an administrator device or while
  a session is open.

**Enforced in the core, not in the page.** Without a session:

| Command | Behaviour |
|---------|-----------|
| `network_list_interfaces`, `network_refresh_interfaces`, `platform_firewall_guidance`, `devices_list`, `devices_forget`, `discovery_refresh`, `discovery_stats`, `diag_loopback`, `diag_broadcast`, `diag_ports`, `peers_test`, `connections_recent`, `diagnostics_export`, `peers_disconnect` | refused |
| `config_get` | personal preferences and device name; the network part is replaced by built-in defaults |
| `config_update` | saves the preferences only; any other change is refused |
| `network_status` | connected or not, peers, pending, transfers; no address, interface, ports or device counts |
| `peers_connected` | who and presence (the chat needs it); no address, device name, version or ports |
| `employees_active` | presence and last seen; devices are only numbered |
| `policy_current` | never contains the hash |
| `audit_recent` | administrator devices, or inside a session |
| events to the page | interfaces, discovered devices, discovery counters and the connection log are not sent; status, configuration and peers are cut down the same way |

**Differences from the design.** `peers_connected` is cut down, not refused,
because every chat screen reads presence from it. `config_update` saves the
preferences and refuses the rest instead of refusing the whole call, because the
page only ever holds the cut-down configuration. The device name in Profile is
read-only outside a session (it belongs to the network configuration).

**Files.**

| File | Change |
|------|--------|
| `crates/qtonz-identity/src/settings_password.rs` | new: hash, verify, rules for a new password; 4 tests |
| `crates/qtonz-identity/src/documents.rs` | policy fields `settings_password_hash`, `settings_lock_minutes` (older policies still decode) |
| `crates/qtonz-core/src/lock.rs` | new: session, waiting time, audit, password setting, the cut-down forms; 3 tests |
| `crates/qtonz-core/src/app.rs`, `bus.rs`, `policy.rs`, `admin.rs`, `api/network.rs`, `lib.rs` | lock state, event `settings_lock`, session ends when the hash changes, publishing a policy keeps the hash, `restricted` flag; 1 two-device test |
| `src-tauri/src/commands/{settings,network,devices,transport,identity}.rs`, `events.rs`, `lib.rs` | guards, cut-down answers, five new commands |
| `crates/qtonz-cli/src/main.rs` | `admin settings-password`, `admin policy --lock-minutes` |
| `src/stores/lock.ts`, `src/lib/lockTime.ts` (+ test), `src/components/layout/SettingsLockGate.tsx` | new |
| `src/App.tsx`, `NavRail.tsx`, `NetworkStatusBar.tsx`, `stores/network.ts`, `lib/{ipc,types,events,refresh}.ts`, `views/{AdminExtras,ProfilePage,ActiveEmployeesView}.tsx` | wiring |

No database migration. Protocol number unchanged (two new optional policy fields).

**Checked in the running application** (development build, scratch organization,
administrator device, lock time 1 minute): all 14 guarded commands refused while
locked; configuration showed port 37021 instead of the real 47851; status had no
address or ports; a preference saved, a port change and a device-name change were
refused; wrong password showed "Wrong password. 4 more…" and was counted; the right
one opened the screen with the countdown bar; "Lock now" closed it; left alone, it
locked itself after the minute and the interface table was emptied; the security
log held unlock, failure and both kinds of lock.

**Not checked.** The screens on an employee's computer (the two-device Rust test
covers the core there: hash arrives with the policy, lock, unlock, waiting time);
the waiting time on screen; macOS, Ubuntu.

**Known limits.**

- The hash is on every computer; someone who copies the data folder can guess
  offline. Hence Argon2id and at least 10 characters.
- A person with operating-system administrator rights can edit `config.json` by
  hand, and can run `qtonz-cli`, which talks to the core directly and is not
  locked. The CLI is a tool for IT and should not be installed on employees'
  computers.
- Anyone at the administrator's own unlocked computer can replace the password
  (that computer holds the organization key and is already trusted with
  everything). The old password is not asked for, so a forgotten one can be
  replaced.
- Active Employees and the directory still tell the page which devices exist;
  only names, platforms and fingerprints are withheld.

#### F3 — Employee ID hidden outside Administration — built 2026-11-28

**What it does.** No screen an employee uses shows an employee ID any more:
Profile, Active Employees (list and details), the new-conversation and new-group
pickers, group member lists, the mention list, the broadcast recipient picker and
the "you are …" line of the empty conversation screen. Where the ID stood, the
designation and department are shown. Searching these lists by ID is gone too.
Administration keeps the IDs.

Where a message names someone the directory no longer lists, the screens and the
texts the core builds (notifications, group notices, broadcast sender) say
"Former employee" instead of falling back to the ID.

**Files.** `BroadcastComposer.tsx`, `Composer.tsx`, `ConversationList.tsx`,
`GroupPanel.tsx`, `ChatPane.tsx`, `ActiveEmployeesView.tsx`, `MessagesView.tsx`,
`BroadcastsView.tsx`, `ProfilePage.tsx`, `lib/format.ts`; core `lib.rs`,
`broadcasts.rs`, `groups.rs`, `notifications.rs`, `chat.rs`.

**Checked in the running application** on an employee's device: Active Employees,
All Messages, Broadcast and Profile contain no `QPL…` text.

**Stated plainly.** The ID is still the key inside every signed message and is
present in the data the page receives. It is not displayed, and release builds
have no developer tools. Two employees with the same name are told apart by the
designation and department shown beside them in lists, not in chat headers.

#### F4 — Inline editing, edit history, broadcast editing — built 2026-11-28

**What it does.**

- "Edit" opens the editor inside the message bubble. Enter saves, Shift+Enter makes
  a new line, Esc or Cancel leaves the message as it was. What is half-typed in
  the composer stays there.
- An edited message shows "(Edited)" with the time on hover; a click opens the
  edit history: the original text and every revision, newest first, the current
  one marked. Anyone in the conversation can open it.
- Revision numbers are the position in the order the conflict rule uses, so
  devices holding the same edits show the same numbers. An edit that loses against
  a newer one is still in the history.
- The sender of a broadcast can edit its text; recipients get the new text, the
  "(Edited)" mark and the history. Files cannot be changed.
- Deleting a message for everyone removes its history on every device.
- People mentioned before an edit stay mentioned while their name is still written
  in the text (before, an edit dropped all mentions).
- Unchanged: author only, newest edit wins, the edit window from the policy.

**Files.** Migration `0008_message_revisions.sql`; `qtonz-store` `messages.rs`
(`record_revision`, `revisions`, removal on delete); `qtonz-sync` `apply.rs`;
core `messaging.rs` (`message_history`, mention keeping), `api/messaging.rs`;
command `messages_history`; `src/components/chat/EditHistory.tsx` (new),
`MessageBubble.tsx`, `ChatPane.tsx`, `BroadcastsView.tsx`.

**Tests.** `edits_keep_a_history_on_every_device` (two devices: same revisions on
both, refused foreign edit, history removed on delete, broadcast edit by sender
only).

**Checked in the running application.** Edited "Meeting at 3 pm" in the bubble
with Enter; "(Edited)" appeared; the composer kept its draft; Esc discarded a
second edit; the history listed Original and Revision 1 (Current). A broadcast
was edited from its card and showed "(Edited)".

**Limits.** A device that is offline shows the old text until it reconnects. For a
message edited before this build was installed, the history starts at the first
edit made afterwards.

#### F5 — Automatic employee IDs and the registration authority — built 2026-11-28

**What it does.**

- Nobody types an employee ID. The join form and the create-organization form
  have no ID field. The creator becomes `QPL001`.
- IDs are allocated by one administrator device, the registration authority (the
  creator's device at first), from a counter kept inside the signed directory,
  together with a registration record (random registration id, time, allocating
  device). `QPL001` … `QPL999`, then `QPL1000`. A number is never used twice.
- Two approvals at the same moment are done one after the other under a lock.
- On approval the administrator chooses "a new employee" (next ID) or "another
  device of …" (that employee's ID and directory name). A token for a new employee
  allocates the ID when the token is created.
- Another administrator device can do everything except register a new employee.
  It says so, allocates nothing, and the request keeps waiting.
- The authority can be moved to another administrator device (Administration,
  Employees). This is for a lost computer.
- Every device refuses a directory in which an ID is registered twice, an employee
  has no registration, the counter is not above the highest number, or an ID it
  already knows comes with a different registration. The refusal is a `critical`
  entry `registration_conflict` in the security log.
- Whatever a joining device sends as an ID is ignored.

**Files.** Migration `0009_employee_registrations.sql`; `qtonz-identity`
`documents.rs`; `qtonz-store` `directory.rs`; core `admin.rs`, `enrollment.rs`,
`policy.rs`, `api/identity.rs`; `qtonz-proto` `consts.rs` (protocol 4); CLI
(`org create` and `enroll` lose `--employee`, `admin approve --employee` and
`admin preauth` take an existing ID or none); command
`admin_take_registration_authority`; `Onboarding.tsx`, `AdminPage.tsx`.

**Tests.** 3 in `documents.rs` (format, allocation, bad directories) and
`employee_ids_come_from_the_registration_authority` (three devices: IDs in order,
typed ID refused, second administrator device refused for a new employee and
allowed for a further device, authority moved, forged duplicate refused and
logged). The existing tests now use allocated IDs.

**Checked in the running application.** The app joined with a name only and became
`QPL002`; on the administrator's screen a third request offered "A new employee:
gets QPL003" and two "Another device of …" entries, and approval produced
`QPL003`; the ID list showed three registrations and "Next ID QPL004".

**Limits.**

- While the authority is switched off, no new employee can be registered.
- If the authority is moved while the old one is still in use and both register
  someone before hearing of each other, the second directory is refused everywhere
  and that employee has to be registered again. The move button warns about this.
- Two administrator devices publishing a directory at the same moment for other
  reasons is an older limitation and is unchanged.

#### F6 — Profile: installation details, device identity, layout — built 2026-11-28

**What it does.** Profile is now: Personal information, Device identity,
Installation details, Preferences, Updates (where the build supports them).

- Installation details (read-only): application, version, build number (git commit
  and build date, embedded at compile time), operating system and its version,
  installation type, installation date, first run on this computer, last update,
  application directory, data and log folders, status.
- Device identity (read-only): fingerprint, device id, device name, operating
  system, registration, authorization (status, serial, issue date, expiry),
  connection, where the private key is kept, when the identity was created.
- The theme is saved when chosen; there is no separate Save button.

**Sources.** Installation type: from where the program file lies (an
`uninstall.exe` beside it means the setup program; Program Files without one means
MSI; a build folder means development; `.app` bundle; `/usr` with or without a
dpkg record; the `APPIMAGE` variable). Installation date: creation time of the
installation folder, shown only for an installed copy and only where the file
system records it. First run: when the device identity was created. Last update:
the first start of the running version after another version ran here (table
`app_versions`, filled from this build on).

**Files.** `crates/qtonz-core/build.rs` (new), `install.rs` (new),
migration `0010_app_versions.sql`, `qtonz-store` `identity.rs`, commands
`installation_info` and `device_identity`, `ProfilePage.tsx`. New dependency of
`qtonz-core`: `os_info` (already in the dependency tree).

**Tests.** `the_kind_of_installation_is_read_from_where_the_program_lies`,
`the_build_number_is_embedded`.

**Checked in the running application.** Windows 11 Professional 10.0.26300, build
`84bb96c4e2+changes`, "Development build (not installed)", first run and identity
dates, authorization "Active serial 2", "Connected to 1 computer".

**Not checked.** An installed copy (installation type and date there), macOS,
Ubuntu, a real update. No hardware serial number is read anywhere.

**Still open.** The end of section 10 of the request was never received; the
layout follows what was received.

#### F7 — Display name change — built 2026-11-28

**What it does.**

- In Profile, "Edit name" lets an employee change their own display name: 2 to 60
  characters, no control characters, not a name another active employee has
  (compared without case or spacing), once in 10 minutes.
- The change is a record signed by the employee's own device. It takes effect at
  once on that device and on every other device as it receives the record over
  the authenticated connections; devices hand it on, and it is sent again whenever
  a connection opens, so a computer that was off gets it later.
- A device accepts a record only if the signing device is one it trusts for that
  same employee. A record signed by anybody else's device is refused and logged.
  The record has no field for an ID, a role, a department or a device.
- The registration authority writes the name into the next signed directory.
- Old messages, conversation titles, lists and notifications show the new name.
- Every change is kept on every device (old name, new name, time, device) and is
  listed under Administration, Employees, "Name changes".
- A name an administrator sets with Edit counts as a newer revision and stands.

**Files.** `qtonz-identity/src/name_change.rs` (new), `documents.rs`
(`name_revision`); `qtonz-proto` `frames.rs`, `policy.rs`; migration
`0011_name_changes.sql`, `qtonz-store` `directory.rs`; core `names.rs` (new),
`policy.rs`, `app.rs`, `admin.rs`; commands `identity_change_display_name`,
`admin_name_changes`; `src/lib/displayName.ts` (+ test), `ProfilePage.tsx`,
`AdminPage.tsx`.

**Tests.** 4 in `name_change.rs` (cleaning, signature, tampering, order) and
`an_employee_changes_their_own_display_name` (three devices: refusals, the change
everywhere, written into the directory, history and audit on all, the 10-minute
rule, a forged record refused directly and over the wire, an altered record, an
old record, the administrator's name standing); 4 frontend tests.

**Checked in the running application.** "A" and "asha  ADMIN" were refused with
their reasons; "Dev Tester Two" was saved and shown; a second change was refused
for 10 minutes; the administrator's screen listed the change with the computer it
was made on.

**Limits.**

- Uniqueness is checked where the name is changed. Two employees who pick the same
  free name at the same moment on computers that have not yet heard of each other
  both keep it; an administrator can rename one.
- If the device that signed a change is revoked before a computer has received the
  record, that computer takes the name from the directory instead.

#### Whole round — results on 2026-11-28

```
cargo fmt --all --check
cargo clippy --workspace --all-targets
cargo test --workspace
npm run typecheck
npm test
npm run build
```

Formatting and linter clean; 300 Rust tests pass (1 ignored, as before); 20
frontend tests pass; production build clean. Nothing is committed.

**Before the new build goes onto the office computers** (decision D1): the
organization is created afresh, so on every computer the old data folder
(`%APPDATA%\Qtonz\Connect` on Windows) has to be renamed first; the application
deletes nothing itself. An old data folder left in place would be opened by the
new build, but its directory has typed IDs without registrations and no new
directory could be published from it.
