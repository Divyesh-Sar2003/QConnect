# QTONZ CONNECT

Decentralized, peer-to-peer internal messenger for Qtonz Infosoft Pvt Ltd. No central server, no cloud, no internet. Every employee computer is both server and client. Windows 10/11, macOS (Intel & Apple Silicon), Ubuntu.

**Current status: Phase 11 — packaging, built on Windows** (2026-11-14: Windows setup program and MSI with firewall rules, start at sign-in, optional signed updater, release workflow; macOS and Ubuntu packages are configured but have not been built). Installing and deploying: [docs/ops/deployment.md](docs/ops/deployment.md). Production testing (Phase 12) is in progress: results so far, all from one Windows PC, are in [tests/scenarios/RESULTS.md](tests/scenarios/RESULTS.md) and [docs/ops/security-checklist.md](docs/ops/security-checklist.md). Guides: [user](docs/user/user-guide.md), [administrator](docs/user/admin-guide.md). It has not been tested on two computers, on macOS or on Ubuntu, and is not a 1.0 release.

**Enhancements in progress** ([docs/08-enhancements.md](docs/08-enhancements.md)): company and department broadcasts, Active Employees, reaction notifications, source badges, a full emoji picker, delete for me, and a startup screen, built one module at a time. Modules E1 (Active Employees), E2 (source badges: Direct / Group on the conversation list, header, search results and in notification wording) E3 (company-wide broadcast: a Broadcast screen, delivery and read status per recipient, `qtonz-cli broadcast ...`) E4 (broadcasts to departments and to chosen people, open to every employee) and E4b (department channels whose members follow the signed directory; creating one needs a permission an administrator grants) and E5 (up to ten files in a broadcast, no programs or scripts, fetched and verified like any attachment) were built on 2026-11-21, and E6 (a bell and a history of who reacted to your messages, with preferences and a sound) and E7 (a full emoji picker with search, recently used and skin tones, and Noto Color Emoji bundled so that emoji look the same; checked on Windows only) and E8 (delete for me; delete for everyone with the files and with a per-device status that claims only what has been confirmed) and E9 (a startup screen that shows the real start-up steps, opens the main screen without waiting for absent computers, and works offline; with it the Qtonz logo and a new application icon) on 2026-11-22. All nine modules are built; none has been run on a second computer or as an installed build. **The protocol version is now 3 (raised by E3 and again by E4b): these builds do not connect to earlier builds, so all computers are updated together** ([deployment](docs/ops/deployment.md) §8).

New installations announce themselves to the office networks 192.168.2, 192.168.5, 10.5.50, 192.168.40, 192.168.50, 192.168.60 and 192.168.70 (each `/24`) in addition to their own network; the list is editable in Network Settings.

