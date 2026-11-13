# Multi-VLAN discovery: router and network recipes

QTONZ CONNECT discovers devices with UDP broadcasts on port **37020** (configurable).
Broadcasts never leave a VLAN on their own. There are four ways to make devices on
different VLANs find each other; pick the first one your network supports.

| Option | What IT configures | What the app needs |
|---|---|---|
| A. Nothing on the router — **manual seed peer** | Allow unicast TCP 37021/37022 and UDP 37020 between the employee VLANs (ACL / firewall) | One manual peer per VLAN on at least one device (or in the admin policy, Phase 10); peer exchange spreads the rest |
| B. **UDP broadcast relay** on the router/firewall | Forward UDP 37020 broadcasts between the chosen VLAN interfaces | Nothing |
| C. **Directed broadcast** forwarding | Enable `ip directed-broadcast` (or equivalent) on each VLAN interface | Add each other VLAN's broadcast address under Network Settings ▸ Discovery ▸ Broadcast targets |
| D. A **multi-homed device** (one PC with a NIC in two VLANs, or a laptop on Wi-Fi + Ethernet) | Nothing | Keep "Discovery relay" enabled (default); the app re-broadcasts announces across its own interfaces |

In every option the inter-VLAN firewall must permit **unicast** TCP 37021 and 37022 and
UDP 37020 between employee subnets. Without that, no option works, and the
Diagnostics page will show it (Test Connection fails at `tcp_connect`).

Option A is the one that works on every network and needs no router change. After one
device in VLAN 10 has connected to one device in VLAN 20, both learn each other's
neighbours through peer exchange and probe them directly.

---

## B. UDP broadcast relay

### pfSense / OPNsense — `udpbroadcastrelay`

Install the **udpbroadcastrelay** package (System ▸ Package Manager). Create one
instance:

| Field | Value |
|---|---|
| Description | QTONZ CONNECT discovery |
| Instance ID | any unused (1–99) |
| UDP port | 37020 |
| Interfaces | every employee VLAN (e.g. VLAN10, VLAN20, VLAN30) |
| Source IP | leave default (original source is preserved) |

Enable, save, apply. Devices in all selected VLANs now see each other's announces.

### Linux box with interfaces in several VLANs — `udp-broadcast-relay-redux`

```bash
sudo apt install build-essential git
git clone https://github.com/udp-redux/udp-broadcast-relay-redux && cd udp-broadcast-relay-redux && make
# relay id 1, port 37020, between eth0.10 eth0.20 eth0.30
sudo ./udp-broadcast-relay-redux --id 1 --port 37020 --dev eth0.10 --dev eth0.20 --dev eth0.30
```

Run it as a systemd service. The original source address is preserved, so replies go
straight back to the announcing device.

### MikroTik RouterOS

RouterOS has no generic broadcast relay. Use option A or C, or run the Linux relay on
a small box with a trunk port.

### Ubiquiti UniFi

The UniFi "mDNS reflector" only forwards mDNS (UDP 5353) and does **not** help. Use
option A, or option C on the UDM/USG via config.gateway.json (`ip helper-address`).

---

## C. Directed broadcast forwarding

The app sends announces to the configured *directed* broadcast addresses
(e.g. `192.168.20.255`). The router must deliver those as link-layer broadcasts on the
target VLAN. Most routers disable this (RFC 2644 / Smurf mitigation); enable it only
on internal employee VLAN interfaces, never on anything Internet-facing.

### Cisco IOS / IOS-XE

```
! on each employee VLAN interface
interface Vlan10
 ip directed-broadcast 110
interface Vlan20
 ip directed-broadcast 110
interface Vlan30
 ip directed-broadcast 110
!
! restrict to the discovery port only
access-list 110 permit udp any any eq 37020
```

Alternative on Cisco without directed-broadcast: a UDP helper that re-sends the
broadcast as unicast to the other VLAN's broadcast address:

```
ip forward-protocol udp 37020
interface Vlan10
 ip helper-address 192.168.20.255
 ip helper-address 192.168.30.255
interface Vlan20
 ip helper-address 192.168.10.255
 ip helper-address 192.168.30.255
interface Vlan30
 ip helper-address 192.168.10.255
 ip helper-address 192.168.20.255
```

(`ip helper-address` pointing at a broadcast address still needs
`ip directed-broadcast` on the receiving interface; pointing it at a specific always-on
host does not.)

### Juniper (EX/SRX)

```
set forwarding-options helpers bootp interface vlan.10 server 192.168.20.255
```
Juniper's `helpers` forward only well-known ports by default; prefer option A or B.

### pfSense / OPNsense

Directed broadcast forwarding is not available; use option B above.

Then, in QTONZ CONNECT ▸ Network Settings ▸ Discovery ▸ Broadcast targets, add every
other VLAN (`192.168.20.0/24` → `192.168.20.255`, …). Each target row shows how many
replies it received; a target that stays at zero means the router is not forwarding.

---

## Verifying

1. On a device in VLAN 10: Network Settings ▸ Diagnostics ▸ **Broadcast test**. Each
   target lists its responders. Zero replies from a VLAN 20 target with devices running
   there means the router does not forward (options B/C not active) — use option A.
2. Network Settings ▸ Discovery ▸ Manual peers ▸ **Test Connection** on a VLAN 20
   address: `tcp_connect` fails → firewall/ACL blocks TCP 37021 between the VLANs;
   `hello` fails → something else answers on that port.
3. `qtonz-cli diag broadcast` and `qtonz-cli peer test <ip>` give the same results from
   a terminal.
