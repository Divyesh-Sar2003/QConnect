# Tests

## Unit and crate-level tests

```bash
cargo test --workspace --exclude qtonz-connect
```

Phase 2 coverage:

| Crate | What is tested |
|---|---|
| `qtonz-proto` | CBOR forward compatibility, 32-byte id encoding (bytes in CBOR, hex in JSON), deterministic DM ids, QDP announce/relay round-trip and 512-byte budget, signing-bytes exclusion, garbage rejection, frame codec (multi-frame, partial, oversized, unknown type) |
| `qtonz-net` | Netmask/broadcast math for /8, /22, /24, /25, /30, /32; interface classification (Ethernet/Wi-Fi/virtual/loopback incl. Windows and Linux naming); eligibility rules (auto/manual/disabled/virtual); change detection; real enumeration on the host; watcher lifecycle; config validation and JSON round-trip |
| `qtonz-core` | Default config creation, atomic save, corrupt-file handling, AppCore start → invalid update rejected → valid update persisted and broadcast on the bus |

Running `cargo test` also regenerates the ts-rs TypeScript bindings into each crate's `bindings/` folder (ignored by git) for cross-checking `src/lib/types.ts`.

Phase 3 coverage:

| Crate | What is tested |
|---|---|
| `qtonz-identity` | Ed25519 sign/verify, device-id derivation, key file create/reload/corruption; announce verification rejects tampering, wrong device id, short key, signature by another key |
| `qtonz-store` | Full schema (migration 0001, FTS5 included) applies on file and in memory; downgrade guard; identity row create/update/mismatch; address upsert/order/attempt tracking/prune; unknown-device upsert/merge/remove; connection log insert/trim |
| `qtonz-net::discovery` | Packet classification (valid, own echo, malformed, bad signature, foreign org, incompatible version, reply/relay/probe semantics, relay origin address), per-IP rate limiter, relay interface rule, target-set construction and toggles, jitter bounds, two socket sets sharing a port, **two real engines discovering each other over loopback unicast**, port change rebinding, stop idempotence |
| `qtonz-core` | AppCore start creates key + database, discovery active, invalid update rejected, config change renames the device and stops/starts the engine, BOM-prefixed config tolerated |

Phase 5 coverage:

| Crate | What is tested |
|---|---|
| `qtonz-identity` | Seal/open with tamper and wrong-key rejection; keystore file fallback; device key persistence and legacy-file migration; org key save/load, serial allocation, Argon2id export/import, wrong passphrase, partitioned serials; authorization issue/verify/tamper/expiry/wrong org; signed document verify, relabel and wrong-org rejection; SAS determinism and session binding; pre-auth tokens; certificate carries the device key |
| `qtonz-store` | Membership set/clear; users and departments with pruning; devices with status, local block surviving directory refresh, missing-from-directory revocation; policy documents (idempotent insert, latest), revocations, acknowledgements never lowering, enrollment requests; audit log |
| `qtonz-net::transport` | TLS: trusted pair with matching exporters, unknown client refused unless enrollment is open; handshake: mutual Established, unknown client Restricted, HELLO replayed under another exporter rejected; manager: two managers connect, exchange a frame, keep exactly one connection, observe BYE and reconnect; untrusted dialer refused at TLS |
| `qtonz-core` | Authenticator: authorized HELLO round trip, learned authorization, replay, id mismatch, revocation, unenrolled → Restricted, foreign organization; **end to end**: create organization → join with SAS (same code on both sides) → approve → both sides connected over TLS → directory v2 on the new device → revoke → link dropped within 2 s, no reconnect, audit trail present |

Phase 10 coverage:

| Crate | What is tested |
|---|---|
| `qtonz-core` | Three devices: policy published with one device off → propagation view shows it behind, then current after it restarts; policy networks (invalid entries skipped) and seed peers (`host`, `host:port`) in the effective discovery settings while the device's own configuration is unchanged; application policy values readable on a member; administrator reads a member's log; a member asking for the administrator's log is refused; the read is recorded on the device that was read, with the reader's employee id; department in use not removable, empty one removable; deactivated employee disconnected from the administrator and from another member and kept out; diagnostics report has every section, a non-zero database size and no passphrase |
| `qtonz-cli` | The built binary starts, reads and writes configuration, refuses an invalid port without crashing, and lists every command group |

## Manual verification (Phase 10) — desktop app and a CLI peer on one PC

With the Phase 7 setup and the peer running (`tail`):

