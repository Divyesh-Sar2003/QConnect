# QTONZ CONNECT — Security Model

**Document:** 05 of 07 (Phase 1 deliverable)
**Status:** DRAFT — awaiting approval

Principle: **no custom cryptography**. Only standard primitives from audited Rust crates (RustCrypto, rustls/ring, dalek). Every protocol below composes existing primitives in well-understood ways.

---

## 1. Threat model

| Adversary | Capability | In scope? |
|---|---|---|
| Unauthorized device on the LAN (guest laptop, contractor, compromised IoT) | Can see broadcasts, send packets, connect to our ports | **Yes** — must not read, send, or join anything |
| Passive sniffer on the LAN (mirror port, rogue switch) | Reads all frames | **Yes** — must see only TLS ciphertext + discovery metadata |
| Active MITM / ARP spoofer | Can intercept and modify traffic between two PCs | **Yes** — must not be able to impersonate an authorized device or alter messages |
| Replay attacker | Records and re-sends frames | **Yes** |
| Former employee with a still-installed app | Holds a valid device key from before | **Yes** — revocation must propagate; stale peers must stop trusting |
| Malicious *authorized* employee | Can send any valid message, share any file, see what they are a member of | Partially — we enforce membership and roles; we cannot stop an insider from leaking what they legitimately received |
| Compromised employee PC (malware with user privileges) | Reads that device's DB and can extract its private key wrapping via the user's keychain session | **Out of scope** (device compromise = user compromise); mitigated by revocation and by the OS keychain requiring the user session |
| Network admin at the router | Can block, delay, drop | **Availability** only; cannot read or forge |
| Attacker who obtains the Organization Signing Key | Can authorize any device | **Catastrophic** — the key is protected like a CA key (§3.4) |

Discovery metadata (display name, employee id, device id, ports) is visible to anyone on the LAN. This is accepted for an internal office network and can be reduced by disabling `display_name` in announces via policy.

---

## 2. Cryptographic inventory

| Purpose | Primitive | Crate |
|---|---|---|
| Device identity & signatures | Ed25519 | `ed25519-dalek` 2.x |
| Organization authority signatures | Ed25519 | same |
| Identifiers | SHA-256 over raw public key | `sha2` |
| Transport | TLS 1.3, mutual, AEAD suites | `rustls` 0.23 + `tokio-rustls` |
| TLS certificates | Self-signed X.509 wrapping the Ed25519 key | `rcgen` |
| Channel binding | TLS exporter (RFC 5705 / TLS 1.3 exporter) | `rustls` `export_keying_material` |
| Key at rest | XChaCha20-Poly1305 with a 256-bit wrapping key | `chacha20poly1305` |
| Wrapping key storage | OS keychain | `keyring` 3.x (Credential Manager / Keychain / Secret Service) |
| Passphrase → key (exports, fallback lock) | Argon2id (m = 64 MiB, t = 3, p = 1; stored params) | `argon2` |
| Random | OS CSPRNG | `rand` / `getrandom` |
| File integrity | SHA-256 | `sha2` |
| Short Authentication String | HKDF-SHA256 → 6 decimal digits | `hkdf` |

---

## 3. Identities

### 3.1 Device identity

- On first run the app generates an Ed25519 keypair. `device_id = SHA-256(pubkey)` (32 bytes). Displayed as a fingerprint: `A1B2 C3D4 E5F6 …` (first 16 bytes, 8 groups) plus a 4-word mnemonic for easy reading.
- The private key is encrypted with a random 256-bit wrapping key (XChaCha20-Poly1305, nonce stored alongside) and written to `identity/device.key.enc`. The wrapping key goes in the OS keychain under service `com.qtonz.connect`, account `device-wrapping-key`.
- If no keychain is available (headless Linux without Secret Service), the user sets a local passphrase; the wrapping key is derived with Argon2id and the app prompts on start. This is the only place a password exists, and it is never transmitted.
- The private key **never leaves the device**. There is no key export for device keys; a new machine is a new device.

### 3.2 Organization identity

