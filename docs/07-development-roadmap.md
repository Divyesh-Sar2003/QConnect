# QTONZ CONNECT — Development Roadmap

**Document:** 07 of 07 (Phase 1 deliverable)
**Status:** DRAFT — awaiting approval

Rules observed throughout: one module per phase, complete source files with exact paths, build commands and a test procedure at the end of each phase, **no mock networking or simulated peers in production code**, no central server. Each phase ends with a checkpoint for your review before the next starts.

| Phase | Name | Main crates / dirs | Exit criterion (demonstrable) |
|---|---|---|---|
| 1 | Architecture & protocol design | `docs/` | This document set approved |
| 2 | Rust networking foundation & interface detection | workspace, `qtonz-proto`, `qtonz-net::ifaces`, `qtonz-core` skeleton, `qtonz-cli`, Tauri shell boots | `qtonz-cli ifaces` lists interfaces with IP/mask/broadcast/gateway on Win/mac/Ubuntu; Tauri window opens showing the same table |
| 3 | UDP broadcast discovery | `qtonz-net::discovery`, `qtonz-store` (peer tables only), Network Devices view (basic) | Two real PCs on one VLAN see each other within 3 s; counters visible; foreign-org packets ignored |
| 4 | Manual peers & multi-VLAN | broadcast targets, manual peers + Test Connection (TCP-level for now), peer cache, PEX frame plumbing, `docs/ops/router-udp-relay.md`, Network Settings page | Two PCs on different VLANs connect via manual peer; third PC learns the remote address via PEX; diagnostics report blocked ports correctly |
| 5 | Secure peer authentication & pairing | `qtonz-identity`, `qtonz-net::tls/handshake`, enrollment flow, Create/Join org wizards, Admin ▸ Pending Devices | Unauthorized device is rejected (audit entry); SAS pairing enrolls a device; revocation closes live connection and propagates |
| 6 | SQLite storage & sync engine | full `qtonz-store` schema, `qtonz-sync` (events, frontiers, queue, ACK, conflicts), backup | Localhost 2-peer test: 1 000 events each direction with random disconnects → identical logs, zero duplicates; restore-from-old-backup fast-forwards seq |
| 7 | Direct messaging | `qtonz-core::api::messages`, chat UI (list, bubbles, composer, replies, reactions, edit/delete, receipts, typing, search, unread, starred) | Two employees chat across Win↔mac with receipts and offline queueing; search works; notifications fire |
| 8 | Group messaging | `qtonz-sync::groups`, group UI, mentions | 3-member group where members go offline/online in all orders → converged history; last-admin guard; permissions enforced |
| 9 | File sharing | `qtonz-files`, 37022 transport, attachment UI, previews | 1 GB file Win→Ubuntu with cancel/resume; SHA-256 mismatch detected; executable blocked by policy; 4 concurrent transfers |
| 10 | Employee & administrator interfaces | full Admin page (directory, departments, policy editor, propagation matrix, org key, security log), Profile, Departments, polish (themes, animations, tray) | Admin publishes a policy → matrix shows which devices acked; deactivated employee's devices rejected everywhere online |
| 11 | Packaging | `src-tauri/installer/*`, CI release workflow, firewall hooks, Local Network prompt, autostart, updater (optional internal endpoint), `docs/ops/*` | Signed-or-unsigned installers for Win x64, mac x64 + arm64, Ubuntu .deb/.AppImage install cleanly and pass first-run on fresh machines |
| 12 | Network, security & production testing | `tests/scenarios/*`, hardening fixes, `docs/user/*` | All 18 spec scenarios executed on lab hardware with written results; security checklist passed |

---

## Phase details

