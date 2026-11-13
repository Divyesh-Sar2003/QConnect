# QTONZ CONNECT — System Architecture

**Project:** QTONZ CONNECT — Decentralized P2P LAN Messenger
**Company:** Qtonz Infosoft Pvt Ltd
**Document:** 01 of 07 (Phase 1 deliverable)
**Status:** DRAFT — awaiting approval before implementation

---

## 1. Design goals and non-goals

### Goals

| # | Goal | How the architecture meets it |
|---|------|-------------------------------|
| G1 | No central messaging server, cloud, central DB, or always-on admin PC | Every installation runs the full stack: discovery, listener, storage, sync. No role is privileged for *availability*; only the *organization signing key* is privileged for *authorization*, and the key is a file, not a running service. |
| G2 | Works with no internet | All traffic is LAN unicast/broadcast. No DNS, NTP, or external endpoints are required at runtime. |
| G3 | Every PC is both server and client | Each instance binds a TCP listener (messaging + files) and a UDP listener (discovery), and also dials out. |
| G4 | Multi-VLAN office network | Layered discovery: per-interface broadcast → configured directed broadcasts → router UDP helper → manual peers → peer cache → authenticated peer exchange (gossip). |
| G5 | Secure by default | Mutual TLS 1.3 with pinned Ed25519 device keys, admin-signed device authorizations, signed message events, replay protection, audit log. |
| G6 | Survives reconnects without losing or duplicating messages | Event-sourced message log, per-author sequence numbers, idempotent apply, persistent outbound queue. |
| G7 | Windows 10/11, macOS (Intel + Apple Silicon), Ubuntu | Tauri 2 + Rust; all crates chosen are cross-platform; OS-specific code isolated in one `platform` module. |

### Explicit non-goals (v1)

- Internet / WAN / NAT traversal. The product is an office LAN tool.
- End-to-end encryption *beyond* transport TLS (messages are encrypted hop-by-hop between authenticated devices; relayed group messages are signed, not encrypted for a specific reader). See `05-security-model.md` §9 for why and what it means.
- Voice / video calls.
- Mobile clients.

---

## 2. High-level topology

```
                 ┌──────────────── Office LAN (VLAN 10) ────────────────┐
                 │                                                       │
   ┌─────────────┴─────────────┐                 ┌─────────────┴─────────────┐
   │  Employee PC A (Windows)  │◄── TLS 37021 ──►│  Employee PC B (macOS)    │
   │  ─ UDP 37020 discovery    │◄── TLS 37022 ──►│  ─ UDP 37020 discovery    │
   │  ─ TCP 37021 messaging    │                 │  ─ TCP 37021 messaging    │
   │  ─ TCP 37022 files        │                 │  ─ TCP 37022 files        │
   │  ─ SQLite (local)         │                 │  ─ SQLite (local)         │
   └─────────────┬─────────────┘                 └─────────────┬─────────────┘
                 │  broadcast 192.168.10.255                    │
                 └──────────────────────┬──────────────────────┘
                                        │ L3 router / core switch
                                        │ (unicast routed between VLANs;
                                        │  broadcast NOT forwarded unless
                                        │  ip helper / directed-bcast enabled)
                 ┌──────────────────────┴──────────────────────┐
                 │  broadcast 192.168.20.255                    │
   ┌─────────────┴─────────────┐                 ┌─────────────┴─────────────┐
   │  Employee PC C (Ubuntu)   │◄── TLS 37021 ──►│  Admin PC D (Windows)     │
   │  learned about A via      │                 │  holds Org Signing Key    │
   │  peer exchange from D     │                 │  (NOT required to be on)  │
   └───────────────────────────┘                 └───────────────────────────┘
                 Office LAN (VLAN 20)
```

Key properties:

- **Full mesh of authenticated connections.** Each device keeps one TLS connection to every other *reachable, authorized* device. For an office of 20–150 PCs this is cheap (one idle TCP socket each, 15-second heartbeat).
- **Any device can relay knowledge, nobody must.** Peer addresses (discovery), group history (sync), and admin policies (authorization) are all gossiped over authenticated connections. If PC D (admin) is off, A, B, C still find each other and message normally; they simply cannot *enroll new devices* until an admin device is on.
- **Admin is a key, not a server.** Administrative authority = possession of the Organization Signing Key. It lives on one or more admin devices (exportable, encrypted). An admin device being offline never affects messaging.

