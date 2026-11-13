# QTONZ CONNECT — Complete Project Folder Structure

**Document:** 06 of 07 (Phase 1 deliverable)
**Status:** DRAFT — awaiting approval

Repository root: `I:\Lan Messenger\` (to be initialised as a git repository at Phase 2 start).

```
qtonz-connect/
├── README.md                              Project overview, quick start, links to docs/
├── LICENSE                                Proprietary — Qtonz Infosoft Pvt Ltd
├── .gitignore
├── .editorconfig
├── .github/
│   └── workflows/
│       ├── ci.yml                         cargo fmt/clippy/test + npm lint/test on push (Win/mac/Ubuntu matrix)
│       └── release.yml                    tauri-action: build MSI/NSIS, .dmg (x64 + aarch64), .deb/.AppImage on tag
│
├── docs/                                  ← Phase 1 deliverables (this set) + later ops/user guides
│   ├── 01-system-architecture.md
│   ├── 02-p2p-protocol.md
│   ├── 03-discovery-and-multi-vlan.md
│   ├── 04-database-schema.md
│   ├── 05-security-model.md
│   ├── 06-project-structure.md
│   ├── 07-development-roadmap.md
│   ├── ops/                               (Phase 4/11) router UDP-helper recipes, firewall rules, rollout guide
│   │   ├── router-udp-relay.md
│   │   ├── firewall-windows.md
│   │   ├── firewall-macos.md
│   │   ├── firewall-ubuntu.md
│   │   └── deployment.md
│   └── user/                              (Phase 10) employee & admin guides
│       ├── employee-guide.md
│       └── admin-guide.md
│
├── Cargo.toml                             Rust workspace manifest (members below) + shared [workspace.dependencies]
├── Cargo.lock
├── rust-toolchain.toml                    stable, pinned minor (e.g. 1.81)
├── clippy.toml / rustfmt.toml
│
├── crates/
│   ├── qtonz-proto/                       Wire types, CBOR codec, constants. No I/O.
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── consts.rs                  PROTOCOL_VERSION, default ports, limits (frame sizes, chunk size)
│   │       ├── ids.rs                     DeviceId, OrgId, ConversationId, EventId (newtypes over [u8;N]/Uuid), hex/fingerprint fmt
│   │       ├── cbor.rs                    deterministic CBOR encode/decode helpers, integer-key serde adapters
│   │       ├── discovery.rs               QDP header + Announce/Probe/AnnounceReply/Relay bodies
│   │       ├── frames.rs                  Frame enum (type codes) + length-prefix codec (tokio_util::codec)
│   │       ├── hello.rs                   Hello / AuthOk / AuthFail
│   │       ├── events.rs                  Event envelope, EventKind, bodies (MessageCreated, …)
│   │       ├── sync.rs                    SyncOffer / SyncRequest / SyncDone / Ack / Frontier types
│   │       ├── ephemeral.rs               Typing / presence
│   │       ├── peers.rs                   PEERS frame (PEX entries)
│   │       ├── policy.rs                  Policy / PolicyAck frame shapes (payload opaque here)
│   │       ├── enroll.rs                  ENROLL_* frames
│   │       ├── file.rs                    FILE_* frames
│   │       └── diag.rs                    DIAG_PORTCHECK / DIAG_AUDIT_PULL
│   │
│   ├── qtonz-identity/                    Keys, certificates, authority documents, SAS, key-at-rest.
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── device_key.rs              Ed25519 generate/load/sign/verify; device_id derivation
│   │       ├── tls_cert.rs                rcgen self-signed cert from Ed25519 key; rustls CertifiedKey
│   │       ├── keystore.rs                XChaCha20-Poly1305 wrap/unwrap; keyring integration; passphrase fallback
│   │       ├── org_key.rs                 Org signing key create/load/export(.qtk)/import; admin_index
│   │       ├── authorization.rs           DeviceAuthorization (CBOR) build/sign/verify; serial allocation
│   │       ├── documents.rs               Signed DirectorySnapshot / RevocationList / PolicyBundle; versioning
│   │       ├── sas.rs                     HKDF → 6-digit SAS from exporter + pubkeys + nonces
│   │       ├── preauth.rs                 Enrollment tokens (generate / hash / verify)
│   │       └── error.rs
│   │
│   ├── qtonz-store/                       SQLite persistence.
│   │   ├── Cargo.toml
│   │   ├── migrations/
│   │   │   ├── 0001_initial.sql           (doc 04 §2)
│   │   │   └── README.md                  migration rules
│   │   └── src/
│   │       ├── lib.rs                     Store::open(path) → runs migrations, PRAGMAs, backup check
│   │       ├── pool.rs                    writer connection + reader pool, spawn_blocking helpers
│   │       ├── migrate.rs                 embedded migrations, user_version handling, downgrade guard
│   │       ├── backup.rs                  online backup API, rotation, restore
│   │       ├── types.rs                   row structs (serde for IPC), FromSql/ToSql for ids
│   │       └── repo/
│   │           ├── mod.rs
│   │           ├── identity.rs            local_identity
│   │           ├── users.rs               users, departments
│   │           ├── devices.rs             devices, trusted_peers, unknown_devices, revocations
│   │           ├── peers.rs               peer_addresses, manual_peers, connection_log
│   │           ├── conversations.rs       conversations, conversation_members, groups
│   │           ├── events.rs              events insert/query, frontiers, author_counters
│   │           ├── sync_queue.rs
│   │           ├── messages.rs            messages, reactions, read_markers, receipts, FTS search
│   │           ├── attachments.rs         attachments, transfers
│   │           ├── notifications.rs
│   │           ├── settings.rs            local_settings (origin local|policy)
│   │           ├── policy.rs              policy_documents, policy_acks, enrollment_requests
│   │           └── audit.rs
│   │
│   ├── qtonz-net/                         Networking engine.
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── config.rs                  NetConfig (ports, discovery toggles, targets, manual peers) + validation
│   │       ├── ifaces.rs                  interface enumeration (netdev), eligibility, broadcast calc, change watcher
│   │       ├── discovery/
│   │       │   ├── mod.rs                 DiscoveryEngine: start/stop/apply_config, candidate stream
│   │       │   ├── socket.rs              UDP sockets (socket2): reuseaddr, broadcast, per-iface senders
│   │       │   ├── sender.rs              schedule (burst/interval/jitter), target set builder
│   │       │   ├── receiver.rs            parse, validate sig, rate limit, classify → Candidate
│   │       │   ├── relay.rs               RELAY re-broadcast for multi-homed hosts, dedupe cache
│   │       │   └── stats.rs               counters for diagnostics
│   │       ├── tls.rs                     rustls server/client configs; pinned verifiers; exporter helper
│   │       ├── framing.rs                 Framed<TlsStream> read/write with limits
│   │       ├── handshake.rs               HELLO/AUTH state machine (both roles), RESTRICTED (enrollment) mode
│   │       ├── connection.rs              one established connection: reader/writer tasks, PING/PONG, BYE
│   │       ├── manager.rs                 PeerManager: listener (37021), dialer+backoff, dedupe tie-break, registry
│   │       ├── pex.rs                     PEERS send/receive → peer_addresses
│   │       ├── file_transport.rs          37022 listener/dialer with qcp-file ALPN (used by qtonz-files)
│   │       ├── diag.rs                    broadcast test, loopback test, port check (self + remote), peer test
│   │       ├── events.rs                  NetEvent enum (PeerConnected, PeerDisconnected, FrameReceived, …)
│   │       └── error.rs
│   │
│   ├── qtonz-sync/                        Event log semantics, synchronization, presence, groups.
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── engine.rs                  SyncEngine: author(), receive_batch(), on_peer_connected(), drain_queue()
│   │       ├── lamport.rs
│   │       ├── frontier.rs                contiguous seq + missing ranges math
│   │       ├── validate.rs                signature + authorization checks per EventKind
│   │       ├── apply.rs                   materialization into messages/reactions/markers/members (doc 04 §5)
│   │       ├── conflicts.rs               LWW rules, delete-wins, last-admin guard
│   │       ├── dm.rs                      deterministic DM conversation ids
│   │       ├── groups.rs                  membership state machine, permissions
│   │       ├── receipts.rs                delivered (ACK) / read (ReadMarker)
│   │       ├── relay.rs                   decide which received events to forward to which peers
│   │       ├── presence.rs                employee presence aggregation from device states + idle
│   │       ├── policy_sync.rs             directory/revocation/policy gossip + acks
│   │       └── error.rs
│   │
│   ├── qtonz-files/                       File transfer.
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── service.rs                 TransferService: request(), serve(), cancel(), retry(), progress stream
│   │       ├── protocol.rs                FILE_REQUEST/INFO/CHUNK/DONE/CANCEL handling over file_transport
│   │       ├── storage.rs                 attachments dir layout, .part files, atomic rename, quotas
│   │       ├── hash.rs                    streaming SHA-256
│   │       ├── safe_name.rs               filename sanitisation, reserved names
│   │       ├── sniff.rs                   MIME sniffing, executable detection
│   │       ├── thumbs.rs                  thumbnail generation (image crate, size-limited)
│   │       └── error.rs
│   │
│   ├── qtonz-core/                        Composition root used by both the Tauri app and the CLI.
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── app.rs                     AppCore: builds Store/Identity/Net/Sync/Files, runs lifecycle
│   │       ├── config.rs                  config.json load/save/merge with policy; paths per OS
│   │       ├── bus.rs                     CoreEvent broadcast (to UI + internal)
│   │       ├── api/                       High-level operations the UI calls (one file per area)
│   │       │   ├── mod.rs
│   │       │   ├── session.rs             first-run, create org, join org, profile
│   │       │   ├── conversations.rs
│   │       │   ├── messages.rs            send/edit/delete/react/read/search/star
│   │       │   ├── groups.rs
│   │       │   ├── files.rs
│   │       │   ├── network.rs             interfaces, discovery config, peers, manual peers, test connection
│   │       │   ├── diagnostics.rs         run tests, export ZIP
│   │       │   ├── admin.rs               enrollment approvals, revoke, directory, policy publish, org key
│   │       │   └── presence.rs
│   │       ├── platform/
│   │       │   ├── mod.rs                 trait Platform + cfg-gated impls
│   │       │   ├── windows.rs             firewall rule check (netsh), credential manager hints, paths
│   │       │   ├── macos.rs               local-network permission hints, keychain, paths
│   │       │   ├── linux.rs               ufw/firewalld detection, secret service, paths
│   │       │   └── idle.rs                system idle time
│   │       └── error.rs
│   │
│   └── qtonz-cli/                         Headless peer for tests/diagnostics (same stack, no window).
│       ├── Cargo.toml
│       └── src/
│           ├── main.rs                    `qtonz-cli run --data-dir … --port …`, `discover`, `diag`, `send`, `tail`
│           └── commands/…
│
├── src-tauri/                             Tauri 2 desktop shell.
│   ├── Cargo.toml
│   ├── build.rs
│   ├── tauri.conf.json                    windows/bundle config, CSP, updater (optional endpoint), identifiers
│   ├── capabilities/
│   │   └── default.json                   Tauri 2 permission capabilities (fs scope = attachments dir, shell open, notification, autostart, dialog)
│   ├── icons/                             app icons (all sizes, generated by `tauri icon`)
│   ├── installer/
│   │   ├── windows/hooks.nsh              NSIS: add/remove Windows Firewall rules for the EXE
│   │   ├── macos/Info.plist.patch         NSLocalNetworkUsageDescription, NSBonjourServices (not used), background
│   │   └── linux/postinst                 prints firewall instructions; does NOT change firewall
│   └── src/
│       ├── main.rs                        tauri::Builder, plugins, single-instance, tray, setup → AppCore::start
│       ├── state.rs                       managed AppCore handle
│       ├── events.rs                      CoreEvent → window.emit("core://…")
│       ├── tray.rs                        tray icon + menu (status, open, quit)
│       ├── notifications.rs               native notifications with DND respect
│       └── commands/                      #[tauri::command] thin wrappers over qtonz-core::api
│           ├── mod.rs
│           ├── session.rs
│           ├── conversations.rs
│           ├── messages.rs
│           ├── groups.rs
│           ├── files.rs
│           ├── network.rs
│           ├── diagnostics.rs
│           ├── admin.rs
│           └── settings.rs
│
├── src/                                   React + TypeScript frontend (Vite).
│   ├── main.tsx
│   ├── App.tsx                            router + layout shell (sidebar / content / right pane)
│   ├── index.css                          Tailwind base + CSS variables (light/dark), glass utilities
│   ├── vite-env.d.ts
│   ├── lib/
│   │   ├── ipc.ts                         typed invoke() wrappers (one function per Tauri command)
│   │   ├── events.ts                      listen("core://…") → store dispatch
│   │   ├── types.ts                       shared TS types mirroring qtonz-core API structs (generated via ts-rs)
│   │   ├── format.ts                      dates, sizes, fingerprints
│   │   └── theme.ts                       theme switching, system preference
│   ├── stores/                            zustand
│   │   ├── session.ts                     identity, enrollment state, profile
│   │   ├── conversations.ts
│   │   ├── messages.ts                    per-conversation pages, pending states
│   │   ├── peers.ts                       devices, presence, unknown devices
│   │   ├── network.ts                     interfaces, discovery config, status indicator
│   │   ├── transfers.ts
│   │   ├── admin.ts                       pending enrollments, policy versions, acks
│   │   └── ui.ts                          theme, active view, panels
│   ├── components/
│   │   ├── layout/
│   │   │   ├── Sidebar.tsx                transparent glass sidebar: nav + conversation list
│   │   │   ├── NavRail.tsx                All / Unread / Starred / DMs / Groups / Departments / Devices / Network / Profile
│   │   │   ├── NetworkStatusBar.tsx       "Connected to LAN · 12 peers · Discovery active · 2 pending · 1 transfer"
│   │   │   └── TitleBar.tsx               custom window controls (macOS traffic lights aware)
│   │   ├── chat/
│   │   │   ├── ConversationList.tsx / ConversationItem.tsx
│   │   │   ├── MessageList.tsx            virtualized, day separators, unread divider
│   │   │   ├── MessageBubble.tsx          text, reply quote, reactions, receipts (clock / ✓ / ✓✓), edited mark
│   │   │   ├── Composer.tsx               input, emoji picker, attach, mentions autocomplete, typing emit
│   │   │   ├── AttachmentCard.tsx         preview, progress, retry/cancel, open/show-in-folder
│   │   │   ├── ReactionBar.tsx
│   │   │   ├── ReplyPreview.tsx
│   │   │   ├── TypingIndicator.tsx
│   │   │   └── SearchPanel.tsx
│   │   ├── groups/
│   │   │   ├── GroupInfoPane.tsx          members, roles, permissions, image, description
│   │   │   ├── CreateGroupDialog.tsx
│   │   │   └── MemberPicker.tsx
│   │   ├── people/
│   │   │   ├── DirectoryView.tsx          employees by department with presence
│   │   │   ├── Avatar.tsx / PresenceDot.tsx
│   │   │   └── ProfileView.tsx
│   │   ├── network/
│   │   │   ├── NetworkDevicesView.tsx     discovered/connected/unknown devices, last seen, addresses
│   │   │   ├── NetworkSettingsView.tsx    tabs: Interfaces · Discovery · Peers · Diagnostics
│   │   │   ├── InterfacesTable.tsx
│   │   │   ├── DiscoveryConfigForm.tsx    toggles, ports, interval, broadcast targets editor
│   │   │   ├── ManualPeersTable.tsx       add/remove/test
│   │   │   ├── DiagnosticsPanel.tsx       run tests, live counters, connection log, export
│   │   │   └── PortsLockedBadge.tsx       "Set by administrator"
│   │   ├── admin/
│   │   │   ├── AdminView.tsx              tabs below
│   │   │   ├── PendingDevices.tsx         enrollment requests, SAS compare, approve/reject form
│   │   │   ├── EmployeesTable.tsx         enroll (pre-auth token), deactivate, edit dept/designation
│   │   │   ├── DevicesTable.tsx           revoke, view authorizations
│   │   │   ├── DepartmentsEditor.tsx
│   │   │   ├── PolicyEditor.tsx           ports, discovery, broadcast targets, seed peers, limits → Publish
│   │   │   ├── PropagationStatus.tsx      per-device version/ack matrix (local vs synced)
│   │   │   ├── OrgKeyPanel.tsx            export/import signing key, admin devices
│   │   │   └── SecurityLog.tsx            audit viewer
│   │   ├── onboarding/
│   │   │   ├── FirstRun.tsx               Create org / Join org
│   │   │   ├── CreateOrgWizard.tsx        org name, admin profile, key export (forced)
│   │   │   ├── JoinOrgWizard.tsx          profile, find admin (auto/manual), SAS display, waiting
│   │   │   └── PermissionsHelp.tsx        OS-specific firewall / local-network guidance
│   │   └── ui/                            primitives: Button, Input, Toggle, Dialog, Tooltip, Tabs, GlassPanel, Badge, Spinner
│   ├── views/                             route-level compositions of components
│   │   ├── MessagesView.tsx (All/Unread/Starred/DMs/Groups filters)
│   │   ├── DepartmentsView.tsx
│   │   ├── NetworkDevicesPage.tsx
│   │   ├── NetworkSettingsPage.tsx
│   │   ├── ProfilePage.tsx
│   │   └── AdminPage.tsx
│   └── assets/                            logo, illustration SVGs, notification sound
│
├── public/
├── index.html
├── package.json
├── package-lock.json
├── tsconfig.json / tsconfig.node.json
├── vite.config.ts
├── tailwind.config.ts
├── postcss.config.js
├── .eslintrc.cjs / .prettierrc
│
├── tests/                                 Cross-process integration tests (real sockets, real machines/VMs)
│   ├── README.md                          how to run the two-peer and multi-VLAN suites
│   ├── two_peers_localhost.rs             spawns two qtonz-cli on 127.0.0.1 with different ports: discover (unicast), pair, message, file, reconnect
│   ├── scenarios/                         shell/PowerShell scripts for the 18 spec scenarios on lab machines
│   │   ├── 01-two-windows-same-vlan.ps1
│   │   ├── 04-different-vlans.md
│   │   ├── 08-cable-disconnected.md
│   │   └── …
│   └── fixtures/                          sample config.json files per lab VLAN
│
└── scripts/
    ├── dev.ps1 / dev.sh                   `npm run tauri dev` with env
    ├── gen-types.ps1 / gen-types.sh       ts-rs export → src/lib/types.ts
    ├── firewall-windows.ps1               manual rule add/remove for dev machines
    └── release-notes.md
```

## Build & run commands (defined in Phase 2; listed here for completeness)

```bash
# prerequisites: Rust stable, Node 20 LTS, Tauri 2 prerequisites per OS
npm install
npm run tauri dev                 # dev build with hot reload
cargo test --workspace            # Rust unit + localhost integration tests
npm run lint && npm run typecheck
npm run tauri build               # native installer for the current OS
cargo run -p qtonz-cli -- run --data-dir ./tmp/peerA --msg-port 47021 --file-port 47022 --disc-port 47020
```

## Naming conventions

- Rust: crates `qtonz-*`, modules snake_case, types CamelCase, ids as newtypes.
- Tauri commands: `area_verb` (`messages_send`, `network_test_peer`); events `core://area/name`.
- TS: files PascalCase for components, camelCase elsewhere; types generated from Rust via `ts-rs` to avoid drift.
- SQL: snake_case, `_ms` suffix for epoch-millis, `_id` BLOB ids.