### Phase 2 — Rust networking foundation & interface detection
**Deliverables**
- Cargo workspace + all crate skeletons compiling; `rust-toolchain.toml`; CI matrix.
- `qtonz-proto`: ids, consts, CBOR helpers, QDP + Frame definitions (with unit tests for round-trip encoding and size limits).
- `qtonz-net::ifaces`: enumeration, eligibility, broadcast calculation, 10 s refresh, change events.
- `qtonz-core`: config load/save, OS paths, event bus; `platform` stubs.
- `qtonz-cli ifaces` and `qtonz-cli config`.
- Tauri 2 app skeleton: window, tray, single-instance, Network Settings ▸ Interfaces table wired to a real command.
- Frontend scaffold: Vite, Tailwind, theme tokens, layout shell, NavRail, NetworkStatusBar (placeholder values from real config).

**Tests**: unit tests for broadcast math (`/24`, `/22`, `/30`, odd masks), interface classification; manual check on all three OSes.

### Phase 3 — UDP broadcast discovery ✅ (built 2026-10-31)
**Deliverables**: `discovery::{socket,sender,receiver,relay,stats}`, store tables `peer_addresses`, `unknown_devices`, `connection_log`; Network Devices view (live list with last seen, address, source); announce burst on start/iface change; Diagnostics: broadcast test, loopback test, packet counters.
**Pulled forward from Phase 5**: the Ed25519 device key (`qtonz-identity::DeviceKey`) because announces are signed; the key file is still plain on disk until Phase 5 adds keychain wrapping. The full SQLite schema (migration 0001) is applied now so later phases only add repositories.
**Tests**: scenarios 1, 5 (disabled), 10 (foreign org) from doc 03 §10 on two real machines; 50-process soak on one machine using distinct ports.
**Verified so far (one PC, two CLI instances)**: scenario 1 over the real LAN broadcast on 192.168.70.255 with both instances sharing port 37020; scenario 5 with broadcast off and manual peers on ports 47020/47021; loopback self-test; foreign-org and tampered-signature rejection in unit tests. Two-machine runs are still owed.

### Phase 4 — Manual peers & multi-VLAN support ✅ (built 2026-10-31)
**Deliverables**: broadcast targets editor + per-target reply stats; manual peers CRUD + Test Connection (TCP + TLS-less probe at this stage, upgraded in Phase 5); unicast PROBE to cached/manual peers; `RELAY` re-broadcast; `PEERS` frame plumbing over a plain TCP framed connection (upgraded to TLS in Phase 5); `docs/ops/router-udp-relay.md` with Cisco / pfSense / MikroTik / Linux recipes; port accessibility (self) test.
**Built**: `qtonz-net::transport` (framed listener on the messaging port with per-IP and concurrency limits, dialer, PEX helpers), per-target reply statistics in discovery, `AppCore::test_peer` (resolve → TCP → HELLO → UDP probe), port self-test, connection log (DB + live UI), peer-exchange pull when a new device is seen (10-minute cooldown), `docs/ops/router-udp-relay.md` and `docs/ops/firewall.md`. Every claimed identity is labelled *unverified*; Phase 5 wraps the same session in TLS with pinned keys.
**Tests**: scenarios 3, 4, 6 of doc 03 §10 across two VLANs in the office (or two VMs on separate host-only networks with a router VM). Verified on one PC: HELLO/PEX round trip, non-QCP service detection, per-IP rate limit, two cores testing each other with logs on both sides. Two-VLAN runs are still owed.

### Phase 5 — Secure peer authentication & pairing ✅ (built 2026-11-13)
**Built**: `qtonz-identity` (keystore, org key, authorizations, signed documents, SAS, pre-auth, TLS cert); store repositories for directory, devices/trust, policy documents, acknowledgements, enrollment requests and audit; `qtonz-net::transport` rewritten on TLS 1.3 (pinned verifiers, channel-bound HELLO, long-lived heart-beated connections, peer manager with backoff and duplicate tie-break, restricted enrollment sessions, secure probe) replacing the Phase 4 plain-TCP listener; core trust table, policy gossip, admin and enrollment flows; CLI `org`, `enroll`, `admin`, `peers`, `audit`; onboarding wizard and Administration page. See doc 05 §10a for deviations.
**Verified**: in-process test of create-org → SAS enrollment → mutual TLS connection → revocation dropping the link within 2 s with audit trail; real two-process CLI run of the same enrollment; revoked and unenrolled devices refused (spec scenarios 16 and 17); replayed HELLO rejected. Not yet verified: the desktop UI screens for this phase on a second machine, macOS Keychain and Linux Secret Service.

