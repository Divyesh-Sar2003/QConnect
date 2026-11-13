# QTONZ CONNECT — Network Discovery Engine & Multi-VLAN Strategy

**Document:** 03 of 07 (Phase 1 deliverable)
**Status:** DRAFT — awaiting approval

---

## 1. Purpose and trust boundary

The Discovery Engine answers one question: **"Which IP:port candidates might be running QTONZ CONNECT for my organization?"**

It never answers "who is this?". Identity is established only by the TLS handshake + Device Authorization check in doc 02 §3.1 / doc 05. A discovery packet, however well-formed or signed, only causes the Peer Manager to *attempt a TLS connection*. Nothing else.

---

## 2. Interface detection

Implemented in `qtonz-net::ifaces` using the `netdev` crate (cross-platform; returns name, friendly name, MAC, IPv4 addrs with prefix length, gateway, flags, interface type).

For each interface we compute:

| Field | Source / computation |
|---|---|
| `name` | OS name (`Ethernet`, `Wi-Fi`, `en0`, `enp3s0`) |
| `kind` | `Ethernet`, `Wifi`, `Virtual`, `Loopback`, `Other` — from `netdev` `InterfaceType`, plus name heuristics (`vEthernet`, `docker0`, `VirtualBox`, `utun`, `tailscale` → `Virtual`) |
| `ipv4`, `prefix` | first non-link-local IPv4 (169.254/16 is skipped) |
| `netmask` | from prefix |
| `broadcast` | `ipv4 \| ~netmask` (directed broadcast) |
| `gateway` | from `netdev` if available |
| `is_up` | flags |
| `eligible` | `is_up && kind ∈ {Ethernet, Wifi}` by default; virtual interfaces are listed but *disabled* unless the user enables them in Network Settings |

The list is refreshed every 10 s and immediately on OS network-change notifications where available (Windows `NotifyIpInterfaceChange`, macOS `SCDynamicStore`, Linux `rtnetlink`) — v1 uses polling only, with the notification hooks as a Phase 2 stretch goal. On any change: re-announce burst and re-dial known peers via all addresses.

IPv6: **not used for discovery in v1.** Link-local IPv6 multicast would be a nice addition but adds OS permission and firewall complexity; listed as a future capability.

---

## 3. UDP discovery packet (`QDP` — Qtonz Discovery Packet)

Port: UDP **37020** (configurable). One socket bound to `0.0.0.0:37020` with `SO_REUSEADDR` (and `SO_REUSEPORT` where available) and `SO_BROADCAST`, plus one socket per eligible interface bound to `<iface ip>:37020` with the same options (Linux: `SO_BINDTODEVICE`; macOS: `IP_BOUND_IF`) so every subnet's directed and limited broadcast leaves from the right source address and replies come back to port 37020. The engine reads from **all** sockets because the OS may deliver an inbound datagram to either; a `(device_id, nonce)` cache suppresses the resulting duplicates (visible as the `duplicate` counter in Diagnostics). Several instances on one PC can share the port.

### 3.1 Format

```
0       3       4       5                 8
+-------+-------+-------+-----------------+
| "QDP" | ver=1 | type  | reserved (3 B)  |  8-byte fixed header
+-------+-------+-------+-----------------+
| CBOR body (≤ 504 bytes)                 |
+-----------------------------------------+
```

The CBOR body is a map keyed by field name (see doc 02 §2.3); a full `ANNOUNCE` with a 32-character display name is about 230 bytes.

| type | name | body |
|---|---|---|
| 1 | `ANNOUNCE` | `{org_id[32], device_id[32], pubkey[32], employee_id?, display_name(≤32), msg_port, file_port, proto_version, boot_id, ts_ms, nonce, sig[64]}` |
| 2 | `PROBE` | `{org_id[32], device_id[32], pubkey[32], msg_port, nonce, sig[64]}` — "please reply with ANNOUNCE_REPLY directly to me" |
| 3 | `ANNOUNCE_REPLY` | same as ANNOUNCE, sent **unicast** to the source of a PROBE/ANNOUNCE |
| 4 | `RELAY` | `{org_id, relayed_by: device_id, origin_ip, inner: ANNOUNCE body}` — optional, see §5.4; `origin_ip` is the source address the relaying device received `inner` from, so receivers on the other subnet know where the original device is reachable |

