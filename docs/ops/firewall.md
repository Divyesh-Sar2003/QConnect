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

The installer adds rules for the application executable. If discovery works one way
only, or Test Connection fails at `tcp_connect` from other PCs, run in an elevated
PowerShell (the app shows these with the right exe path under Network Settings ▸
Interfaces ▸ Firewall & OS permissions):

```powershell
netsh advfirewall firewall add rule name="QTONZ CONNECT Discovery (UDP)" dir=in action=allow protocol=UDP localport=37020 program="C:\Program Files\QTONZ CONNECT\QTONZ CONNECT.exe" profile=any
netsh advfirewall firewall add rule name="QTONZ CONNECT Messaging (TCP)" dir=in action=allow protocol=TCP localport=37021 program="C:\Program Files\QTONZ CONNECT\QTONZ CONNECT.exe" profile=any
netsh advfirewall firewall add rule name="QTONZ CONNECT Files (TCP)"     dir=in action=allow protocol=TCP localport=37022 program="C:\Program Files\QTONZ CONNECT\QTONZ CONNECT.exe" profile=any
```

Office networks should be classified as **Private** (Settings ▸ Network ▸ properties);
the Public profile blocks most inbound traffic regardless of rules.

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