**Deliverables**: `qtonz-identity` complete; TLS 1.3 mutual with pinned verifiers; HELLO/AUTH state machine with channel binding; RESTRICTED enrollment mode; SAS; pre-auth tokens; Create Organization wizard (forced key export); Join Organization wizard; Admin ▸ Pending Devices with approve/reject; `directory_snapshot` + `revocation_list` publish/gossip/ack; Test Connection upgraded to full auth; audit log basics; deny-cache & handshake rate limits.
**Tests**: spec scenarios 16, 17; replay a captured HELLO → rejected; revoke a device while connected → `BYE{revoked_you}` within 2 s on all online peers; key-at-rest round trip on all three keychains.

### Phase 6 — SQLite storage & synchronization engine ✅ (built 2026-11-13)
**Built**: migration `0002` (reaction tombstones); store repositories for events (insert with duplicate and sequence-conflict detection, frontiers with gaps, per-conversation author counters), the delivery queue, conversations and messages (edits, deletes, reactions, read markers, unread counters, receipts, send state); rolling backups with restore; `qtonz-sync` (`SyncEngine`: author, validate, apply, offers, ACK after commit, queue, own-device relay, counter fast-forward); core wiring of `SYNC_OFFER` / `EVENTS` / `ACK`, messaging API and Tauri commands, `messages_changed` event, pending-message count in the status bar, hourly check for a daily backup (7 kept); CLI `send`, `tail`, `dump`, `backup now|list|restore`. See doc 02 §6.7 for deviations.
**Verified**: engine tests with two and three in-memory devices (one employee with two devices): 600 random steps per seed with link drops and one in five ACKs lost converge to identical logs and views with every message exactly once; tampered events, foreign authors, impersonation and sequence forks refused; edit before its message, delete-wins, reaction tombstones; restore continuing the sequence. Core test with two enrolled devices over TLS: live delivery with receipt, edit, read marker, messages queued while the peer is stopped and delivered after it restarts, restore from an older backup, another device's database refused. Real two-process CLI run of send-while-offline → reconnect → identical `dump`. Not yet verified: two machines, a process killed mid-transfer (covered only by lost-ACK and restart tests), the chat UI (Phase 7).

**Deliverables**: full `0001_initial.sql`; repositories; `SyncEngine` (author, receive, validate, apply, frontiers, missing ranges, queue drain, ACK-after-commit, relay decision, fast-forward on restore); backup/restore; `qtonz-cli send/tail` for scripted tests.
**Tests**: property-style test with two `qtonz-cli` peers on localhost: random message interleaving + random kills → logs equal, `(conv, device, seq)` unique, zero duplicates; `cargo test` migration up from empty and downgrade guard; backup restore → fast-forward verified.