Earlier: **Phase 10 — administration and diagnostics** (built 2026-11-14: organization policy that takes effect on every device, departments, remote reading of a device's security log by an administrator, diagnostics report).

Earlier: **Phase 9 — file sharing** (built 2026-11-14: files sent with messages, fetched directly from a device that has them over TLS, verified by SHA-256, resumable). Phase 8 (groups) was built the same day. Administration and diagnostics (Phase 10) is next.

Files are never stored on a server: a file can be downloaded while at least one device that has it (the sender's, or another member's that already fetched it) is reachable. Programs and scripts are not downloaded automatically and are never opened from the app. There is no file size limit and no speed limit: a transfer runs as fast as the network and the disks allow. Files can be attached with the paperclip or by dropping them on a conversation.

Earlier: **Phase 7 — direct messaging.** Phases 2–4 (foundation, discovery, multi-VLAN support) were built on 2026-10-31; Phase 5 (organization key, device authorizations, TLS 1.3 with pinned keys, SAS enrollment, revocation, admin UI), Phase 6 (signed event log, store-and-forward queue, frontier sync, backups) and Phase 7 (chat UI, replies, reactions, edit/delete, receipts, typing, presence, search, notifications) on 2026-11-13. Group messaging (Phase 8) is next.

Messages for a device that is offline stay queued on the sender until that device confirms it stored them. There is no server holding them: if the sender is switched off too, delivery waits until both are on the network at the same time.

First run: one device chooses **Create an organization** (it becomes the first administrator and exports the organization key file, which must be kept safe). Every other device chooses **Join your organization**, shows a 6-digit pairing code, and waits for an administrator to approve it under Administration ▸ Pending devices.

## Build & run

Prerequisites: Rust stable (MSVC toolchain on Windows), Node 20+, and the [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/) for your OS (WebView2 on Windows, Xcode CLT on macOS, `libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev libxss-dev` on Ubuntu).

```bash
npm install
cargo test --workspace --exclude qtonz-connect   # Rust unit tests (45 in Phase 2)
npm run typecheck                                 # TypeScript
npm test                                          # frontend logic tests (Node's test runner)
npm run tauri dev                                 # desktop app with hot reload
npm run tauri build                               # native installer for this OS
```

Headless CLI (same networking stack, no window):

```bash
cargo run -p qtonz-cli -- ifaces            # interfaces with IP / mask / broadcast / gateway / eligibility
cargo run -p qtonz-cli -- ifaces --watch    # print changes as cables/Wi-Fi come and go
cargo run -p qtonz-cli -- status            # what the status bar shows
cargo run -p qtonz-cli -- config show       # config.json
cargo run -p qtonz-cli -- firewall          # OS firewall commands for the configured ports
cargo run -p qtonz-cli -- run               # headless peer: announce, listen, print devices as they appear
cargo run -p qtonz-cli -- discover          # listen 5 s, then print the devices found
cargo run -p qtonz-cli -- devices           # cached device list
cargo run -p qtonz-cli -- stats             # discovery packet counters
cargo run -p qtonz-cli -- diag loopback     # does our own listener receive UDP on the discovery port?
cargo run -p qtonz-cli -- diag broadcast    # replies per broadcast target within 3 s
cargo run -p qtonz-cli -- config add-peer 192.168.20.15 --label "Design lead"
cargo run -p qtonz-cli -- config broadcast off
cargo run -p qtonz-cli -- peer test 192.168.20.15   # DNS → TCP → QCP HELLO → UDP probe, step by step
cargo run -p qtonz-cli -- diag ports                # are our TCP/UDP listeners bound and reachable?
cargo run -p qtonz-cli -- connections               # recent inbound/outbound connection log
cargo run -p qtonz-cli -- org create --name "Qtonz" --employee QT-0001 --display-name "Admin" --passphrase "<export passphrase>"
cargo run -p qtonz-cli -- admin serve               # accept enrollment requests, show pairing codes
cargo run -p qtonz-cli -- admin approve <request-id> --department DEV
cargo run -p qtonz-cli -- enroll 192.168.10.5 --employee QT-0002 --name "New Person"
cargo run -p qtonz-cli -- admin devices             # authorized devices and their state
cargo run -p qtonz-cli -- admin revoke <device-id> --reason "laptop lost"
cargo run -p qtonz-cli -- admin preauth --employee QT-0003 --display-name "Third Person"
cargo run -p qtonz-cli -- peers                     # authenticated, connected peers
cargo run -p qtonz-cli -- audit                     # security and administration log
cargo run -p qtonz-cli -- send QT-0002 "hello"      # direct message; queued if no device of QT-0002 is reachable
cargo run -p qtonz-cli -- tail                      # run the peer and print messages and delivery state as they change
cargo run -p qtonz-cli -- dump                      # conversations; `dump <conversation-id>` prints the event log
cargo run -p qtonz-cli -- backup now                # also: backup list, backup restore <file>
cargo run -p qtonz-cli -- group create --name "Design" --member QT-0002 --member QT-0003   # prints the group id
cargo run -p qtonz-cli -- group send <group-id> "hello team"
cargo run -p qtonz-cli -- group info <group-id>     # also: group add|remove|leave|admin|rename
cargo run -p qtonz-cli -- broadcast send "Office closed on Friday"   # to every active employee; --department DEV or --to QT-0002 narrow it; --file plan.pdf attaches files; also: broadcast list|status|read|react|delete
cargo run -p qtonz-cli -- admin channel-creator QT-0002             # let an employee create department channels (--revoke takes it away)
cargo run -p qtonz-cli -- channel create --department DEV --name "Releases"   # also: channel list, channel send <id> "text"
cargo run -p qtonz-cli -- send-file QT-0002 ./plan.pdf --caption "Draft"   # or a conversation id; keeps serving the file for 30 s
cargo run -p qtonz-cli -- files <conversation-id>   # files and whether they are on this device
cargo run -p qtonz-cli -- fetch <message-id> <attachment-id>
cargo run -p qtonz-cli -- admin policy                              # show the organization policy
cargo run -p qtonz-cli -- admin policy --network 192.168.20.0/24 --seed 10.0.5.20   # publish a changed one
cargo run -p qtonz-cli -- admin pull-audit <device-id>              # read a connected device's security log
cargo run -p qtonz-cli -- diag report                               # one file for support: no messages, no keys
```

Set `QTONZ_NO_KEYCHAIN=1` to keep key-wrapping keys in files instead of the OS keychain (CI, containers). Set `QTONZ_DATA_DIR=<folder>` to run the desktop app on another data directory (the CLI uses `--data-dir`); this is how the app is tested against a CLI peer on one PC, see [tests/README.md](tests/README.md).

Presence, typing indicators, stars, mute and pin: presence and typing are sent only to devices that are connected at that moment and are never stored; stars, mute and pin stay on the device where they were set. Search covers the messages stored on this device.

Multi-VLAN offices: see [docs/ops/router-udp-relay.md](docs/ops/router-udp-relay.md) and [docs/ops/firewall.md](docs/ops/firewall.md).

Use `--data-dir <folder>` to run several isolated instances on one PC (each gets its own device key, database and config; give each a different `--discovery` port via `config set-ports` and point them at each other with `config add-peer 127.0.0.1 --discovery-port <port>`). Data lives in `%APPDATA%\Qtonz\Connect` (Windows), `~/Library/Application Support/com.qtonz.connect` (macOS) or `~/.local/share/qtonz-connect` (Linux).

## Layout

See [docs/06-project-structure.md](docs/06-project-structure.md). In short: `crates/` holds the Rust engine (`qtonz-proto`, `qtonz-net`, `qtonz-core`, `qtonz-cli`, `qtonz-identity`, `qtonz-store`, `qtonz-sync`, and a placeholder for files), `src-tauri/` the desktop shell, `src/` the React UI.

## Design documents (Phase 1 deliverables)

| # | Document | What it covers |
|---|---|---|
| 1 | [System architecture](docs/01-system-architecture.md) | Goals, topology, process/module architecture, data flows, storage locations, stack & crate choices, cross-platform concerns, serverless limitations |
| 2 | [P2P communication & sync protocol](docs/02-p2p-protocol.md) | TLS transport, framing, HELLO/AUTH, control frames, signed event model, ordering, frontiers, store-and-forward, recovery scenarios, conflict rules, presence, retention, file protocol, peer exchange, policy frames |
| 3 | [Discovery engine & multi-VLAN strategy](docs/03-discovery-and-multi-vlan.md) | Interface detection, UDP packet format, sender/receiver behavior, candidate→peer, what crosses VLANs and what does not, broadcast targets, router UDP helper, in-app relay/PEX, manual peers, peer cache, diagnostics, config schema, test matrix |
| 4 | [Database schema](docs/04-database-schema.md) | Full SQLite DDL (migration 0001), table purposes, key queries, materialization rules, backup/restore, retention |
| 5 | [Security model](docs/05-security-model.md) | Threat model, crypto inventory, device/org identities, Device Authorization, enrollment with SAS pairing and pre-auth tokens, per-connection authentication, message integrity, directory/policy/revocation propagation, replay & rate limiting, safe files, audit, limitations |
| 6 | [Project folder structure](docs/06-project-structure.md) | Complete tree with per-file purpose, build commands, naming conventions |
| 7 | [Development roadmap](docs/07-development-roadmap.md) | 12 phases with deliverables, exit criteria, tests, effort estimate, and the list of decisions to confirm |

## Default ports (configurable)

| Purpose | Protocol | Port |
|---|---|---|
| Discovery | UDP | 37020 |
| Messaging | TCP + TLS 1.3 | 37021 |
| File transfer | TCP + TLS 1.3 | 37022 |

## Stack

Tauri 2 · Rust (tokio, rustls, rusqlite, ed25519-dalek) · React 19 + TypeScript · Tailwind CSS · SQLite

Bundled third-party material: Noto Color Emoji (SIL Open Font License 1.1) and the emoji list of `@emoji-mart/data` (MIT); the licence texts are in `public/licenses/` and ship with the application.