1. Administration ▸ Policy: enter two networks and two peers, Publish. Administration ▸ Propagation shows the peer at the new policy version.
2. On the peer: `qtonz-cli --data-dir .qtonz-dev/P diag report`, then look at `discovery.effective` in the file: the networks and peers are there.
3. Administration ▸ Devices: the peer shows "connected"; Log shows its security log, including `policy_applied` and, on a second read, `audit_read_by_admin`.

Done on 2026-11-14 as described. Still owed: five devices with one offline, the key import screen, more than one PC.

Phase 9 coverage:

| Crate | What is tested |
|---|---|
| `qtonz-files` | Safe names (paths stripped, unsafe characters, reserved device names, length with extension kept); executables by last extension; type from content (a PNG called `.txt`, a program called `.jpg`); blob import is content-addressed and idempotent, corruption on disk detected, a partial file is not a file and a wrong one is deleted. **Over TLS on loopback**: whole file, empty file, resume from the bytes on disk, cancel keeps the partial file and the next attempt finishes it, a corrupted copy detected and another holder used, refusal reasons, wrong size, untrusted device never reaches the authority, a different trusted device at the address refused, four simultaneous transfers (spec scenario 14) and seven at once queued behind the per-device limit |
| `qtonz-store` | Attachment states, serving rules (named by a live message of that conversation and present on disk), the same file in two messages stored once, deleted message ends access |
| `qtonz-core` | Three devices: file port self-test; document fetched on request and equal byte for byte under a safe name inside the attachment directory; image preview, dimensions and automatic download; a program not fetched automatically and refused on open; a non-member refused with `forbidden`; `not_found` after the message is deleted; damaged copy on the sender → file taken from another member; size limit from the policy |

## Manual verification (Phase 9) — desktop app and a CLI peer on one PC

With the Phase 7 setup (D for the app, P enrolled as QT-0002), app closed:

```powershell
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P send-file QT-0001 .\picture.png --caption "Latest screen" --serve 1
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P send-file QT-0001 .\plan.txt --serve 1
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P send-file QT-0001 .\invoice.pdf.exe --serve 1
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P tail          # terminal 1: Bob stays online and serves his files
$env:QTONZ_DATA_DIR = (Resolve-Path .qtonz-dev/D); npm run tauri dev   # terminal 2
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P files <conversation-id>   # after sending a file from the app
```

Done on 2026-11-14: the picture showed its preview and downloaded by itself; the document downloaded when its button was pressed; the program stayed "not downloaded" until asked for, then showed "Program or script: not opened from here" and opening it was refused; a picture sent from the app arrived on P as `local`.

Still owed: the file picker and drag-and-drop by hand, a 1 GB file, Windows ↔ macOS ↔ Ubuntu, two PCs, "Open" / "Show in folder".

Phase 8 coverage:

| Crate | What is tested |
|---|---|
| `qtonz-store` | Group state: membership periods, role at a Lamport value, member bounds (first joined, left for good), current members, ever-member lookup |
| `qtonz-sync::group` | Replay: creation, add/remove/roles, non-admin changes rejected, leaving allowed, a group never loses its last administrator, the last person may leave, two administrators removing each other concurrently, member-invite permission and its history, forged or missing creation |
| `qtonz-sync::engine` | Group delivery to every member device with delivered-some / delivered-all; refused changes not stored; history on join off (newcomer sees nothing earlier, also not from other members) and on; administrator deletes a member's message; nothing after removal reaches the removed member; relay through a third member including a rename; removal arriving after the removed member's messages rebuilds the view identically on all devices and keeps stars; an unknown group fetched by a partial offer, refused to a non-member; **four employees, 400 random steps × 3 seeds of messages, renames, additions, removals and role changes with link drops → identical members, name, log and view on every current member, always an administrator, nobody wrong about their own membership** |
| `qtonz-core` | Three enrolled devices over TLS in a star: group creation with validation, message relayed between two members that are not connected to each other, logs equal, members cannot administer, role handed on, rename seen through relay, change notices, mention notifies in a muted group and non-members are dropped from mentions, removal (former member keeps history, cannot send, receives nothing more), leaving |

## Manual verification (Phase 8) — desktop app and two CLI peers on one PC

As for Phase 7, with a third data directory `Q` (ports 47720–47722) enrolled as QT-0003. Let P talk to the administrator once more after Q is enrolled (`peers --seconds 6`) so that it has Q in its directory, then with the app closed:

```powershell
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P group create --name "Design Review" --member QT-0001 --member QT-0003 --share-history
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P group send <group-id> "Kickoff notes are ready."
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P tail      # terminal 1
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/Q tail      # terminal 2
$env:QTONZ_DATA_DIR = (Resolve-Path .qtonz-dev/D); npm run tauri dev   # terminal 3
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/Q group info <group-id>   # after changes in the app
```