### Phase 7 — Direct messaging ✅ (built 2026-11-13)
**Built**: store: full-text search (FTS5, every word must match, last word as prefix), local stars, mute/pin, reply previews, the other side's read marker; core (`chat.rs`): typing and presence over `EPHEMERAL` frames, presence chosen by the user and remembered, idle → away, edit window from the organization policy, notification content with its suppression rules; shell: native notifications when the window is not in front, system-wide idle detection (`user-idle`), `QTONZ_DATA_DIR` override; UI: conversation list (filters, unread badges, typing preview, search results with highlighted matches, starred list, new-conversation picker), chat pane (day separators, grouped bubbles, reply quotes with jump, reactions, hover actions, edit, delete with confirmation, delivery and read ticks, typing indicator, paging to older messages, jump to newest), composer (Enter / Shift+Enter, emoji picker, reply and edit banners, attach button disabled until Phase 9), presence menu, Departments page with live presence, notifications switch on the Profile page. Also fixed: addresses learned during enrollment are now persisted, so two devices that stop right after pairing find each other again without discovery.
**Verified**: store and core tests (search incl. Devanagari and operator input, stars and pins local to one device, read receipt reaching the sender, presence manual / idle / persisted and visible to the peer within 3 s, typing event not stored, notification suppressed for own message, muted conversation and Do Not Disturb). Desktop app run against a CLI peer on one PC: queued messages arrived, send / reply / react / star / edit from the UI reached the peer, search, starred list, delete dialog, Departments page, light and dark themes checked on screenshots.
**Differences from the deliverables**: the message list pages 80 messages at a time (up to 500 in view) instead of using a virtualized list; `@mentions` wait for groups (Phase 8), where they have a use; the edit window (policy, default 60 min) is enforced on the device that authors the edit, deletion has no time limit; notification sound follows the operating system (the `notification_sound` setting is not wired yet).
**Not verified**: native notification toast and idle detection observed on a real desktop session; typing indicator between two desktop apps (covered by the core test only); macOS and Ubuntu (Ubuntu needs `libxss-dev` for idle detection); search across 10k messages; scenarios 12, 13, 15 on Windows ↔ macOS.

**Deliverables**: messages API; chat UI (virtualized list, bubbles, composer with emoji + mentions + attach stub, replies, reactions, edit/delete with windows, timestamps, delivery/read receipts, typing indicators, FTS search panel, unread counters, starred, mute/pin); native notifications (DND-aware); presence (online/away/busy/DND/offline, idle detection).
**Tests**: spec scenarios 12, 13, 15 on Win↔mac; receipts correctness with one side offline; search across 10k messages.

### Phase 8 — Group messaging ✅ (built 2026-11-14)
**Built**: store: membership periods with roles, permission history, view wipe/restore that keeps local state, read-by-all, mentions on message rows; `qtonz-sync`: deterministic replay of group control events, membership and posting-permission checks at each event's Lamport value, view rebuild on late control events, group bootstrap on receive, per-employee visibility (history on join, nothing after removal), backfill for added members, partial and reply offers; core: group operations, change notices, relay between members, once-a-minute re-offer, mention notifications; CLI `group create|info|send|add|remove|leave|admin|rename`; UI: group creation, details panel (rename, description, members with presence, add/remove, roles, permissions, leave), sender names and change notices in the timeline, `@` mentions with suggestions and highlighting, administrator delete, read-only state for former members, an error boundary around the screens. Protocol details in doc 02 §6.8.
**Verified**: replay rules (admin-only changes, invite permission and its history, never zero administrators, forged creation, concurrent mutual removal); engine with four in-memory employees: delivery, roles, history on join on and off, relay through a third member, a removal that arrives after the removed member's messages (view rebuilt identically, stars kept), an unknown group fetched through a partial offer, and 400 random steps × 3 seeds of messages, renames, additions, removals and role changes with link drops ending in identical members, names, logs and views; core with three enrolled devices over TLS in a star (two members never connected to each other): creation, relay, roles, rename, notices, mention overriding mute, removal, leaving. Desktop app with two CLI peers on one PC: a group created by a peer while the app was closed appeared on start; mention from the composer, details panel, rename, removal (the removed peer showed "not a member any more"), and creating a group from the UI that both peers received.
**Found and fixed during the app run**: a member that had never heard of a group did not ask for it when another member announced it (now answered with an empty frontier); an unchanged rename no longer creates an event.
**Differences from the deliverables**: no group image yet (it needs file transfer, Phase 9); convergence was checked by the tests and by `group info` on each device rather than by `qtonz-cli dump` on five machines.
**Not verified**: more than one PC; groups larger than four members; a member with two devices in a group (covered for direct conversations only); typing indicators and read ticks in a group on screen.

**Deliverables**: group events, membership history, permissions, admin roles, description/image, mentions, history-on-join policy, relay of received events; group UI (create, info pane, member picker).
**Tests**: 3–5 devices; members join/leave while others offline; concurrent admin changes; verify convergence by comparing event logs (`qtonz-cli dump`).