`pubkey` is the sender's raw Ed25519 public key and `sig` = Ed25519 over the body minus `sig`. The receiver checks `device_id == SHA-256(pubkey)` and verifies the signature: this proves the sender *holds the key for that device id*, which stops a stranger from advertising a known device's id at a different address and lets garbage be dropped cheaply. It is explicitly **not** trusted for anything except deciding whether to spend a TCP connection attempt. Organization matching: packets from another non-zero `org_id` are ignored silently (two organizations on one LAN do not interfere); an unenrolled device (`org_id = 0`) and an enrolled one still see each other so that enrollment (doc 05 §4) can happen. Total packet stays under 512 bytes (an ANNOUNCE with a 32-character name is ≈ 300 bytes) → never fragmented.

### 3.2 Receiver behavior

```
on QDP from src_ip:src_port:
  if magic/version wrong → drop (count in diagnostics "malformed")
  if org_id != ours       → drop (count "foreign_org")
  if device_id == ours    → drop (own echo)
  if sig invalid          → drop + count "bad_sig" (rate-limited audit)
  if |ts_ms - now| > 5 min → count "stale" but continue (clock skew is common; we don't trust ts)
  candidate = (device_id, src_ip, msg_port, file_port, employee_id, display_name)
  if device_id ∈ trusted_peers (active):
       PeerAddresses.upsert(device_id, src_ip, ports, source=discovery, seen=now)
       PeerManager.ensure_connected(device_id)     // dials if not already ESTABLISHED
  else if device_id has a pending enrollment or we are an admin device:
       EnrollmentCandidates.upsert(...)            // shown in Admin ▸ Pending Devices
  else:
       UnknownDevices.upsert(...)                  // shown greyed in Network Devices as "Unauthorized"
  if type == PROBE (or ANNOUNCE and reply_to_announce enabled):
       send ANNOUNCE_REPLY unicast to src_ip:src_port
```

Rate limiting: max 20 packets/s per source IP processed; excess dropped and counted.

### 3.3 Sender schedule

| When | What |
|---|---|
| Startup / interface change / wake from sleep | Burst: `ANNOUNCE` at t=0, 1 s, 3 s to all targets |
| Steady state | `ANNOUNCE` every `discovery_interval` (default **10 s**, range 3–120 s) with ±15 % jitter |
| User clicks "Refresh" | one `PROBE` to all targets |
| Peer unreachable (dial failed) and we have no fresh address | `PROBE` unicast to each cached address of that device every backoff tick |

Targets for each send (deduplicated):
1. Directed broadcast of every eligible interface (e.g. `192.168.10.255:37020`).
2. `255.255.255.255:37020` from each eligible interface (helps on hosts with odd netmask or /32 Wi-Fi setups).
3. Every **configured broadcast target** (§5.2), e.g. `192.168.20.255`, `192.168.30.255`, `192.168.50.255`.
4. **Unicast** to every cached address of every trusted device not currently connected (§7).
5. **Unicast** to every manual peer (§6).

Items 4 and 5 are the ones that work in *every* network; 1–3 are the ones that give zero-config in the common case.

---

## 4. From candidate to peer

```
Discovery ─candidate─► PeerManager.ensure_connected(device_id)
                           │ pick best address (most recently seen; prefer same subnet)
                           ▼
                     TCP connect (3 s) ─► TLS (pin device_id) ─► HELLO/AUTH_OK
                           │ fail: try next address; then backoff
                           ▼
                        ESTABLISHED  ─► SYNC_OFFER, PEERS, POLICY ...
```