Done on 2026-11-14: the group and its message appeared in the app on start; Q, which is connected only to the app, received the group through it; a message with `@Carol Design` picked from the suggestions reached both peers; after P made the app's user an administrator, the app renamed the group and removed QT-0003, and Q then reported "you are: not a member any more"; a second group created in the app reached both peers with its first message.

Still owed: several PCs, larger groups, two desktop apps in one group (typing, read ticks, notices on both screens).

Phase 7 coverage:

| Crate | What is tested |
|---|---|
| `qtonz-store` | Search: all words required, last word as prefix, newest first, snippet markers, one-conversation scope, Devanagari text, FTS operators typed by the user have no effect, edited text found and old text not, deleted messages never match; reply preview on the row; stars skip deleted messages; other side's read marker; mute and pin |
| `qtonz-core` | Two enrolled devices over TLS: notification content, none for own message / muted conversation / Do Not Disturb; presence change visible to the peer within 3 s, idle shows as away and does not override "busy", unknown presence refused, chosen presence survives a restart; typing event delivered and nothing added to the event log; search and stars local to one device; pin local; read receipt reaches the sender |

## Manual verification (Phase 7) — desktop app and a CLI peer on one PC

```powershell
# Two throw-away data directories: D for the desktop app (administrator), P for a CLI peer.
$env:QTONZ_NO_KEYCHAIN = "1"
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/D config set-ports --discovery 47320 --messaging 47321 --file 47322
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P config set-ports --discovery 47420 --messaging 47421 --file 47422
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/D org create --name "Qtonz Lab" --employee QT-0001 --display-name "Asha Admin" --passphrase "lab-passphrase-1"
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/D admin serve --auto-approve --seconds 20      # terminal 1 (lab only)
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P enroll 127.0.0.1 --admin-port 47321 --employee QT-0002 --name "Bob Dev"
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P send QT-0001 "Morning Asha"                  # queued: D is not running
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P tail                                         # terminal 1: Bob stays online
$env:QTONZ_DATA_DIR = (Resolve-Path .qtonz-dev/D); npm run tauri dev                           # terminal 2: the app as Asha
```

Done on 2026-11-13: the queued messages appeared in the app when it started; messages sent, replied to, reacted to, starred and edited in the app reached the CLI peer (`tail` printed them, the edit as "(edited)"); search highlighted the matched word; the starred list, the delete confirmation, the Departments page and both themes rendered correctly.

Still owed: two desktop apps on two machines (typing indicator and read ticks on screen, native notification toast, idle → away after 5 minutes), macOS and Ubuntu.

Phase 6 coverage:

| Crate | What is tested |
|---|---|
| `qtonz-store` | Migration 0002; event insert (duplicate, sequence conflict), frontiers with gaps, author counter and fast-forward; queue enqueue/due/retry/remove; DM creation, members and member devices; message insert, edit, delete, reaction tombstones, read markers, unread, receipts; backup create, prune and restore |
| `qtonz-sync` | DM delivery with ACK, receipt and unread; lost ACK → resend → no duplicate; both sides offline then one connect; tampered body, non-member author, impersonation and forked sequence refused; edit arriving before its message; only the author edits/deletes (refused events not stored); delete wins; reaction removal survives a replayed add; restore from empty state continues the sequence; **three devices (one employee with two), 600 random steps × 3 seeds with link drops and lost ACKs → identical logs and views, each message once, queues empty** |
| `qtonz-core` | Two enrolled devices over TLS: live delivery and receipt, read marker, reply, edit, edit by non-author refused, peer stopped → messages pending → peer restarted → delivered and logs equal, backup → restore → missing message returns and the sequence continues, another device's database refused |

## Manual verification (Phase 6) — one PC, two CLI instances

After the Phase 5 enrollment below (both instances stopped):

```bash
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P5B send QT-0001 "sent while A was offline"   # → queued
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P5B status                                    # → 1 pending message
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P5A tail --seconds 20                         # terminal 1
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P5B tail --seconds 15                         # terminal 2 → [pending] then [delivered_all]
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P5A dump                                      # conversation id
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P5A dump <conversation-id>                    # identical output on P5B
```

Done on 2026-11-13: two messages queued on B while A was not running, delivered when A started, 0 pending afterwards, identical two-event log on both sides.

Still owed: two machines; killing a process during a large transfer; three physical devices of two employees.

## Manual verification (Phase 5) — one PC, two CLI instances