### Phase 9 — File sharing ✅ (built 2026-11-14)
**Built**: `qtonz-files` (content-addressed blob store with atomic completion, TLS file server on the file port with its own ALPN, fetching client with resume and whole-file SHA-256 verification, safe on-disk names, type sniffing from content, executable detection, 16 total / 4 per-device serving limits); store attachment rows kept across view rebuilds; attachment metadata limits at apply time; core: `send_file` (import, sniff, image preview ≤ 32 KiB), downloads with a queue of 4 and fallback to another member that has the file, automatic download of images up to the policy size, size limit from the policy, authorization from the event log, open / show-in-folder with programs never opened; CLI `send-file`, `files`, `fetch`; desktop: native file picker, drag-and-drop, attachment cards with preview, progress, cancel, retry, open and show-in-folder, live transfer count in the status bar. The port self-test now checks the file port, and a device whose file listener cannot bind announces no file port.
**Verified**: transfer tests over TLS on loopback (whole file under a safe name, empty file, resume from a partial file, cancel then resume, a corrupted copy detected and the file taken from a second holder, refusals, wrong size, untrusted device, a different trusted device answering, four simultaneous transfers and more than the per-device limit); core test with three devices (fetch on request and byte-for-byte check, image preview and automatic download, a program neither fetched automatically nor opened, a non-member refused although it knows the hash, access ending when the message is deleted, damaged sender copy with fallback to another member, size limit). Desktop app with a CLI peer on one PC: three files sent while the app was closed appeared on start; the picture downloaded by itself, the 3.4 MB document on request, the program only on request and refused on open with its content identified as a Windows executable; a picture sent from the app was fetched by the peer without being asked.
**Differences from the deliverables**: no in-app preview of PDF or video (files open in the operating system's default application); no separate transfers screen (progress is on the attachment card and in the status bar); the `transfers` table is unused, downloads in progress are kept in memory and partial files resume after a restart; the sender's preview is checked to be a JPEG of at most 32 KiB rather than re-encoded by the receiver; attachment files are not deleted from disk when their message is deleted; uploads are not listed as transfers (a file is served on demand, not pushed).
**Changed after review (2026-11-14)**: no file size limit (the policy's `max_file_mb` is ignored and its default is 0); a drop target appears over the conversation while files are dragged over the window, and any number of files can be queued; the transfer rate is shown on the card. Transfers were never throttled; measured 1 GiB over loopback in 1.2 s (about 880 MB/s) in a release build. While testing this, a connection-manager rule was found to keep newly enrolled devices apart for a minute after one failed handshake; it now takes three failures (doc 05 §10a). The group relay test no longer relied on that and uses a local block to keep two members apart.
**Not verified**: the native file picker and drag-and-drop, including the new drop target (the app test sent files through the same command they call); 1 GB files and cross-OS transfers; two PCs; "Open" and "Show in folder" launching the right application (not triggered in tests, to avoid opening windows).

**Deliverables**: `qtonz-files`; 37022 TLS transport; FILE_* protocol; content addressing; resume; SHA-256 verification; size limits; auto-download rules; cancel/retry; previews (image, PDF via WebView, video via native player); safe names & MIME sniff; transfers UI with progress; NetworkStatusBar "1 File Transfer".
**Tests**: spec scenario 14 (4 simultaneous transfers); 1 GB cross-OS; corrupt a holder's file → mismatch detected and refetched from another holder; executable blocked.

### Phase 10 — Employee & administrator interfaces ✅ (built 2026-11-14)
**Built**: the organization policy now takes effect: networks to announce to and seed peers are added to each device's discovery settings as soon as the policy arrives (the device's own settings are never rewritten); `DIAG_AUDIT_PULL` (an administrator reads a connected device's security log; the device checks the role from the asker's signed authorization and records the read); a diagnostics report (one JSON file: network, discovery, connections, failed attempts, port self-test, sync, storage, policy, security log; no message text, no keys); department removal; every device now closes its connections to devices the directory no longer authorizes; Administration page: Departments and Policy tabs, employee editing, block/unblock a device on this computer, read a device's log, revoke with a reason in the page (no browser prompt), organization key import with a file picker; Diagnostics tab: report export; CLI `admin policy`, `admin pull-audit`, `diag report`; accessibility: labels on icon-only buttons, tab semantics, no animation for people who ask the system for reduced motion.
**Verified**: core test with three devices: a policy published while one device is off, the propagation view showing that device behind and then current after it returns; policy networks and seed peers in effect on a member without changing its own configuration; an administrator reading a member's log, a member refused when asking for the administrator's, the read recorded on the device that was read; a department in use not removable, an empty one removable; a deactivated employee's device disconnected by the administrator and by another member, and unable to reconnect; the diagnostics report with all sections and no secrets. Desktop app with a CLI peer: policy published from the Policy tab, acknowledged by the peer (Propagation tab), applied on the peer (seen in its diagnostics report); the peer's log read from the Devices tab.
**Found and fixed**: other devices kept their connection to a deactivated employee's device (only the administrator's device closed it); the CLI crashed at start with a stack overflow once its command list grew (it now runs on a thread with a larger stack, and a smoke test runs the built binary); the Devices tab showed a stale "connected" state.
**Differences from the deliverables**: ports in the policy are stored but not applied, because a port change that reached only some devices would separate them from the rest; "groups management" for administrators is not built, by design: an administrator is not a member of other people's groups and their devices hold nothing of them (doc 02 §5.3); `require_admin_passphrase` and `enrollment_requires_admin_online` are carried in the policy but not enforced; five devices were not available, the propagation test uses three.
**Not verified**: the organization key import screen (covered by an earlier core test of the same operation, not clicked through); the reduced-motion and screen-reader behaviour with real assistive software; anything on more than one PC.