---

## 3. Process architecture of one installation

```
┌──────────────────────────────── Tauri 2 Desktop App ─────────────────────────────────┐
│                                                                                       │
│  ┌──────────────────── WebView (React + TypeScript + Tailwind) ───────────────────┐  │
│  │  Views: Messages · Unread · Starred · DMs · Groups · Departments ·              │  │
│  │         Network Devices · Network Settings · Diagnostics · Profile · Admin      │  │
│  │  State: zustand stores fed by Tauri events; commands via @tauri-apps/api        │  │
│  └───────────────────────────────▲──────────────────────────┬─────────────────────┘  │
│                    Tauri events  │                          │ Tauri commands (IPC)    │
│                                  │                          ▼                         │
│  ┌───────────────────────── Rust Core (src-tauri / crates) ─────────────────────────┐ │
│  │                                                                                  │ │
│  │  app::commands  ──►  AppCore (facade, owns all services, tokio runtime)          │ │
│  │                                                                                  │ │
│  │   ┌────────────┐  ┌──────────────┐  ┌─────────────┐  ┌───────────┐  ┌────────┐  │ │
│  │   │ Discovery  │  │ Peer Manager │  │ Sync Engine │  │ File Xfer │  │ Admin/ │  │ │
│  │   │ Engine     │─►│ (TLS conns,  │◄►│ (events,    │  │ Service   │  │ Policy │  │ │
│  │   │ UDP 37020  │  │ handshake,   │  │ queues,     │  │ TCP 37022 │  │ Engine │  │ │
│  │   │ ifaces,    │  │ heartbeat,   │  │ frontiers)  │  │           │  │        │  │ │
│  │   │ relay/PEX) │  │ TCP 37021)   │  │             │  │           │  │        │  │ │
│  │   └─────┬──────┘  └──────┬───────┘  └──────┬──────┘  └─────┬─────┘  └───┬────┘  │ │
│  │         │                │                 │               │            │       │ │
│  │   ┌─────▼────────────────▼─────────────────▼───────────────▼────────────▼────┐  │ │
│  │   │  Identity & Crypto (Ed25519 device key, org authority, TLS certs, SAS)   │  │ │
│  │   └───────────────────────────────────┬──────────────────────────────────────┘  │ │
│  │   ┌───────────────────────────────────▼──────────────────────────────────────┐  │ │
│  │   │  Store (SQLite via rusqlite, migrations, repositories, backup)           │  │ │
│  │   └──────────────────────────────────────────────────────────────────────────┘  │ │
│  │   ┌──────────────────────────────────────────────────────────────────────────┐  │ │
│  │   │  Platform (keychain, notifications, autostart, firewall hints, paths)    │  │ │
│  │   └──────────────────────────────────────────────────────────────────────────┘  │ │
│  └──────────────────────────────────────────────────────────────────────────────────┘ │
└───────────────────────────────────────────────────────────────────────────────────────┘
```

### 3.1 Module responsibilities

| Module (Rust crate) | Responsibility | Depends on |
|---|---|---|
| `qtonz-proto` | Wire types for discovery packets, control frames, events, file protocol; CBOR (de)serialization; protocol version constants. Pure data, no I/O. | serde, ciborium |
| `qtonz-identity` | Device keypair (Ed25519), device ID derivation, self-signed TLS cert generation (rcgen), organization authority (org key, device authorization certificates, revocation lists, policy bundles), signature helpers, SAS code derivation, encrypted key export/import (Argon2id + XChaCha20-Poly1305). | ed25519-dalek, rcgen, rustls-pki-types, argon2, chacha20poly1305 |
| `qtonz-store` | SQLite schema + migrations, repositories (users, devices, peers, conversations, events, messages, receipts, attachments, groups, settings, sync queue, audit log), backup/restore. | rusqlite (bundled), refinery-style embedded migrations |
| `qtonz-net` | Interface enumeration, UDP discovery engine (broadcast/listen/relay), TLS peer transport (listener + dialer), connection manager, handshake/authentication, heartbeat, framing, peer exchange, diagnostics probes. | tokio, socket2, netdev, rustls, tokio-rustls |
| `qtonz-sync` | Event log, Lamport clocks, per-author sequence frontiers, outbound queue, delivery/read receipts, conflict rules, group membership state machine, presence. | qtonz-proto, qtonz-store, qtonz-net |
| `qtonz-files` | Chunked file transfer over TCP 37022, resume, SHA-256 verification, size limits, safe filenames, thumbnails. | tokio, sha2, image |
| `qtonz-core` | `AppCore` facade that wires everything, config loading, service lifecycle, event bus to the UI. | all above |
| `qtonz-cli` | Headless binary using `qtonz-core` for automated tests on Ubuntu/mac VMs and for network diagnostics without a GUI. **Not a server** — it is the same peer stack without a window. | qtonz-core |
| `src-tauri` (app) | Tauri commands/events, tray, notifications, autostart, updater hook, window management. | qtonz-core, tauri 2 |
| `src/` (frontend) | React UI. | @tauri-apps/api |