- "Create Organization" on the first admin's device generates the **Organization Signing Key** (Ed25519). `org_id = SHA-256(org pubkey)`. The org public key is embedded in every Device Authorization and in every policy document; every device learns it exactly once, during enrollment (§4), and pins it forever.
- The org private key is stored like the device key (separate keychain entry) and additionally **exported encrypted** by the admin during setup (`qtonz-org-key.qtk`, Argon2id passphrase) and kept offline. Losing all copies means no new devices can ever be enrolled and no policy can be changed — the setup wizard forces the export and shows the warning.
- Multiple admin devices: an admin imports the `.qtk` file on a second device (Admin ▸ Organization ▸ Import signing key). Alternatively, a lighter model where admins hold *delegated admin certificates* instead of the org key is listed as a Phase 10 stretch goal; v1 uses the direct model for simplicity and auditability (all policy documents carry `issued_by_device`).

### 3.3 Device Authorization (`auth_cert`)

```
DeviceAuthorization {
  1: version      : u8 = 1
  2: org_id       : bytes[32]
  3: org_pubkey   : bytes[32]
  4: serial       : u64            // monotonically increasing per org; revocation references it
  5: device_id    : bytes[32]
  6: device_pubkey: bytes[32]
  7: employee_id  : tstr
  8: display_name : tstr
  9: department_id: tstr
 10: designation  : tstr
 11: roles        : [tstr]          // ["employee"] or ["employee","admin"]
 12: device_name  : tstr
 13: platform     : tstr
 14: issued_ms    : u64
 15: expires_ms   : u64 | null      // policy default: null (no expiry) or 365 d
 16: issued_by    : bytes[32]       // admin device_id
 17: signature    : bytes[64]       // Ed25519(org key) over deterministic CBOR of 1..16
}
```

A device is **authorized** if: signature valid under the pinned org pubkey; `device_id == SHA-256(device_pubkey)`; not expired; `serial` ∉ current revocation list; `employee_id` not `deactivated` in the directory snapshot (if we hold one newer than the cert). Serials come from a counter in the admin device's DB; because two admin devices could issue concurrently, the serial space is partitioned: `serial = (admin_index << 48) | counter`, where `admin_index` is assigned when the org key is imported to a second admin device (stored in the exported `.qtk` metadata and incremented on each export).

### 3.4 Protecting the org key

- Never loaded into memory unless an admin action needs it (approve device, revoke, publish policy); zeroized after (`zeroize` crate).
- Admin UI actions that use it require the OS keychain to release the wrapping key (on macOS/Windows this means the user session is unlocked; optional policy `require_admin_passphrase` adds an Argon2id passphrase on top).
- Every use is written to `audit_log` (`category=admin`) with the resulting document version/serial.
- Rotation (compromise response) is **not** automated in v1: it means a new organization and re-enrollment of all devices. Documented as a known limitation.

---

## 4. Enrollment and pairing

Goal: a new device gets a `DeviceAuthorization` without any shared password, without anonymous access, and without a MITM being able to substitute keys.

### 4.1 Flow

