# 10 — Two applications and sign-up (round G)

Version 0.3.0. Protocol version 4 and database schema 11 are unchanged: 0.3.0 connects
to 0.2.x.

## 1. What the owner asked for

1. The loading screen stays for five seconds.
2. Two separate applications: one for employees, one for the administrator. The
   administration is not part of the employee application.
3. An employee who starts the application for the first time gives a name and a
   designation and nothing else. There is no "request to join": the request goes to
   the administrator in the background.
4. The Admin installer is not published on GitHub.

## 2. Two applications (G2)

| | QTONZ CONNECT | QTONZ CONNECT Admin |
|---|---|---|
| For | every employee | the administrator's computer only |
| Built with | `npm run app:employee` | `npm run app:admin` |
| Program | `qtonz-connect` | `qtonz-connect-admin` |
| Identifier | `com.qtonz.connect` | `com.qtonz.connect.admin` |
| Messaging, broadcasts, channels, files, profile | yes | yes |
| Administration, Network Settings, Network Devices, diagnostics | no | yes |
| First run | sign-up (§3) | create an organization, or join one |

One source, two builds. The Admin build is the `admin` feature of `src-tauri`
together with `src-tauri/tauri.admin.conf.json` and Vite's `--mode admin`.

**The administration is left out of the employee program, not hidden in it.**

- 41 commands (administration, network configuration, diagnostics, the settings
  lock, the join form) carry `#[cfg(feature = "admin")]` and are registered only in
  the Admin build (`src-tauri/src/lib.rs`, `command_list!`). In the employee build
  they do not exist, so there is nothing to unlock.
- The employee build always gives its page the cut-down network answers
  (`state::sees_network_details`): no addresses, ports, interface names or device
  names, also on a computer that is not registered yet.
- The screens and the call wrappers behind `IS_ADMIN_APP` (`src/lib/flavor.ts`) are
  removed from the employee build's files when it is built. Checked after each build:
  none of the 41 command names occurs as a call in the employee files.

What the split is not: a secret. Both builds come from this repository. What makes a
computer an administrator is the organization key on it, protected by the
passphrase. Somebody who builds or obtains the Admin application has the screens,
not the key.

**One application per computer.** Both use the same data directory (one device, one
identity, one history) and the same ports. The administrator installs only the Admin
application; an existing installation of QTONZ CONNECT on that computer is removed
first, its data stays. If both are started, the second one stops at the loading
screen and says so (`startup::lock_data_dir`, a lock on `app.lock` in the data
directory).

Installer details: the Windows firewall rules carry the product name, so each
application has rules of its own; the tray shows the product name.

## 3. Sign-up (G3, G5)

The employee application, when the computer is not registered, shows one screen:
name and designation. An optional part, closed by default, takes the
administrator's address and an enrollment token for offices where the
administrator's computer is on another subnet or tokens are handed out.

- `signup_start` checks the two texts, stores them on this computer
  (`settings`, key `signup.profile`) and starts the request.
- The request is the existing enrollment request with one more field, the
  designation (`EnrollRequest.designation`, optional on the wire). It is sent to the
  administrator devices found by discovery, every ten seconds until one answers.
- After a restart the request goes on by itself (`resume_signup`). The person is not
  asked again.
- While it waits the screen says so. Nothing else of the application is shown: a
  computer that is not registered has nobody it can write to.
- A refusal ends the sign-up; the screen shows the reason and the form again.

## 4. Automatic registration (G6)

On the administrator's computer, Administration ▸ Organization ▸ "Register new
employees automatically" (`admin.auto_register`, on by default, a setting of that
computer). With it on, a request is answered at once: the next employee ID
(QPL…), department `General`, the designation the person gave. The security log
records `enroll_approved` with `automatic`.

It registers by itself only what is plainly a new employee. Everything else waits
under Administration ▸ Pending, with the reason shown:

| The request | What happens |
|---|---|
| a new name, a computer the organization does not know | registered |
| a name that is already registered | waits: the same person on a new computer, or somebody using a colleague's name |
| a computer that already has an authorization | waits |
| a computer whose authorization was revoked | refused |
| a name that cannot be a name | refused, with the reason |
| more than 60 automatic registrations in an hour | waits |
| this computer is not the registration authority | waits |

Unchanged underneath: the request travels on the restricted enrollment connection,
the device proves that it holds its key, and what it receives is an authorization
signed with the organization key. A discovery broadcast is still not proof of
anything, and nobody takes part in a conversation without an authorization.

## 5. What this round changes about security, and what it does not build