The split into crates is deliberate: `qtonz-net`, `qtonz-sync`, and `qtonz-store` are testable with `cargo test` and with two real `qtonz-cli` processes on two real machines, without a GUI. No mock peers are used anywhere in production code.

### 3.2 Runtime model

- One multi-threaded **tokio** runtime owned by `AppCore`, started when the Tauri app launches (`setup` hook), shut down gracefully on exit (sends `BYE` frames, flushes DB).
- Services communicate over `tokio::sync::mpsc`/`broadcast` channels; an internal **`CoreEvent`** bus fans out to (a) other services and (b) the Tauri event emitter for the UI.
- SQLite is accessed from a dedicated blocking thread pool via `tokio::task::spawn_blocking`; a single writer connection + WAL mode; readers may use a small pool.
- All network I/O is native Rust (tokio sockets). The WebView never opens a socket.

### 3.3 Data flow example — sending a DM

```
UI: user hits Enter
 └─► invoke("send_message", {conversation_id, body, reply_to})
      └─► AppCore → SyncEngine::author_event(MessageCreated)
            ├─► assign id (UUIDv7), lamport = max(local, seen)+1, seq = next for (conv, my device)
            ├─► sign event with device key
            ├─► Store: insert into events + materialize into messages (status = pending)
            ├─► Store: insert sync_queue rows for every target device
            │      (recipient's devices + my other devices)
            ├─► emit CoreEvent::MessageAppended → UI shows bubble with "clock" icon
            └─► for each target device currently connected:
                   PeerManager::send(device_id, Frame::Events[event])
                     ◄─ peer replies Frame::Ack{event_ids}
                          └─► Store: delete sync_queue row; receipt(delivered)
                               └─► emit CoreEvent::ReceiptUpdated → UI shows "✓"
      offline targets keep their sync_queue rows; drained on next successful handshake.
```

### 3.4 Startup sequence

1. Load `config.json` (ports, discovery toggles, broadcast targets, manual peers) from the app data dir.
2. Open SQLite, run pending migrations, create a rolling backup if the last backup is > 24 h old.
3. Load or create device identity. If none: show **First Run** (Create Organization *or* Join Organization).
4. Build TLS config (own cert from device key; verifier pins against `trusted_peers`).
5. Bind TCP 37021 and 37022 (configured). If bind fails → surface in UI (port conflict / firewall).
6. Bind UDP 37020 with `SO_REUSEADDR` + `SO_BROADCAST`; enumerate interfaces.
7. Start discovery (burst of 3 announces at 0 s / 1 s / 3 s, then every N s), load peer cache, and dial cached + manual peers in parallel (bounded concurrency 16).
8. On each successful handshake: exchange sync frontiers, drain outbound queue, exchange peer lists (if relay enabled), exchange policy/revocation versions.
9. Emit `NetworkStatus` to UI continuously (interfaces, peers online, pending, transfers).

---

## 4. Identities and roles (summary; detail in `05-security-model.md`)

| Entity | Identifier | Key material | Created by |
|---|---|---|---|
| Organization | `org_id` = SHA-256(org public key) | Ed25519 Organization Signing Key | First admin on first run ("Create Organization") |
| Employee | `employee_id` (e.g. `QT-0042`, admin-assigned) | none directly; bound to devices via authorization certs | Admin |
| Device | `device_id` = SHA-256(device public key), shown as 16-hex-group fingerprint | Ed25519 device key, generated locally, never leaves the device | The device itself on install |
| Device Authorization | `auth_cert` (CBOR, signed by org key) binds `device_id ↔ employee_id ↔ roles ↔ serial` | signature | Admin device, during enrollment approval |

