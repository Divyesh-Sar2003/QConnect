# Deployment

How to build the installers, install QTONZ CONNECT on office computers, and keep it
up to date. There is no server to deploy: every computer runs the same application.

## 1. Building the installers

Each installer is built on its own operating system. Prerequisites are in the
top-level `README.md`.

```bash
npm ci
```

```bash
npm run tauri build
```

| Built on | Output (under `target/release/bundle/`) |
|---|---|
| Windows 10/11 x64 | `nsis/QTONZ CONNECT_<version>_x64-setup.exe`, `msi/QTONZ CONNECT_<version>_x64_en-US.msi` |
| macOS | `dmg/QTONZ CONNECT_<version>_<arch>.dmg` (add `--target aarch64-apple-darwin` or `--target x86_64-apple-darwin`) |
| Ubuntu 22.04+ | `deb/…_amd64.deb`, `appimage/…_amd64.AppImage`, `rpm/…x86_64.rpm` |

Pushing a tag `v<version>` runs `.github/workflows/release.yml`, which builds all of
them and attaches them to a **draft** release for review.

The Windows build downloads Microsoft's WebView2 offline installer once and embeds
it, so the setup program works on a PC with no Internet access. The build machine
needs Internet for that one download; the installed application never does.

## 2. Windows

### Setup program (recommended)

`QTONZ CONNECT_<version>_x64-setup.exe` installs for all users of the PC (asks for
administrator rights), installs WebView2 if the PC lacks it, and adds the two firewall
rules described in `firewall.md`. Uninstalling removes the rules.

Silent install, for a deployment tool:

```powershell
& ".\QTONZ CONNECT_0.1.0_x64-setup.exe" /S
```

### MSI (Group Policy, Intune, SCCM)

```powershell
msiexec /i "QTONZ CONNECT_0.1.0_x64_en-US.msi" /qn
```

The MSI does **not** add firewall rules. Deploy `scripts/windows/firewall-rules.ps1`
as a computer startup script (or run it once, elevated) alongside it:

```powershell
powershell -ExecutionPolicy Bypass -File firewall-rules.ps1
```

### "Windows protected your PC"

The installers are not code-signed unless you sign them with your organization's
certificate (`bundle.windows.certificateThumbprint` in `tauri.conf.json`). Unsigned,
SmartScreen shows a warning on first run: **More info ▸ Run anyway**. Signing is the
real fix; do not tell users to switch SmartScreen off.

## 3. macOS

Open the `.dmg` and drag QTONZ CONNECT to Applications.

* **First launch of an unsigned build**: macOS refuses to open it. Right-click the
  application ▸ **Open** ▸ **Open** (macOS 15: System Settings ▸ Privacy & Security ▸
  **Open Anyway**). With an Apple Developer account, set the `APPLE_*` secrets listed
  in `release.yml` and the build is signed and notarized instead; that has not been
  exercised yet.
* **Local Network**: macOS asks "QTONZ CONNECT would like to find and connect to
  devices on your local network". It must be allowed, or the application finds nobody.
  Change it later under System Settings ▸ Privacy & Security ▸ Local Network.

## 4. Ubuntu

```bash
sudo apt install ./qtonz-connect_0.1.0_amd64.deb
```

The package prints the firewall commands to run if `ufw` is enabled; it does not
change the firewall itself. The AppImage needs no installation (`chmod +x`, then run)
but does not start at sign-in until it has been run once from its final location.

## 5. First run in an organization

1. On the administrator's computer: start the application ▸ **Create organization**.
   Export the organization key (Admin ▸ Organization) and store it offline.
2. On every other computer: start the application ▸ **Join** ▸ the administrator
   approves the request (Admin ▸ Pending), comparing the fingerprint shown on both
   screens.
3. Computers on other networks/VLANs: see §6.

Nobody can read or send messages before an administrator has approved their device.

## 6. Networks the application announces itself to

A new installation announces itself on the network it is plugged into and, by
directed broadcast, to these office networks:

`192.168.2.0/24`, `192.168.5.0/24`, `10.5.50.0/24`, `192.168.40.0/24`,
`192.168.50.0/24`, `192.168.60.0/24`, `192.168.70.0/24`

They are listed, and can be switched off, removed or extended, under Network Settings
▸ Discovery ▸ Broadcast targets. An installation upgraded from an earlier build gets
them added once; entries removed afterwards stay removed. The list is compiled in
(`DEFAULT_BROADCAST_NETWORKS` in `crates/qtonz-net/src/config.rs`); an administrator
can add further networks for every device without a rebuild through Admin ▸ Policy.

Directed broadcasts cross a router only if it is configured to forward them
(`router-udp-relay.md`). Where it is not, add one always-on computer per network as a
seed peer in the policy instead.

## 7. Starting at sign-in

Installed builds start when the user signs in and stay in the tray (Profile ▸
Startup turns either off). This matters: messages reach a computer only while the
application is running on it, and are otherwise held on the senders' computers until
it comes back.

## 8. Upgrading, uninstalling, data

Install the newer installer over the old one; data is kept.

**Builds with broadcasts and channels (enhancement E3 and later; protocol version 3
since E4b) do not
talk to earlier builds.** A computer that still runs the older build is simply not
seen by the updated ones, and the other way round; nothing is lost, and messages
queued for it are delivered once it runs the new build. Update every computer in the
same maintenance window. The new build also upgrades the database on first start,
after which the older build refuses to open that data folder, so there is no way back
except a backup taken before the update.

**The build with file acceptance (round H stage 6, `docs/11` §6) is protocol version 5**
(version 4 came with the modules of `docs/09`). It does not talk to any earlier build,
for the same reason and with the same consequences: update every computer in the same
maintenance window. It also upgrades the database (schema 14).

Uninstalling removes the
program and the firewall rules, and leaves the user's data in place:

| OS | Data directory (per user) |
|---|---|
| Windows | `%APPDATA%\Qtonz\Connect` |
| macOS | `~/Library/Application Support/com.qtonz.connect` |
| Ubuntu | `~/.local/share/qtonz-connect` |

It holds `config.json`, the database (`data/qtonz.db`), `attachments/`, `backups/`,
`logs/` and `identity/`. The device's private key is in the operating system's
keychain, not in this folder: copying the folder to another computer does not copy
the identity, and that computer must be enrolled as a new device. Deleting the folder
deletes this device's message history; nothing else holds a copy of it except the
other participants' devices.

## 9. Optional: updates from an internal server

Ordinary builds do not update themselves. To enable it:

1. Generate a signing key pair once and keep the private key secret:

   ```bash
   npm run tauri signer generate -- -w qtonz-update.key
   ```

2. Copy `src-tauri/tauri.updater.example.json` to `src-tauri/tauri.updater.json`, put
   in the public key and the URL of a file on an internal HTTPS server.
3. Build with the private key in the environment (`TAURI_SIGNING_PRIVATE_KEY`, and
   `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` if set):

   ```bash
   npm run tauri build -- --features updater --config src-tauri/tauri.updater.json
   ```

4. Publish the produced installer, its `.sig` file and a `latest.json` (format: Tauri
   updater "static JSON") on that server.

Profile ▸ Updates then offers **Check for updates**. An update is installed only if
its signature verifies against the public key compiled into the running build, so
someone who controls the server but not the private key cannot push software. This
path compiles and is otherwise **untested**: no update server was available.

## 10. What has and has not been verified

See the Phase 11 entry in `docs/07-development-roadmap.md`.