A device appears as **Online** in the UI only at ESTABLISHED. Between discovery and ESTABLISHED it shows as "Connecting…".

---

## 5. Multi-VLAN strategy

### 5.1 What does and does not cross a VLAN boundary

| Traffic | Crosses VLAN? | Why |
|---|---|---|
| Limited broadcast `255.255.255.255` | **Never** | Routers do not forward it |
| Directed broadcast `192.168.20.255` sent from VLAN 10 | **Only if** the router has `ip directed-broadcast` (Cisco) / equivalent enabled on the VLAN 20 interface. Disabled by default on virtually all routers since 1999 (Smurf mitigation). | Routed as unicast to the last hop, then converted to L2 broadcast |
| UDP helper (`ip helper-address` / `ip forward-protocol udp 37020`) | **Yes**, if configured | Router receives the broadcast on VLAN 10 and re-sends it unicast to a configured address (another subnet's broadcast or a host) |
| Unicast TCP/UDP to a specific IP | **Yes**, if ACL/firewall allows | Normal routing |

**Therefore the design never relies on broadcast crossing VLANs.** It relies on *unicast routing* between VLANs on ports 37020–37022, plus a *bootstrap* mechanism to learn at least one address per VLAN, after which peer exchange (§5.5) fills in everything else.

### 5.2 Configured broadcast targets

Network Settings ▸ Discovery ▸ **Broadcast Targets** (list, admin-syncable via policy):

```json
"broadcast_targets": [
  {"label": "VLAN 10 - Development", "network": "192.168.10.0/24", "broadcast": "192.168.10.255", "enabled": true},
  {"label": "VLAN 20 - Design",      "network": "192.168.20.0/24", "broadcast": "192.168.20.255", "enabled": true},
  {"label": "VLAN 30 - Management",  "network": "192.168.30.0/24", "broadcast": "192.168.30.255", "enabled": true},
  {"label": "VLAN 50 - Guests",      "network": "192.168.50.0/24", "broadcast": "192.168.50.255", "enabled": false}
]
```

The UI validates that `broadcast` is the last address of `network`, warns if the target equals a local interface's broadcast (redundant), and shows per-target **last reply received** so the admin can see immediately whether directed broadcast actually works on their router. If no reply arrives in 60 s the row shows "No replies — router may block directed broadcast; add a manual peer in this VLAN instead".

### 5.3 Router-side UDP helper (optional, documented for IT)

For networks whose router supports it, IT can forward discovery broadcasts between VLANs with no app configuration at all. Example (Cisco IOS):

```
ip forward-protocol udp 37020
interface Vlan10
  ip helper-address 192.168.20.255
  ip helper-address 192.168.30.255
interface Vlan20
  ip helper-address 192.168.10.255
  ip helper-address 192.168.30.255
! and ip directed-broadcast on each Vlan interface if using broadcast targets as helper destinations;
! alternatively point helper-address at a specific always-on host in the other VLAN (no directed-broadcast needed).
```

Because the helper preserves the original source IP, the receiver replies unicast straight to the sender and everything proceeds as in a single VLAN. The app needs **no knowledge** of this — it simply receives more ANNOUNCEs. Equivalent features: MikroTik `ip dhcp-relay` is DHCP-only, so use `/tool sniffer`-free approach: `ip firewall nat` dst-nat of UDP 37020 broadcast to the other subnet; pfSense/OPNsense: `udpbroadcastrelay` package (relays UDP broadcasts between chosen interfaces on a chosen port — fits perfectly); Ubiquiti: mDNS-only reflector does **not** help (we don't use mDNS); use a small Linux box running `udp-broadcast-relay-redux` instead. These are documented in `docs/ops/` during Phase 4.

### 5.4 In-app discovery relay (optional, default **on**)

Any authorized device with `discovery.relay_enabled = true` performs two things:

1. **Peer exchange over TCP** (`PEERS` frame, doc 02 §10): every 60 s it tells each connected peer the addresses of all other devices it has seen directly in the last 10 min. This is the workhorse: once *one* device in VLAN 10 knows *one* device in VLAN 20, within one PEX round everyone in VLAN 10 knows everyone in VLAN 20 and dials them directly.
2. **UDP `RELAY` re-broadcast**: when it receives an ANNOUNCE on interface X from a device in subnet S₁, and it has an eligible interface Y in a different subnet S₂ (i.e. the device is multi-homed — a laptop on Wi-Fi + Ethernet, or a dual-NIC admin PC), it re-broadcasts the ANNOUNCE body wrapped in `RELAY` on Y. Receivers process the inner body but record `source = relayed` and dial the inner `device_id` at the inner address. Loop prevention: `RELAY` packets are never re-relayed, and a 30 s cache of `(device_id, boot_id)` suppresses duplicates.

Neither mechanism makes the relaying device a *server*: if it goes away, already-learned addresses are cached (§7), and any other device with relay enabled does the same job.

### 5.5 Bootstrap decision table

| Network situation | How VLAN 10 learns about VLAN 20 |
|---|---|
| Router forwards directed broadcast | Broadcast target 192.168.20.255 → replies arrive → done |
| Router has UDP helper | ANNOUNCEs arrive automatically → done |
| Neither, but one admin PC is dual-homed | In-app UDP RELAY → done |
| Neither, no multi-homed host | Admin adds **one manual peer** per VLAN (e.g. the department lead's PC) on any one device, or pushes it via the policy bundle's `seed_peers[]` list → that device connects → PEX spreads addresses to everyone |
| Previously worked, now router changed | Peer cache (§7) still has last-known addresses → unicast PROBE/dial → PEX |

Hard requirement in **every** row: the inter-VLAN firewall/ACL must permit TCP 37021/37022 (and UDP 37020 for the unicast PROBE path) between employee subnets. The Diagnostics ▸ "Port accessibility test" (§8) tells the admin exactly which of these is blocked.

---

## 6. Manual peers

Network Settings ▸ Peers ▸ **Add Peer**: `host` (IPv4 or hostname), `msg_port` (default 37021), `file_port` (default 37022), optional `discovery_port` (defaults to ours; needed only when the peer listens on a non-standard discovery port, e.g. several instances on one PC), optional `label`.

- Hostname resolution uses the OS resolver (`tokio::net::lookup_host`) — works with internal DNS or hosts file; no internet needed. Resolution is retried on each dial.
- **Test Connection** button runs: resolve → TCP connect → TLS handshake → `HELLO` → report one of: `Reachable & authorized (Employee X, Device Y)`, `Reachable, unknown device (fingerprint …) — pending enrollment?`, `TLS failed (not QTONZ CONNECT?)`, `TCP refused (app not running / firewall)`, `TCP timeout (host down / routed drop)`, `DNS failed`.
- Manual peers are dialed on every backoff tick regardless of discovery, and are also sent a unicast `PROBE` each discovery interval.
- Admins can distribute manual peers to everyone via the signed policy bundle (`seed_peers[]`), which is the recommended way to seed one host per VLAN.

---

## 7. Peer cache (`peer_addresses`)

Every observed `(device_id, ip, msg_port, file_port)` is stored with `first_seen`, `last_seen`, `last_connected`, `source ∈ {discovery, relay, pex, manual, inbound}`, `success_count`, `fail_count`. A device may have several rows (Wi-Fi IP + Ethernet IP + an old DHCP lease). Dial order: `last_connected DESC, last_seen DESC`; rows not seen for 30 days and never connected are pruned.

On startup, **before** the first discovery reply arrives, the Peer Manager dials every trusted device's best cached address (bounded to 16 concurrent). This gives sub-second reconnection in the common "everyone has the same DHCP lease as yesterday" case, and works even if discovery is completely disabled.

Inbound connections also populate the cache (we learn the peer's address from the accepted socket).

---

## 8. Diagnostics (Network Settings ▸ Diagnostics)

All implemented as real probes in `qtonz-net::diag`, exported together with logs as a ZIP (`diagnostics-<hostname>-<date>.zip`: `summary.json`, `interfaces.json`, `peers.json`, `discovery-stats.json`, `qtonz.log`).

| Test | What it does | Result shown |
|---|---|---|
| Interface status | Enumerate; show IP/mask/broadcast/gateway/type/up | Table |
| Broadcast test | Send `PROBE` on every target; count `ANNOUNCE_REPLY`s per target within 3 s | Per-target reply count + responders |
| Loopback self-test | Send a `PROBE` to our own address; confirm our UDP listener receives it | Pass/fail — fails if a local firewall blocks UDP 37020 inbound |
| Port accessibility (self) | Attempt TCP connect to our own 37021/37022 from another interface; verify listeners bound | Bound / Not bound / Blocked |
| Port accessibility (remote) | Ask a connected peer (frame `DIAG_PORTCHECK`, reason-coded) to TCP-connect back to us on 37021/37022 and report | Reachable from `<peer>` / blocked — this is how you discover an inter-VLAN ACL |
| Peer connectivity | For a chosen device: resolve each cached address → TCP → TLS → HELLO, with timings | Step-by-step log |
| Discovery packet status | Counters since start: sent/received per type, malformed, foreign_org, bad_sig, rate_limited, last_rx per interface | Live counters |
| Connection log | Last 500 connection events (dial/accept/auth ok/auth fail/close reason/RTT) | Scrolling list, filterable |
| Failed attempts | Devices with consecutive failures, last error, next retry | Table |

---

## 9. Configuration schema (`config.json` → `discovery` section)

```json
{
  "discovery": {
    "auto_discovery": true,
    "udp_broadcast": true,
    "reply_to_announce": true,
    "manual_discovery": true,
    "relay_enabled": true,
    "discovery_port": 37020,
    "messaging_port": 37021,
    "file_port": 37022,
    "interval_secs": 10,
    "interfaces": { "mode": "auto", "include_virtual": false, "disabled": ["vEthernet (WSL)"] },
    "broadcast_targets": [ ... see §5.2 ... ],
    "manual_peers": [ {"label": "Design lead", "host": "192.168.20.15", "msg_port": 37021, "file_port": 37022} ]
  }
}
```

Changing ports takes effect after "Apply" (listeners rebind, `BYE{reconfig}` sent to peers, announce burst). Port values in the policy bundle, if present, override local values and the field is shown locked with "Set by administrator".

---

## 10. Test matrix for this module (executed in Phases 3–4 with real machines)

| # | Scenario | Expected |
|---|---|---|
| 1 | Two PCs, same VLAN, defaults | Each sees the other within 3 s of start (burst) |
| 2 | Same, UDP 37020 blocked on PC B inbound firewall | A sees B (B's announce reaches A; A dials B on TCP) ; B sees A only after A dials in; Diagnostics loopback test on B fails and says so |
| 3 | Different VLANs, no router help, no manual peer | Not discovered (expected); Diagnostics shows 0 replies on remote broadcast target |
| 4 | Different VLANs, one manual peer added on A | A↔B connect; within 60 s every device on A's VLAN connects to B via PEX |
| 5 | Different VLANs, `udpbroadcastrelay` on router | Discovered as in #1 |
| 6 | Broadcast disabled in settings, cache populated | Reconnects via cached unicast within 5 s |
| 7 | Cable pulled 20 s, re-plugged | Peers show offline after 45 s or not at all (if < 45 s); reconnect burst on link-up; no duplicate connections |
| 8 | Laptop moves Wi-Fi → Ethernet (new IP) | Old connection dies; new address learned from announce; one connection; UI never shows two entries |
| 9 | 50 devices, 10 s interval | Discovery traffic < 2 KB/s per subnet; CPU idle |
| 10 | Foreign organization's instances on the same LAN | Ignored; counted as `foreign_org` |