Trust rule: **A device is a peer only if it presents a TLS certificate whose public key hashes to a `device_id` that appears in a valid, non-revoked Device Authorization signed by our organization key.** Discovery packets are hints only.

---

## 5. Configuration and storage locations

| Item | Windows | macOS | Linux |
|---|---|---|---|
| App data | `%APPDATA%\Qtonz\Connect\` | `~/Library/Application Support/com.qtonz.connect/` | `~/.local/share/qtonz-connect/` |
| Database | `<appdata>/data/qtonz.db` (+ `-wal`, `-shm`) | same | same |
| Backups | `<appdata>/backups/qtonz-YYYYMMDD-HHMM.db` (keep 7) | same | same |
| Attachments | `<appdata>/attachments/<conversation_id>/<attachment_id>/<safe_name>` | same | same |
| Config | `<appdata>/config.json` | same | same |
| Logs | `<appdata>/logs/qtonz.log` (daily rotation, 14 days) | same | same |
| Device private key | Encrypted file `<appdata>/identity/device.key.enc`; wrapping key in **Windows Credential Manager** | wrapping key in **macOS Keychain** | wrapping key in **Secret Service (libsecret)**; fallback passphrase |
| Org signing key (admins only) | same scheme as device key, separate entry | same | same |

Default ports (all configurable in Network Settings and by admin policy):

| Purpose | Protocol | Default |
|---|---|---|
| Discovery | UDP | 37020 |
| Messaging / control | TCP + TLS 1.3 | 37021 |
| File transfer | TCP + TLS 1.3 | 37022 |

---

## 6. Technology stack and crate choices

### Rust

| Concern | Crate | Reason |
|---|---|---|
| Async runtime | `tokio` (full) | Standard; multi-platform |
| TLS | `rustls` + `tokio-rustls` + `rustls-pki-types` | Pure Rust, TLS 1.3, custom verifiers for key pinning, no OpenSSL packaging pain on Windows/macOS |
| Certificates | `rcgen` | Generate self-signed X.509 from Ed25519 key |
| Signatures | `ed25519-dalek` v2 | Device & org identity |
| Hashing | `sha2` | device_id, file integrity |
| AEAD for key-at-rest | `chacha20poly1305` | Encrypt private keys & exports |
| Password KDF | `argon2` (Argon2id) | Key export passphrase / optional local lock |
| OS keychain | `keyring` v3 | Windows Credential Manager, macOS Keychain, Linux Secret Service |
| Sockets | `socket2` | `SO_BROADCAST`, `SO_REUSEADDR`, bind-to-interface, TTL |
| Interfaces | `netdev` | Name, type, IPv4 + netmask, gateway, flags — cross-platform |
| Serialization | `serde` + `ciborium` (CBOR) | Compact binary, schema-evolvable (map keys), simple |
| IDs | `uuid` (v7) | Time-ordered unique IDs for events, conversations, attachments |
| Database | `rusqlite` (`bundled`, `backup`) | SQLite statically linked; identical on all OS |
| Migrations | embedded SQL files + `rusqlite_migration` | Versioned, forward-only |
| Logging | `tracing` + `tracing-appender` | Structured logs; exported by diagnostics |
| Images | `image` | Thumbnails for image attachments |
| MIME | `mime_guess` + `infer` | Extension + magic-byte sniffing for safe file handling |
| Desktop | `tauri` 2, plugins: `notification`, `autostart`, `dialog`, `fs` (scoped), `updater`, `single-instance`, `window-state` | |

### Frontend

| Concern | Choice |
|---|---|
| Framework | React 18 + TypeScript 5, Vite 5 |
| Styling | Tailwind CSS 3 with CSS variables for light/dark; glassmorphism utilities |
| State | zustand (slices: session, conversations, messages, peers, network, transfers, admin) |
| Routing | react-router v6 (in-app views) |
| Icons | lucide-react |
| Animation | framer-motion |
| Virtualized lists | @tanstack/react-virtual (long message history) |
| Emoji | emoji-mart |
| IPC | `@tauri-apps/api` `invoke` + `listen` |

---

## 7. Cross-platform concerns (handled in `qtonz-core::platform`)

| Concern | Windows | macOS | Ubuntu |
|---|---|---|---|
| Inbound firewall | NSIS installer hook adds rules for the app EXE (UDP 37020, TCP 37021–37022) via `netsh advfirewall`; app re-checks at start and offers a one-click elevated fix | macOS 14+/15 prompts for **Local Network** access on first broadcast; app explains it in First Run; `NSLocalNetworkUsageDescription` in Info.plist | Detect `ufw`/`firewalld`; show copyable commands (`sudo ufw allow 37020/udp` etc.). `.deb` postinst does **not** modify firewall silently |
| Notifications | WinRT toast via tauri-plugin-notification | UNUserNotificationCenter | libnotify |
| Autostart | Registry Run key (plugin) | Login Item (plugin) | `~/.config/autostart/*.desktop` (plugin) |
| Background networking | Window close → tray; sockets keep running | Same; app continues when window hidden | Same (tray requires AppIndicator on GNOME) |
| Secure storage | Credential Manager | Keychain | Secret Service; fallback passphrase prompt if no keyring daemon |
| Sleep/wake | Listen for resume → re-enumerate interfaces, re-announce, redial | Same | Same |
| Updates | Tauri updater pointed at an **internal** HTTP(S) share or file share chosen by admin (optional; no internet required) | same | same (AppImage/deb) |

None of the above introduces a server dependency. The update endpoint is optional and can be any internal web share; without it, IT distributes installers manually.

---

## 8. Capacity and performance envelope (design targets)

| Metric | Target |
|---|---|
| Devices in one organization | up to 300 (full mesh = ≤ 299 idle TCP connections per device; ~45 KB/s heartbeat traffic total at 300 peers; well within LAN budget) |
| Discovery traffic | 1 announce (~200 B) per interface per 10 s per device → 300 devices ≈ 6 KB/s per subnet |
| Message latency, same VLAN | < 100 ms end-to-end |
| Reconnect after cable re-plug | < 5 s (interface watcher + immediate announce burst) |
| File transfer | limited by disk/NIC; 256 KiB chunks; resume at any 256 KiB boundary |
| SQLite size | 1 M events ≈ 500 MB incl. indexes; archival/purge policy per admin |

---

## 9. What the serverless model cannot do (stated plainly)

1. **Message history lives only on member devices.** If a sender's device is offline *and* no other member ever received the message, nobody can read it until that device returns. If that device's disk is lost, the message is gone forever. Group messages are resilient to this once at least one other member received them. (Detailed in `02-p2p-protocol.md` §8.)
2. **Admin policy is eventually consistent.** A revoked device keeps being trusted by any peer that has not yet received the new revocation list. The UI shows *which* devices have acknowledged each policy version; it never claims a disconnected device has.
3. **No "deliver when I'm offline" relay for DMs by default.** A DM from A to B when B is offline waits in A's queue. Optional: A's *other* devices and B's *other* devices also store it, so if the employee has two devices the DM reaches them when either is online. We do not route DM content via third-party employees' devices (privacy).
4. **Cross-VLAN requires network cooperation.** Unicast TCP between VLANs must be allowed on 37021/37022 by the router/firewall. Broadcast discovery across VLANs requires either directed-broadcast or UDP helper on the router, or one manual/cached peer per VLAN after which peer exchange does the rest.

---

## 10. Document map

| File | Contents |
|---|---|
| `01-system-architecture.md` | This document |
| `02-p2p-protocol.md` | Transport, framing, handshake, control frames, event model, synchronization & recovery, presence, file protocol |
| `03-discovery-and-multi-vlan.md` | Interface detection, UDP packet format, broadcast strategy, relay/peer exchange, manual peers, cache, diagnostics |
| `04-database-schema.md` | Full SQLite DDL, indexes, migration policy, backup |
| `05-security-model.md` | Identities, enrollment & pairing, TLS pinning, authorization, revocation, replay protection, rate limiting, safe files, audit, limitations |
| `06-project-structure.md` | Complete folder tree with per-file purpose |
| `07-development-roadmap.md` | 12 phases with deliverables, build commands, test procedures |