**Deliverables**: Admin page complete (employees, devices, departments, groups management, trusted peers, network policy, broadcast IPs, manual peers in policy, app policy, local diagnostics, security event log, propagation matrix, org key export/import); Profile page; Departments view; theme polish (glassmorphism, light/dark, motion); accessibility pass; `DIAG_AUDIT_PULL`.
**Tests**: policy publish/propagation on 5 devices with one offline → matrix correct before/after it returns; deactivate employee → all their devices rejected.

### Phase 11 — Packaging — built 2026-11-14 (Windows only)
**Built**: Windows setup program (per-machine, embeds the WebView2 offline installer, adds and removes two program-based firewall rules for the Domain and Private profiles) and MSI, plus `scripts/windows/firewall-rules.ps1` for MSI/Group Policy deployments; macOS `Info.plist` with the Local Network description; Ubuntu package dependencies and a post-install note; start at sign-in with a quiet start in the tray (Profile ▸ Startup, on by default for installed builds, never registered by development builds); an optional self-updater behind the `updater` build feature; `.github/workflows/release.yml`; `docs/ops/deployment.md`; seven default office broadcast networks for new installations, added once to existing settings (settings schema version 2).
**Verified**: `npm run tauri build` on Windows 11 produced `QTONZ CONNECT_0.1.0_x64-setup.exe` and `…_x64_en-US.msi` (214 MiB each); the generated installer script includes the firewall hooks and the per-machine and offline-WebView2 settings; the release executable shows its window when started normally and stays hidden when started with `--minimized`; 207 Rust tests, clippy, rustfmt, TypeScript and the frontend build pass.
**Not verified**: installing or uninstalling either installer (needs administrator rights on a test PC), so the firewall rules have never actually been created by the installer; the sign-in registration itself (the test run had it switched off so that this PC was not changed); any macOS or Ubuntu build; the release workflow (no remote repository); the updater beyond compiling; code signing and notarization; spec scenarios 10, 11 and 18 on installed builds.
**Differences from the deliverables**: fresh-machine installs on four targets were not possible from one Windows PC and move to Phase 12; hardened runtime/notarization is described, not done.