```
New device N (employee)                           Admin device A (holds org key)
───────────────────────                           ─────────────────────────────
1. First Run → "Join organization"
   enters: employee id, display name, device name
   generates device key (if not yet)
2. Broadcasts ANNOUNCE as usual (org_id unknown → sends org_id = 0; admins treat as enrollment candidate)
   AND/OR user types admin's IP (manual) ──────────►  3. A sees N in Admin ▸ Pending Devices
                                                         (fingerprint, claimed name, IP)
4. N dials A:37021. TLS mutual; A's verifier sees an unknown device_id but
   A is an admin device with "accept enrollment connections" ON → connection admitted in
   RESTRICTED state (only ENROLL_* frames allowed; 60 s lifetime; 5 concurrent max).
   N's verifier: A is unknown to N too (N has no org pubkey yet) → N admits in RESTRICTED state as well.
5. N ──ENROLL_REQUEST{request_id, device_pubkey, employee_id, display_name, device_name, platform, nonce_N}──► A
6. A ◄──ENROLL_CHALLENGE{org_id, org_pubkey, admin_device_id, nonce_A}────────────────────────────────── A
7. Both compute SAS = HKDF-SHA256(
        salt = "QTONZ-SAS-v1",
        ikm  = TLS exporter(label "qtonz-enroll", 32 bytes)   // binds to THIS TLS session
             ‖ device_pubkey_N ‖ org_pubkey ‖ nonce_N ‖ nonce_A ) → 6 decimal digits
   Both screens show the 6-digit code.
8. Employee tells the admin the code (in person / phone / existing trusted channel).
   Admin compares; if equal, admin fills department/designation/roles and clicks APPROVE.
   (If a MITM substituted either public key or the TLS session, the codes differ — the TLS exporter
    differs per session and the pubkeys are in the derivation.)
9. A signs DeviceAuthorization with org key ──ENROLL_APPROVED{auth_cert, directory_snapshot, policy_bundle, revocation_list, seed_peers}──► N
   A inserts N into devices/trusted_peers; audit "device_enrolled".
10. N verifies auth_cert (self-consistency + org signature with the org_pubkey from step 6 — now pinned),
    stores org_id/org_pubkey/auth_cert/employee_id, applies directory & policies, closes RESTRICTED conn,
    re-dials A (and everyone in directory/seed_peers) as a normal authorized peer.
11. A publishes a new directory_snapshot (version+1) containing N → gossips to all peers → everyone trusts N.
```

Rejection → `ENROLL_REJECTED{reason}`, audit, N returns to step 1 with a message.

Why SAS numeric comparison: it is the Bluetooth/Signal-style approach, needs no pre-shared secret, and the human check is a 6-digit compare. The code is bound to the TLS session via the exporter, so an attacker cannot replay a previously approved code. Including a PAKE (SPAKE2) instead of visual comparison is an optional hardening noted for later; it would let the admin *type* the code instead of comparing, at the cost of more code.

### 4.2 Pre-authorization (optional, for IT rollouts)

Admin creates an employee record and generates an **enrollment token**: a signed `PreAuthorization{employee_id, token_hash, expires_ms}` published in the directory. IT gives the employee a 12-character token. The new device includes `token` in `ENROLL_REQUEST`; *any* admin device online verifies `SHA-256(token) == token_hash` and approves **automatically** (no SAS step). Tokens are single-use (consumed in the next directory version) and expire. The automatic approval still produces a normal `DeviceAuthorization`. This keeps "no insecure shared password": the token is per-employee, single-use, time-limited, and the admin can see every device it produced.

### 4.3 What N trusts after enrollment

Only `org_pubkey` (pinned) and whatever that key has signed. N does **not** blindly trust the admin *device* in future; it trusts documents signed by the org key regardless of which device delivered them.

---

## 5. Peer authentication (every connection)

Covered in doc 02 §2.1/§3.1; the full check list:

1. TLS 1.3 mutual handshake succeeds; peer leaf cert's SPKI hashes to `device_id_tls`.
2. `trusted_peers[device_id_tls].trust == active` **or** connection is admitted as RESTRICTED (admin devices only, enrollment only).
3. `HELLO.device_id == device_id_tls`.
4. `HELLO.auth_cert` valid (§3.3) and binds `device_id_tls`.
5. `HELLO.signature` by `device_pubkey` over `HELLO` fields **plus** the TLS exporter value for label `qtonz-hello` (channel binding: a HELLO cannot be lifted from one TLS session into another).
6. If our revocation list is newer than the peer's and *the peer itself* is revoked → `AUTH_FAIL{revoked}` and send them the list first (so the revoked device learns and stops).
7. `AUTH_OK`.

Audit entries: `peer_auth_ok` (info, sampled), `peer_auth_failed` (warn, with reason and remote address), `peer_revoked_rejected` (critical).

---

## 6. Message integrity and authorization