**Changed, by the owner's decision.** Until now an administrator compared a pairing
code and approved every device. With automatic registration on, anybody who starts
the employee application on the office network and types a name that is not taken
becomes an employee and can see the directory and write to everyone. The
administrator's control is afterwards: deactivate the employee or revoke the
device (Administration), which disconnects them everywhere the documents reach.
A person removed this way can sign up again under another name from a wiped
installation. Offices that do not want this switch it off; the behaviour is then
exactly that of 0.2.x.

Also changed: the joining computer no longer has a person confirm which
organization it is joining. It takes the first administrator device that answers.

**Not built: writing before the administrator's computer has answered (G4).** The
plan had a state "not confirmed" in which a new device could already write to
others. It is not in this version. Every part of messaging — who is in a
conversation, whose message is accepted, who may read a channel — rests on the
authorization signed with the organization key. Letting devices without one take
part means a second, weaker kind of member through all of that, and a later change
of their identity when the real ID arrives. That is a redesign of the trust model,
not an addition, and it was not attempted alongside this round.

In practice: a new employee is registered within a second or two when the
administrator's computer is on and QTONZ CONNECT Admin is running. When it is off,
the sign-up waits and completes by itself when it comes on.

## 6. Loading screen (G1)

`MIN_VISIBLE_MS = 5000` in `src/views/StartupScreen.tsx`. The steps shown are still
the real ones; they usually finish sooner and the finished list stays for the rest
of the time. A start at sign-in stays in the tray as before.

Fixed in the same round: the tray showed the application twice (an entry in
`tauri.conf.json` and the tray code each created an icon).

## 7. Building and releasing

    npm run app:employee      # QTONZ CONNECT installers
    npm run app:admin         # QTONZ CONNECT Admin installers

Both write to `target/release/bundle/`. They are built one after the other: they
share `dist/` and the cargo target directory.

GitHub (`.github/workflows/release.yml`) builds and publishes the employee
application only. The Admin installer is built on the administrator's own computer
and handed over directly.

Development: `npm run app:employee:dev`, `npm run app:admin:dev`.

## 8. Tests

Rust (`cargo test --workspace --exclude qtonz-connect`):

- `a_sign_up_is_registered_without_an_administrator_and_can_write_at_once`
- `a_sign_up_waits_for_the_administrators_computer_across_restarts`
- `a_name_that_is_already_registered_is_left_for_an_administrator`
- `designations_are_cleaned_and_checked`
- `a_long_host_name_gives_a_device_name_the_configuration_accepts`

The existing tests run with automatic registration off, so they keep exercising the
approval by hand.

## Progress

**Automated, 28 November 2026.** `cargo fmt --check` clean; `cargo clippy -D warnings`
clean for the workspace and for the shell in both builds; 306 Rust tests pass
(1 ignored); 20 frontend tests pass; `tsc` clean; both production builds clean.

**On screen, same day**, with the release programs on scratch data directories on one
computer (one Admin, two employee programs; discovery on a port of its own, away from
the office's):

| Checked | Result |
|---|---|
| Loading screen | still up after 3 s, gone after 7 s, in both applications |
| Admin: first run, create an organization | QPL001, Administration in the rail, both enrollment switches shown |
| Employee: first screen | sign-up only, no navigation, Continue disabled while empty |
| Sign-up with no address typed | found the Admin by discovery; registered in 0.5 s as QPL002, department General, the designation typed |
| Employee navigation after sign-up | no Network Devices, Network Settings or Administration |
| Admin commands called from the employee page | ten tried, each answered "Command … not found" |
| Employee page's network answers | cut down: no address, ports 0; configuration without the discovery part |
| Sign-up while the Admin is not running | waits; still waiting after the employee program was restarted, without asking again; registered 11 s after the Admin was started (QPL003) |
| Messages between the two new employees | sent and answered, delivered |
| Admin directory and security log | three employees with the right details; both approvals logged as `automatic` |

Found on screen and fixed:

- The waiting screen showed the core's progress text, which names addresses and
  transport errors. The employee build now tells its page one of two plain
  sentences (`state::identity_for_page`).
- In the Admin application the notice "the key was exported to … store it safely"
  disappeared the moment the organization existed, because the first-run screen was
  replaced. The notice is kept until it is acknowledged (`useOrgCreated`).

Both fixes were checked again on screen with the final builds: the notice stays
until "I have stored it safely" is pressed, and the waiting screen reads "Looking
for the administrator's computer on the network."

**Not checked.** An installed copy (the installers were built, not run). macOS and
Linux builds of the Admin application (it is built on Windows only so far; the
employee application is built for all three by GitHub). Two physical computers.
A request that is held for the administrator, on screen (covered by a test).