**Deliverables**: Windows NSIS + MSI with firewall hooks; macOS .dmg (x64 & arm64) with Local Network usage description and hardened runtime (notarization if Apple Developer account available, otherwise documented right-click-open); Ubuntu .deb + AppImage with postinst guidance; autostart; updater pointed at an optional internal URL; CI release pipeline; `docs/ops/deployment.md`, firewall docs.
**Tests**: fresh-machine installs on all four targets; spec scenarios 10, 11 (restarts), 18 (no internet).

### Phase 12 — Network, security & production testing — in progress (2026-11-14)
**Done on one Windows PC**: `tests/scenarios/RESULTS.md` (8 scenarios passed on one PC, 4 partly, 6 not run); seeded hostile-input tests for the discovery and frame parsers and every frame body (`crates/qtonz-proto/tests/robustness.rs`, 30 million rounds each without a panic); `cargo audit` (no known vulnerabilities, 8 warnings in indirect dependencies) and `npm audit` (0); `docs/ops/security-checklist.md`; `docs/user/user-guide.md` and `docs/user/admin-guide.md`.
**Found**: Microsoft's WebView2 runtime opens Internet connections of its own on Windows (the application process does not); two protections described in doc 05 §8 were not in the code (a cap on handshakes in progress, and the per-peer event rate limit); both were added the same day, the rate limit with a burst allowance so that catching up on history is not throttled (doc 05 §10a). 220 Rust tests pass.
**Not done**: scenarios 2, 3, 4, 8, 9, 10 and the multi-computer halves of 1, 7 and 18; coverage-guided `cargo fuzz`; the 50-device soak on three machines; installing the installers; anything on macOS or Ubuntu. **No `v1.0.0` tag**: the release criteria are not met.

**Deliverables**: all 18 spec scenarios executed with written results in `tests/scenarios/RESULTS.md`; fuzzing of QDP and frame parsers (`cargo fuzz`, 1 h each); dependency audit (`cargo audit`, `npm audit`); security checklist review against doc 05; performance soak (50 devices simulated by real `qtonz-cli` processes on 3 machines); user & admin guides; v1.0.0 tag.

---

## Estimated effort (single senior engineer, full time)

| Phase | Weeks |
|---|---|
| 2 | 1 |
| 3 | 1 |
| 4 | 1 |
| 5 | 2 |
| 6 | 2 |
| 7 | 2 |
| 8 | 1.5 |
| 9 | 1.5 |
| 10 | 2 |
| 11 | 1 |
| 12 | 1.5 |
| **Total** | **≈ 16.5 weeks** |

---

## Decisions I would like confirmed before Phase 2

1. **Event-sourced message model** (doc 02 §4) rather than a plain messages table with "synced" flags. It is more code up front but is what makes de-duplication, ordering, edits, reactions, group relay and backup-restore safe. Recommend: yes.
2. **Ed25519 keys with self-signed TLS certs and key pinning** instead of an internal X.509 CA. The org key still acts as the root of trust (via `DeviceAuthorization` documents), but we avoid CA/CRL/OCSP machinery. Recommend: yes.
3. **SAS numeric comparison** for enrollment plus **pre-authorization tokens** for IT rollouts; no PAKE in v1. Recommend: yes.
4. **DM content is never relayed via third-party employees' devices**; only via the two employees' own devices. (Group content is relayed among members.) Recommend: yes — privacy over availability; admins can keep one always-on device per team if they want mailbox behaviour.
5. **Transport encryption only (no E2E group keys) in v1.** Recommend: yes, documented limitation.
6. **Org signing key held directly on admin devices** (exported/imported encrypted), rather than delegated admin certificates. Recommend: yes for v1.
7. **CBOR with integer keys** for all wire formats. Recommend: yes.
8. Local database **not** encrypted at rest in v1 (rely on OS full-disk encryption); private keys **are** encrypted and keychain-wrapped. Recommend: yes.
9. IPv4-only discovery in v1.
10. Default discovery interval 10 s, heartbeat 15 s / timeout 45 s.

Reply with "approved" (optionally with changes to any numbered item) and I will begin Phase 2.