- Every `Event` is signed by the authoring device (doc 02 §4.1). Receivers verify before storing, so a relaying device cannot forge or alter messages, and a stored event can be re-verified at any time (Admin ▸ Local diagnostics ▸ "Verify event log").
- Authorization is enforced *at the receiver* for every event kind (author is member as of lamport; only author edits; only admins change membership; cannot remove last admin) — see doc 02 §4.1/§6.5. A malicious peer cannot make us accept an event we would not accept from its author directly.
- Attachments are content-addressed (SHA-256) and verified after download; a holder serves bytes only to devices whose employee is a member of a conversation that references that hash (doc 02 §9).

---

## 7. Directory, policies, revocation (admin → everyone)

All three are **signed CBOR documents with a monotonically increasing `version` per kind**:

| Document | Contents | Effect on receipt |
|---|---|---|
| `directory_snapshot` | all employees (id, name, dept, designation, status, is_admin, avatar hash), all departments, all current device authorizations (so peers can trust new devices without meeting an admin), pre-auth tokens (hashes) | upsert `users`, `departments`, `devices`, `trusted_peers`; deactivated employees' devices → `revoked_by_policy` |
| `revocation_list` | full list of revoked `serial`s with reason and time (complete list, not deltas — simpler, small) | upsert `revocations`; set `devices.status=revoked`, `trusted_peers.trust=revoked_by_policy`; **close any live connection** to those devices with `BYE{revoked_you}`; drop their `sync_queue` rows |
| `policy_bundle` | ports, discovery defaults, broadcast targets, seed peers, file size limit, auto-download rules, retention, `share_history_on_join`, require_admin_passphrase, allow_relay, message edit window, etc. | upsert `local_settings` with `origin=policy` (locked in UI); apply live where possible |

Propagation: HELLO exchanges versions; higher side sends; receiver verifies org signature **and** `version > stored`, stores, applies, `POLICY_ACK`s, and forwards to other peers (gossip). Older or equal versions are ignored (anti-rollback). Each ACK is recorded, so the Admin UI shows per device: *"Directory v12 ✓ · Revocations v4 ✓ · Policy v7 ✗ (has v6, last seen 2 h ago)"*. **The UI never shows a disconnected device as having received anything.**

Local vs. synced admin settings — the UI labels every admin control with one of:
- **Local only** (this device): interface selection, local block of a peer, log level, backup folder.
- **Published to organization** (signed document, versioned, with propagation status): everything in the three documents above.

---

## 8. Replay, rate limiting, abuse resistance

| Vector | Mitigation |
|---|---|
| Replayed TLS records | TLS 1.3 nonces |
| Replayed HELLO | channel binding to TLS exporter (§5.5) |
| Replayed events | `(conversation, author_device, seq)` uniqueness + `events.id` PK → idempotent |
| Replayed discovery packets | they only trigger a TLS dial; `boot_id`+`nonce` dedupe cache; rate limit 20 pkt/s per source IP |
| Connection flooding | max 64 pending handshakes; per-IP: 5 handshakes / 10 s; deny-cache 60 s after three authentication failures from one address within 60 s (never for the loopback address); RESTRICTED (enrollment) connections capped at 5 and 60 s each |
| Event flooding by an authorized peer | per-peer 200 events/s soft limit → slow-read; 1 000/s hard → `BYE{protocol_error}` + audit; a burst of 20 000 is allowed for catching up (§10a) |
| Oversized frames | 1 MiB cap on 37021; chunk cap on 37022; length checked before allocation |
| CBOR bombs | `ciborium` with recursion limit 32; bodies validated against strict structs |
| Disk-fill via attachments | per-file max (policy), per-conversation quota optional, `too_large` state instead of download |
| Clock manipulation | ordering uses lamport only; timestamps are display-only |

---

## 9. Safe file handling

