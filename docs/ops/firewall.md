# Firewall rules

QTONZ CONNECT needs **inbound** rules on every employee computer (so peers can reach it)
and **inter-VLAN** rules on the network firewall/ACL.

| Purpose | Protocol / port (default) | Direction on the PC | Between VLANs |
|---|---|---|---|
| Discovery | UDP 37020 | inbound (and outbound) | allow unicast; broadcast handled per `router-udp-relay.md` |
| Messaging / control | TCP 37021 | inbound | allow |
| File transfer | TCP 37022 | inbound | allow |

The ports are configurable in Network Settings; use the values shown in the status
bar. The application never needs Internet access.

## Windows 10/11

The setup program (`…-setup.exe`) adds two inbound rules for the application
executable and removes them on uninstall. They are tied to the program, not to port
numbers, so they keep working if the ports are changed in Network Settings; they
apply to the **Domain** and **Private** profiles only.

| Rule name | Protocol |
|---|---|
| `QTONZ CONNECT (UDP discovery)` | UDP |
| `QTONZ CONNECT (TCP messaging and files)` | TCP |

The MSI does not add them. For MSI or Group Policy deployments, or to repair a PC, run
`scripts/windows/firewall-rules.ps1` in an elevated PowerShell (`-Remove` deletes the
rules; `-Program` names the executable if it is not in the default folder). The same
thing by hand (the app shows these with the right path under Network Settings ▸
Interfaces ▸ Firewall & OS permissions):

```powershell
netsh advfirewall firewall add rule name="QTONZ CONNECT (UDP discovery)" dir=in action=allow protocol=UDP program="C:\Program Files\QTONZ CONNECT\qtonz-connect.exe" profile=domain,private
netsh advfirewall firewall add rule name="QTONZ CONNECT (TCP messaging and files)" dir=in action=allow protocol=TCP program="C:\Program Files\QTONZ CONNECT\qtonz-connect.exe" profile=domain,private
```

Office networks should be classified as **Private** or **Domain** (Settings ▸ Network ▸
properties). On a network Windows calls **Public** the rules above deliberately do not
apply, and other computers cannot reach this one.

## macOS

* System Settings ▸ Privacy & Security ▸ **Local Network** → allow QTONZ CONNECT (asked
  on first launch; required for broadcasts on macOS 14+).
* If the Application Firewall is on: System Settings ▸ Network ▸ Firewall ▸ Options ▸
  add QTONZ CONNECT with "Allow incoming connections", or:

```bash
sudo /usr/libexec/ApplicationFirewall/socketfilterfw --add "/Applications/QTONZ CONNECT.app"
sudo /usr/libexec/ApplicationFirewall/socketfilterfw --unblockapp "/Applications/QTONZ CONNECT.app"
```

## Ubuntu

Ubuntu allows inbound traffic unless `ufw`/`firewalld` is enabled.

```bash
sudo ufw allow 37020/udp comment 'QTONZ CONNECT discovery'
sudo ufw allow 37021/tcp comment 'QTONZ CONNECT messaging'
sudo ufw allow 37022/tcp comment 'QTONZ CONNECT files'
```

```bash
sudo firewall-cmd --permanent --add-port=37020/udp --add-port=37021/tcp --add-port=37022/tcp
sudo firewall-cmd --reload
```

## Checking from the app

* Diagnostics ▸ **Loopback self-test**: fails when the local firewall blocks inbound
  UDP 37020.
* Diagnostics ▸ **Port self-test**: confirms the TCP listener is bound and reachable on
  the LAN address.
* Discovery ▸ Manual peers ▸ **Test Connection**: `tcp_connect` refused/timed out from
  another PC means its firewall (or the inter-VLAN ACL) blocks TCP 37021.