```bash
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P5A org create --name "Qtonz Lab" --employee QT-0001 --display-name "Lab Admin" --passphrase "lab-passphrase-1"
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P5A admin serve --seconds 60 --auto-approve     # terminal 1 (lab only)
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P5B enroll 127.0.0.1 --admin-port 48021 --employee QT-0002 --name "Lab Member"
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P5B peers --seconds 10        # → 1 connected: Lab Admin (QT-0001)
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P5A admin revoke <B device id>
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/P5B peer test 127.0.0.1 --msg-port 48021   # → refused: revoked
```

(Each instance needs its own ports: `config set-ports --discovery 48020 --messaging 48021` etc.)

Still owed: the same flow between two machines and through the desktop UI on both; macOS and Ubuntu keychains; an administrator approving while the joining device is on another VLAN.

Phase 4 coverage:

| Crate | What is tested |
|---|---|
| `qtonz-net::transport` | HELLO + PEERS round trip between a real listener and dialer on loopback (events for PEX and the inbound record), refused port and non-QCP service detection, per-IP connection rate limit |
| `qtonz-net::transport::pex` | Stale-entry filtering and ordering; probe targets skip self, loopback, broadcast and unspecified addresses |
| `qtonz-net::discovery` | Reply attribution to targets (subnet beats limited broadcast; unicast and configured VLAN both credited) |
| `qtonz-core` | Two cores: Test Connection succeeds (TCP HELLO, unverified claim, signed UDP reply), both sides log the connection, the tested device appears in the list; refused port reported; port self-test on loopback; listener restarts on config change |

## Manual verification (Phase 4) — one PC, two CLI instances

```bash
# C listens on tcp 47021 / udp 47020; D tests it
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/C run --seconds 30
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/D peer test 127.0.0.1 --msg-port 47021 --discovery-port 47020
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/D diag ports
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/C connections
```

Still owed (needs two VLANs): scenarios 3, 4 and 6 — directed-broadcast target with no router support (expect 0 replies, shown per target), manual seed peer across VLANs followed by peer exchange, relay through a dual-homed host.

## Manual verification (Phase 3 exit criteria) — done on one PC with two CLI instances

```bash
# Scenario 1 (same VLAN, broadcast): two instances, both on 37020
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/A run --seconds 12      # terminal 1
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/B discover --seconds 6  # terminal 2
# → B lists Instance-A at the LAN address with source "direct"; A prints [seen] Instance-B.

# Scenario 5 (broadcast disabled, manual peer): different ports, pointing at each other
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/C config set-ports --discovery 47020
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/C config add-peer 127.0.0.1 --discovery-port 47021
cargo run -p qtonz-cli -- --data-dir .qtonz-dev/C config broadcast off
# (mirror for D with 47021 / 47020), then run C and `discover` on D → D lists Instance-C at 127.0.0.1.

cargo run -p qtonz-cli -- --data-dir .qtonz-dev/D diag loopback          # ok: true
```

One-PC caveat: when two instances share the same UDP port on one Windows host (`SO_REUSEADDR`), broadcasts reach both but a *unicast* reply is delivered to only one of the sockets, so `diag broadcast` may report 0 replies even though announces arrive. This does not happen between two machines or between instances on different ports (scenario 5).

Still owed (needs a second machine): scenario 1 across two physical PCs, scenario 10 (foreign organization on the same LAN), the 50-process soak.

## Manual verification (Phase 2 exit criteria)

1. `cargo run -p qtonz-cli -- ifaces` on Windows, macOS and Ubuntu lists every adapter with IPv4, mask, broadcast, gateway, up/down and eligibility; loopback and APIPA (169.254/16-only, down) adapters are never eligible.
2. `cargo run -p qtonz-cli -- ifaces --watch`, then unplug the cable / toggle Wi-Fi: a `[change]` block prints within 10 s with the interface now `down`, and again when it returns.
3. `npm run tauri dev`: the window opens; Network Settings ▸ Interfaces shows the same table as the CLI; the status bar reads "Connected to LAN · <ip>" and the port triple; Refresh re-enumerates; the Discovery tab saves changes to `config.json` and rejects invalid ports/CIDRs with field-level messages.
4. Closing the window hides it to the tray; the tray menu reopens or quits; launching a second instance focuses the first.

## Scenario scripts

`tests/scenarios/RESULTS.md` records each of the 18 specification scenarios: what was run, on what, and what is still open, with the procedure for the open ones.

Hostile-input tests for the network parsers (seeded, reproducible; more rounds with the variable):

```powershell
$env:QTONZ_FUZZ_ITERS = "30000000"; cargo test -p qtonz-proto --release --test robustness
```

Dependency audits: `cargo audit` (install once with `cargo install cargo-audit --locked`) and `npm audit`.