- On-disk name = sanitized (`[^A-Za-z0-9._ -]` → `_`, trimmed, no leading dot, max 120 chars, Windows reserved names like `CON`, `NUL` prefixed with `_`), stored under a per-attachment directory to avoid collisions.
- MIME is **sniffed** (`infer`) after download; if it disagrees with the declared type the UI shows the sniffed one and a warning for executables/scripts.
- Executable types (`.exe .msi .bat .cmd .ps1 .sh .app .dmg .deb .scr .com .js .vbs .jar .apk`) are **never auto-downloaded** and open only via "Show in folder", never "Open" (admin policy can block them entirely).
- Image previews are decoded with the `image` crate inside a size-limited decoder (max 50 MP); thumbnails generated by the sender are re-encoded by the receiver before display (never render sender-supplied bytes directly in the WebView).
- Tauri `fs`/`shell` plugin scopes are limited to the attachments directory; the WebView gets `asset://` URLs for images only.
- The WebView has a strict CSP: `default-src 'self'; img-src 'self' asset: data: blob:; style-src 'self' 'unsafe-inline'; script-src 'self'`. Message text is rendered as text (no HTML); links are detected and opened via `shell.open` with a confirmation for non-http(s) schemes.

---

## 10. Audit logging

`audit_log` records (category/action): security (`peer_auth_failed`, `peer_revoked_rejected`, `bad_event_signature`, `unauthorized_event`, `rate_limited`, `enroll_request`, `enroll_approved`, `enroll_rejected`), admin (`policy_published`, `device_revoked`, `employee_deactivated`, `org_key_used`, `org_key_exported`, `org_key_imported`, `backup_created`, `backup_restored`), network (`listener_bind_failed`, `port_changed`), file (`blocked_executable`, `hash_mismatch`). Admin UI shows them with filters; Diagnostics export includes them. Audit rows are local to the device that observed the event (there is no central SIEM); an admin can request a peer's security log over the authenticated channel (`DIAG_AUDIT_PULL`, admin role required, Phase 10).

---

## 10a. Implementation status after Phase 5

Implemented as specified: Ed25519 device and organization keys; key-at-rest with XChaCha20-Poly1305 and the wrapping key in the OS keychain; Argon2id-protected `.qtk` export with partitioned serial space; Device Authorizations; signed directory, revocation list and policy bundle with anti-rollback and per-device acknowledgements; TLS 1.3 mutual authentication with pinned keys; channel-bound signed HELLO; restricted enrollment sessions with SAS; pre-authorization tokens; deny cache and per-IP handshake limits; audit log.

Differences from the text above, all deliberate:

| Topic | As built | Why |
|---|---|---|
| Keychain unavailable (§3.1) | The wrapping key falls back to an owner-only file next to the secret, and the UI/`org status` report `key_protection: local_file`. No passphrase prompt. | A headless peer must be able to start unattended; the weaker protection is reported instead of hidden. |
| Restricted sessions (§4.1 step 4) | An unknown device presenting no authorization is admitted as *Restricted* by its TLS client certificate alone; its HELLO signature is not required. | TLS client authentication already proves possession of the key for the device id; the session can only carry `ENROLL_*` frames. |
| Unknown servers | The dialing side accepts any server certificate at the TLS layer and decides trust from the signed HELLO; a server whose authorization does not verify yields a Restricted session or a failure, never an Established one. | Needed so a joining device (which trusts nobody yet) can reach an administrator; the SAS protects that step. |
| Server-side refusal | A revoked or unknown client completes its side of TLS 1.3 and then receives a fatal alert (`CertificateRevoked` / `UnknownCA`) on first read. Test Connection translates these. | TLS 1.3 validates the client certificate after the client's Finished. |
| Org key import (§3.2) | Only on an already-enrolled device, which is then re-issued an administrator authorization. Recovery on a fresh machine is not implemented. | Keeps one enrollment path; recovery needs a design for re-seeding the directory. |
| Policy bundle (§7) | Stored, versioned, acknowledged and shown; its values are not yet enforced on ports/discovery (`origin = policy` locking arrives with the admin UI in Phase 10). | Out of Phase 5 scope. |
| Deny cache (changed 2026-11-14) | Originally one failed handshake refused the source address for 60 s. That was not only a lab artefact: a device enrolled a moment ago dials peers that do not have its directory entry yet, fails once, and was then kept out for a minute by each of them. Now an address is refused after three failures within 60 s, and the loopback address never is. | Found when three instances on one PC intermittently failed to connect to each other. Slows a guessing attacker slightly less; the per-IP limit of 5 handshakes per 10 s is unchanged. |
| Policy ports (Phase 10) | `discovery_port`, `messaging_port` and `file_port` in the policy bundle are stored but not applied. Networks to announce to and seed peers are applied, added to the device's own settings. | A port change reaches devices one by one; those that had it and those that had not would stop finding each other, with no server to recover through. Ports stay a per-device setting. |
| Reading another device's log (Phase 10) | `DIAG_AUDIT_PULL` over the authenticated connection. The asked device answers only if the asking device's organization-signed authorization carries the administrator role (from the trust table, not from the request), returns at most 500 rows, and writes `audit_read_by_admin` to its own log; a refused request is logged as `audit_read_refused`. | There is no server that collects logs. The log holds actions and addresses, never message text. |
| Deactivation and removal (Phase 10) | When a directory arrives, every device closes its live connections to devices the new directory does not authorize. | Previously only the administrator's own device closed them; others refused new connections but kept the open one. |
| Handshake cap (added 2026-11-14) | At most 64 inbound connections may be in TLS/HELLO at once, over all addresses; further ones are closed before any TLS work. A slot is freed when the handshake ends either way. | Was documented in §8 but missing from the code until the Phase 12 review. |
| Event rate limit (added 2026-11-14) | Counted per connection where frames are read. The first 20 000 events are free (and the allowance refills at 200 per second). Beyond it, reading from that connection pauses for `events ÷ 200` seconds, at most 8 s per frame, so the sender is held back by TCP while other peers are unaffected. More than 20 000 + 30 × 1 000 events inside 30 s closes the connection with `BYE{protocol_error}` and writes `rate_limited` to the security log; nothing is refused afterwards, and what was already acknowledged is kept. | §8 gave only the two rates. Applied literally they would have throttled or disconnected a device that is legitimately catching another up on thousands of messages, so a burst allowance was added. A sender that honours the pauses cannot reach the hard limit. |
| Rate limit log entry (corrected 2026-11-21) | The connection manager reports `PeerEvent::RateLimited` whenever the hard limit closes a connection, and `rate_limited` is written from that event. | It used to be written when the disconnect was reported. A cut-off peer redials at once, and when its new connection replaced the closing one no disconnect was reported, so about half of such closures were missing from the log. The reconnecting peer starts with a fresh allowance, as before. |
| Policy flags not enforced | `require_admin_passphrase`, `enrollment_requires_admin_online` and `max_file_mb` are carried in the bundle and ignored. | The first two are not built; the size limit was removed at the owner's request. |

## 11. Security limitations of this P2P design (to be stated in the admin guide)

1. **Transport-level, not end-to-end, encryption.** Messages are encrypted between each pair of devices by TLS. A relaying group member decrypts and re-encrypts; they are a legitimate recipient anyway, so this does not widen the audience, but there is no cryptographic guarantee *beyond* membership checks that a device holding a group's history will not leak it. E2E with per-group keys (MLS-style) is a possible v2.
2. **Revocation is eventually consistent.** Until a peer receives the new revocation list, it will still talk to the revoked device. Mitigation: revocation lists gossip within seconds among connected devices; offline devices get it at their next connection to anyone. Admins see exactly who has acknowledged.
3. **Organization key = root of trust.** Compromise means attacker-authorized devices; loss means no new enrollments. Protect the exported `.qtk` file like a CA key. No automated rotation in v1.
4. **A compromised authorized device can read what that employee can read** and send as that employee until revoked. Same as any messenger.
5. **Discovery metadata is visible on the LAN** (names, ids, ports). Can be minimized by policy.
6. **History availability depends on member devices being online** (doc 02 §8). Not a confidentiality issue, but an availability one administrators must understand.
7. **No protection against a hostile network administrator's availability attacks** (ACL blocks, VLAN isolation). Diagnostics make them visible; they cannot be bypassed.
8. **Local database is readable by the OS user** (SQLite is not encrypted at rest in v1; the private key *is*). Full-disk encryption (BitLocker/FileVault/LUKS) is the recommended control; SQLCipher is a possible v2 option.
