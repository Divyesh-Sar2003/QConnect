//! `qtonz-cli` — the QTONZ CONNECT peer stack without a window.
//!
//! Phase 2: `ifaces`, `config`, `status`, `info`, `firewall`.
//! Phase 3: `run`, `discover`, `devices`, `stats`, `diag loopback|broadcast`.

use anyhow::Result;
use clap::{Parser, Subcommand};
use comfy_table::{presets::UTF8_FULL_CONDENSED, Cell, Color, Table};
use qtonz_core::api::devices::DiscoveredDevice;
use qtonz_core::{AppConfig, AppCore, AppPaths, CoreEvent};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "qtonz-cli",
    version,
    about = "QTONZ CONNECT headless peer & diagnostics"
)]
struct Cli {
    /// Data directory (defaults to the per-OS application data folder).
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
    /// Log filter (e.g. `info`, `qtonz_net=debug`). Logs also go to <data-dir>/logs.
    #[arg(long, global = true, default_value = "warn")]
    log: String,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List network interfaces with IP, mask, broadcast, gateway and eligibility.
    Ifaces {
        #[arg(long)]
        json: bool,
        /// Keep running and print changes as they happen (10 s poll).
        #[arg(long)]
        watch: bool,
    },
    /// Show, validate or reset the local configuration.
    Config {
        #[command(subcommand)]
        cmd: ConfigCmd,
    },
    /// Network status summary (what the status bar shows).
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Application / platform information.
    Info,
    /// Firewall / OS permission guidance for the configured ports.
    Firewall,
    /// Run the headless peer (discovery engine) until Ctrl+C, printing events.
    Run {
        /// Stop automatically after this many seconds.
        #[arg(long)]
        seconds: Option<u64>,
        #[arg(long)]
        json: bool,
    },
    /// Run discovery for a while, then print the devices found.
    Discover {
        #[arg(long, default_value_t = 5)]
        seconds: u64,
        #[arg(long)]
        json: bool,
    },
    /// Print the cached device list without running discovery.
    Devices {
        #[arg(long)]
        json: bool,
    },
    /// Discovery packet counters.
    Stats,
    /// Network diagnostics.
    Diag {
        #[command(subcommand)]
        cmd: DiagCmd,
    },
    /// Test the connection to a peer (DNS → TCP → QCP HELLO → UDP probe).
    Peer {
        #[command(subcommand)]
        cmd: PeerCmd,
    },
    /// Recent connection log (inbound and outbound attempts).
    Connections {
        #[arg(long, default_value_t = 50)]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
    /// Organization: create, export the signing key, show status.
    Org {
        #[command(subcommand)]
        cmd: OrgCmd,
    },
    /// Join an organization through an administrator device.
    Enroll {
        /// Administrator host or IP (optional: discovered devices are tried otherwise).
        admin_host: Option<String>,
        #[arg(long)]
        admin_port: Option<u16>,
        /// Your name. The employee ID is allocated by the administrator's device.
        #[arg(long)]
        name: String,
        /// Pre-authorization token from IT (skips the SAS step).
        #[arg(long)]
        token: Option<String>,
        /// Give up after this many seconds (default: wait for the administrator).
        #[arg(long, default_value_t = 660)]
        timeout: u64,
    },
    /// Administrator operations (device must hold the organization key).
    Admin {
        #[command(subcommand)]
        cmd: AdminCmd,
    },
    /// Keep the authenticated peer stack running and print connected peers.
    Peers {
        #[arg(long, default_value_t = 20)]
        seconds: u64,
        #[arg(long)]
        json: bool,
    },
    /// Security / administrative audit log.
    Audit {
        #[arg(long)]
        category: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: u32,
    },
    /// Send a direct message to an employee. If none of their devices is reachable
    /// the message stays queued on this device and is delivered when one connects.
    Send {
        /// Employee id of the recipient (e.g. QT-0002).
        employee: String,
        text: String,
        /// Seconds to wait for a delivery receipt before exiting.
        #[arg(long, default_value_t = 10)]
        wait: u64,
    },
    /// Run the peer and print messages as they are stored (history first).
    Tail {
        #[arg(long)]
        seconds: Option<u64>,
    },
    /// Without an id: list conversations. With an id: print its event log in
    /// canonical order (identical on every device that is in sync).
    Dump {
        conversation_id: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Local database backups.
    Backup {
        #[command(subcommand)]
        cmd: BackupCmd,
    },
    /// Group conversations.
    Group {
        #[command(subcommand)]
        cmd: GroupCmd,
    },
    /// React to a message (ids from `tail` or `dump`), or take the reaction back.
    React {
        conversation_id: String,
        message_id: String,
        emoji: String,
        #[arg(long)]
        remove: bool,
    },
    /// Delete a message: for everyone (you must be its author, or an administrator
    /// of its group), or with --for-me only on this device.
    Delete {
        conversation_id: String,
        message_id: String,
        #[arg(long)]
        for_me: bool,
        /// Seconds to keep running so that reachable devices receive the deletion.
        #[arg(long, default_value_t = 4)]
        wait: u64,
    },
    /// How far a deletion for everyone has got, as this device knows it.
    DeletionStatus { message_id: String },
    /// Who reacted to your messages (this device's own record).
    Notifications {
        /// Mark all of them as read.
        #[arg(long)]
        mark_read: bool,
    },
    /// Department channels: a standing conversation for one department.
    Channel {
        #[command(subcommand)]
        cmd: ChannelCmd,
    },
    /// Broadcasts: one message to many people.
    Broadcast {
        #[command(subcommand)]
        cmd: BroadcastCmd,
    },
    /// Send a file to an employee (QT-0002) or into a conversation (its id). The file
    /// is fetched from this device, so stay running until the recipients have it.
    SendFile {
        to: String,
        path: PathBuf,
        #[arg(long, default_value = "")]
        caption: String,
        /// Seconds to keep serving the file after sending.
        #[arg(long, default_value_t = 30)]
        serve: u64,
    },
    /// Files of a conversation and whether they are on this device.
    Files { conversation_id: String },
    /// Download a file named by a message (ids from `files` or `tail`).
    Fetch {
        message_id: String,
        attachment_id: String,
        #[arg(long, default_value_t = 60)]
        timeout: u64,
    },
}

#[derive(Subcommand)]
enum GroupCmd {
    /// Create a group; you become its first administrator.
    Create {
        #[arg(long)]
        name: String,
        #[arg(long, default_value = "")]
        description: String,
        /// Employee id of a member (repeat for several).
        #[arg(long = "member")]
        members: Vec<String>,
        /// People who join later receive the earlier messages.
        #[arg(long)]
        share_history: bool,
    },
    /// Name, members, roles and permissions.
    Info {
        conversation_id: String,
    },
    /// Post a message in a group.
    Send {
        conversation_id: String,
        text: String,
        /// Seconds to keep running so the message can be delivered.
        #[arg(long, default_value_t = 5)]
        wait: u64,
    },
    Add {
        conversation_id: String,
        employee: String,
    },
    Remove {
        conversation_id: String,
        employee: String,
    },
    Leave {
        conversation_id: String,
    },
    /// Make a member an administrator (or take the role away with --revoke).
    Admin {
        conversation_id: String,
        employee: String,
        #[arg(long)]
        revoke: bool,
    },
    Rename {
        conversation_id: String,
        name: String,
    },
}

#[derive(Subcommand)]
enum ChannelCmd {
    /// Create a channel for a department (needs the channel permission).
    Create {
        #[arg(long)]
        department: String,
        #[arg(long)]
        name: String,
        #[arg(long, default_value = "")]
        description: String,
    },
    /// Channels on this device and whether you are in their department.
    List,
    /// Post a message in a channel.
    Send {
        conversation_id: String,
        text: String,
        /// Seconds to keep running so the message can be delivered.
        #[arg(long, default_value_t = 5)]
        wait: u64,
    },
}

#[derive(Subcommand)]
enum BroadcastCmd {
    /// Send a broadcast: to every active employee, or with --department to the
    /// people of those departments, or with --to to chosen people.
    Send {
        text: String,
        /// Department id (repeat for several).
        #[arg(long = "department", conflicts_with = "to")]
        departments: Vec<String>,
        /// Employee id of a recipient (repeat for several).
        #[arg(long = "to")]
        to: Vec<String>,
        /// A file to send with it (repeat for several, at most ten). Recipients
        /// fetch files from this device, so keep it running (`--wait`).
        #[arg(long = "file")]
        files: Vec<PathBuf>,
        /// Seconds to keep running so that reachable devices receive it now.
        #[arg(long, default_value_t = 5)]
        wait: u64,
    },
    /// Broadcasts sent and received, newest first.
    List {
        #[arg(long)]
        json: bool,
    },
    /// One broadcast: who has it and who has read it, as far as this device knows.
    Status {
        conversation_id: String,
        #[arg(long)]
        json: bool,
    },
    /// Mark a received broadcast as read.
    Read { conversation_id: String },
    /// React to a broadcast (or take the reaction back with --remove).
    React {
        conversation_id: String,
        emoji: String,
        #[arg(long)]
        remove: bool,
    },
    /// Delete a broadcast you sent, on every device that has it or gets it later.
    Delete { conversation_id: String },
}

#[derive(Subcommand)]
enum BackupCmd {
    /// Write a backup now (the newest 7 are kept).
    Now,
    List,
    /// Replace the database with a backup of this device (a safety copy is made first).
    Restore {
        file: PathBuf,
    },
}

#[derive(Subcommand)]
enum OrgCmd {
    /// Create a new organization on this device (first administrator).
    Create {
        #[arg(long)]
        name: String,
        /// Name of the creator, who becomes employee QPL001.
        #[arg(long)]
        display_name: String,
        #[arg(long, default_value = "IT")]
        department: String,
        #[arg(long, default_value = "Administrator")]
        designation: String,
        /// Passphrase for the exported key file (min 8 chars).
        #[arg(long)]
        passphrase: String,
    },
    /// Export the organization key to a .qtk file.
    Export {
        #[arg(long)]
        passphrase: String,
        #[arg(long)]
        path: Option<String>,
    },
    /// Identity / membership status of this device.
    Status,
    /// Leave the organization and forget all trust (destructive).
    Reset {
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum AdminCmd {
    /// Waiting enrollment requests (keeps running `--seconds` so requests can arrive).
    Pending {
        #[arg(long, default_value_t = 0)]
        seconds: u64,
    },
    /// Approve a pending request (run `admin serve` in another terminal to keep the
    /// session open, or approve from the desktop app).
    Approve {
        request_id: String,
        /// An existing employee whose further device this is. Without it the
        /// request is a new employee and gets the next ID.
        #[arg(long, default_value = "")]
        employee: String,
        #[arg(long, default_value = "")]
        department: String,
        #[arg(long, default_value = "")]
        designation: String,
        #[arg(long)]
        admin: bool,
    },
    Reject {
        request_id: String,
        #[arg(long, default_value = "rejected by administrator")]
        reason: String,
    },
    /// Run as an administrator: accept enrollment requests and approve them
    /// interactively from the terminal (shows the SAS code to compare).
    Serve {
        #[arg(long, default_value_t = 600)]
        seconds: u64,
        /// Approve every request automatically after printing its SAS (lab use only).
        #[arg(long)]
        auto_approve: bool,
        #[arg(long, default_value = "")]
        department: String,
        #[arg(long, default_value = "")]
        designation: String,
    },
    /// Authorized devices and their state.
    Devices {
        #[arg(long)]
        json: bool,
    },
    /// Revoke a device's authorization.
    Revoke {
        device_id: String,
        #[arg(long, default_value = "revoked by administrator")]
        reason: String,
    },
    /// Let an employee create department channels (or take that away with --revoke).
    ChannelCreator {
        employee: String,
        #[arg(long)]
        revoke: bool,
    },
    /// Create a pre-authorization token: for a new employee (who gets the next ID
    /// now), or with `--employee` for a further device of an existing one.
    Preauth {
        #[arg(long, default_value = "")]
        employee: String,
        #[arg(long)]
        display_name: String,
        #[arg(long, default_value = "")]
        department: String,
        #[arg(long, default_value = "")]
        designation: String,
        #[arg(long, default_value_t = 7)]
        days: u32,
    },
    /// Which device acknowledged which document version.
    Propagation,
    /// Show the organization policy, or publish a changed one. Only what is given
    /// changes; lists are replaced as a whole.
    Policy {
        /// Network to announce to, as CIDR (repeat; replaces the list). `none` clears it.
        #[arg(long = "network")]
        networks: Vec<String>,
        /// Peer every device should probe, `host` or `host:port` (repeat; replaces the list). `none` clears it.
        #[arg(long = "seed")]
        seeds: Vec<String>,
        /// Images up to this many MB are downloaded without asking (0 = never).
        #[arg(long)]
        auto_download_mb: Option<u32>,
        /// Minutes a message stays editable (0 = always).
        #[arg(long)]
        edit_window_min: Option<u32>,
        /// New groups share earlier messages with people who join (true/false).
        #[arg(long)]
        share_history: Option<bool>,
        /// Minutes without activity before the network settings lock again (1 to 60).
        #[arg(long)]
        lock_minutes: Option<u32>,
    },
    /// Set or replace the administrator password that opens Network Settings and
    /// Network Devices on every device. Only its hash is published.
    SettingsPassword {
        #[arg(long)]
        password: String,
    },
    /// Read the security log of a connected device.
    PullAudit {
        device_id: String,
        #[arg(long, default_value_t = 50)]
        limit: u32,
        /// Seconds to wait for the device to connect.
        #[arg(long, default_value_t = 15)]
        wait: u64,
    },
}

#[derive(Subcommand)]
enum PeerCmd {
    Test {
        host: String,
        #[arg(long, default_value_t = 37021)]
        msg_port: u16,
        /// Peer's UDP discovery port if it differs from ours.
        #[arg(long)]
        discovery_port: Option<u16>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum ConfigCmd {
    Show,
    Path,
    Validate,
    Reset,
    /// Change the three ports.
    SetPorts {
        #[arg(long)]
        discovery: Option<u16>,
        #[arg(long)]
        messaging: Option<u16>,
        #[arg(long)]
        file: Option<u16>,
    },
    /// Add a manual peer (host or IP; optional discovery port if the peer uses another).
    AddPeer {
        host: String,
        #[arg(long)]
        label: Option<String>,
        #[arg(long)]
        discovery_port: Option<u16>,
    },
    /// Enable or disable UDP broadcast discovery.
    Broadcast {
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
}

#[derive(Subcommand)]
enum DiagCmd {
    /// Send a probe to our own address and confirm the listener receives it.
    Loopback,
    /// Probe every broadcast target and count replies per target.
    Broadcast,
    /// Check that our TCP/UDP listeners are bound and reachable locally.
    Ports,
    /// Write one file with everything support needs about this device (no message
    /// text, no keys) and print where it is.
    Report,
}

/// The command dispatcher is one large async function. Its state is big enough to
/// overflow the 1 MB main-thread stack on Windows in a debug build, so it runs on a
/// thread with a generous stack instead of the main thread.
fn main() -> Result<()> {
    std::thread::Builder::new()
        .name("qtonz-cli".into())
        .stack_size(32 * 1024 * 1024)
        .spawn(|| {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?
                .block_on(run())
        })?
        .join()
        .map_err(|_| anyhow::anyhow!("the command stopped unexpectedly"))?
}

async fn run() -> Result<()> {
    let cli = Cli::parse();
    let paths = match &cli.data_dir {
        Some(d) => AppPaths::from_data_dir(d.clone()),
        None => AppPaths::default_dirs()?,
    };
    paths.ensure()?;
    qtonz_core::logging::init(&paths.logs_dir, &cli.log, true);

    match cli.cmd {
        Cmd::Ifaces { json, watch } => {
            let core = AppCore::start(paths).await?;
            let list = core.interfaces().await;
            if json {
                println!("{}", serde_json::to_string_pretty(&list)?);
            } else {
                print_ifaces(&list);
            }
            if watch {
                eprintln!("watching for interface changes (Ctrl+C to stop)…");
                let mut rx = core.bus().subscribe();
                while let Ok(ev) = rx.recv().await {
                    if let CoreEvent::InterfacesChanged(ch) = ev {
                        println!(
                            "\n[change] added={} removed={} changed={}",
                            ch.added.len(),
                            ch.removed.len(),
                            ch.changed.len()
                        );
                        if json {
                            println!("{}", serde_json::to_string_pretty(&ch)?);
                        } else {
                            print_ifaces(&ch.all);
                        }
                    }
                }
            }
            core.shutdown().await;
        }
        Cmd::Config { cmd } => config_cmd(&paths, cmd)?,
        Cmd::Status { json } => {
            let core = AppCore::start(paths).await?;
            let s = core.network_status().await;
            if json {
                println!("{}", serde_json::to_string_pretty(&s)?);
            } else {
                println!(
                    "LAN: {}  interfaces: {} ({} eligible)  primary: {} ({})",
                    if s.lan_connected {
                        "connected"
                    } else {
                        "not connected"
                    },
                    s.interfaces_total,
                    s.interfaces_eligible,
                    s.primary_ip.as_deref().unwrap_or("-"),
                    s.primary_interface.as_deref().unwrap_or("-"),
                );
                println!(
                    "ports: discovery udp/{}  messaging tcp/{}  files tcp/{}",
                    s.ports.discovery, s.ports.messaging, s.ports.file
                );
                println!(
                    "discovery: {}  devices: {} known / {} online  peers connected: {}  pending: {}  transfers: {}",
                    if s.discovery_active { "active" } else { "inactive" },
                    s.devices_known,
                    s.devices_online,
                    s.peers_online,
                    s.pending_messages,
                    s.active_transfers
                );
            }
            core.shutdown().await;
        }
        Cmd::Info => {
            let core = AppCore::start(paths).await?;
            println!("{}", serde_json::to_string_pretty(&core.app_info().await)?);
            core.shutdown().await;
        }
        Cmd::Firewall => {
            let cfg = AppConfig::load_or_create(&paths.config_path)?;
            let g = qtonz_core::platform::firewall_guidance(&cfg.discovery);
            println!("{}\n", g.summary);
            for c in &g.commands {
                println!("  {c}");
            }
            for n in &g.notes {
                println!("\nnote: {n}");
            }
        }
        Cmd::Run { seconds, json } => {
            let core = AppCore::start(paths).await?;
            let info = core.app_info().await;
            eprintln!(
                "running as {} [{}] — Ctrl+C to stop",
                info.device_name, info.fingerprint
            );
            let mut rx = core.bus().subscribe();
            let deadline = seconds.map(|s| tokio::time::Instant::now() + Duration::from_secs(s));
            loop {
                let ev = tokio::select! {
                    _ = tokio::signal::ctrl_c() => break,
                    _ = async { match deadline { Some(d) => tokio::time::sleep_until(d).await, None => std::future::pending().await } } => break,
                    ev = rx.recv() => match ev { Ok(ev) => ev, Err(_) => break },
                };
                match ev {
                    CoreEvent::DevicesChanged(list) => {
                        if json {
                            println!("{}", serde_json::to_string(&list)?);
                        } else if let Some(d) = list.first() {
                            println!(
                                "[seen] {} {:<24} {:<16} msg:{} {}",
                                d.fingerprint,
                                d.display_name,
                                d.addresses
                                    .first()
                                    .map(|a| a.ip.clone())
                                    .unwrap_or_default(),
                                d.addresses.first().map(|a| a.msg_port).unwrap_or(0),
                                d.addresses
                                    .first()
                                    .map(|a| a.source.clone())
                                    .unwrap_or_default(),
                            );
                        }
                    }
                    CoreEvent::NetworkStatus(s) if !json => {
                        eprintln!(
                            "[status] discovery={} devices={}/{} online",
                            if s.discovery_active {
                                "active"
                            } else {
                                "inactive"
                            },
                            s.devices_online,
                            s.devices_known
                        );
                    }
                    CoreEvent::DiscoveryStats(s) if json => {
                        println!("{}", serde_json::to_string(&s)?)
                    }
                    _ => {}
                }
            }
            core.shutdown().await;
        }
        Cmd::Discover { seconds, json } => {
            let core = AppCore::start(paths).await?;
            let _ = core.discovery_refresh().await;
            tokio::time::sleep(Duration::from_secs(seconds)).await;
            let list = core.devices().await;
            if json {
                println!("{}", serde_json::to_string_pretty(&list)?);
            } else {
                print_devices(&list);
            }
            core.shutdown().await;
        }
        Cmd::Devices { json } => {
            let core = AppCore::start(paths).await?;
            let list = core.devices().await;
            if json {
                println!("{}", serde_json::to_string_pretty(&list)?);
            } else {
                print_devices(&list);
            }
            core.shutdown().await;
        }
        Cmd::Stats => {
            let core = AppCore::start(paths).await?;
            tokio::time::sleep(Duration::from_secs(4)).await;
            println!("{}", serde_json::to_string_pretty(&core.discovery_stats())?);
            core.shutdown().await;
        }
        Cmd::Diag { cmd } => {
            let core = AppCore::start(paths).await?;
            tokio::time::sleep(Duration::from_millis(500)).await;
            match cmd {
                DiagCmd::Loopback => {
                    let r = core.loopback_test().await;
                    println!("{}", serde_json::to_string_pretty(&r)?);
                    if !r.ok {
                        core.shutdown().await;
                        std::process::exit(2);
                    }
                }
                DiagCmd::Broadcast => match core.broadcast_test().await {
                    Ok(r) => println!("{}", serde_json::to_string_pretty(&r)?),
                    Err(e) => {
                        eprintln!("broadcast test failed: {e}");
                        core.shutdown().await;
                        std::process::exit(2);
                    }
                },
                DiagCmd::Report => {
                    // Let discovery and connections settle so the report shows them.
                    tokio::time::sleep(Duration::from_secs(4)).await;
                    println!("{}", core.diagnostics_export().await?);
                }
                DiagCmd::Ports => {
                    let r = core.port_self_test().await;
                    for c in &r.checks {
                        println!(
                            "{:<4} {:<28} {:<22} {}  {}",
                            c.protocol,
                            c.label,
                            c.addr,
                            if c.ok { "OK  " } else { "FAIL" },
                            c.detail
                        );
                    }
                    if !r.all_ok {
                        core.shutdown().await;
                        std::process::exit(2);
                    }
                }
            }
            core.shutdown().await;
        }
        Cmd::Peer { cmd } => {
            let core = AppCore::start(paths).await?;
            tokio::time::sleep(Duration::from_millis(300)).await;
            match cmd {
                PeerCmd::Test {
                    host,
                    msg_port,
                    discovery_port,
                    json,
                } => {
                    let r = core
                        .test_peer(qtonz_net::ManualPeer {
                            label: host.clone(),
                            host,
                            msg_port,
                            discovery_port,
                            ..Default::default()
                        })
                        .await;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&r)?);
                    } else {
                        for s in &r.steps {
                            println!(
                                "{} {:<34} {:>5} ms  {}",
                                if s.ok { "OK  " } else { "FAIL" },
                                s.name,
                                s.duration_ms,
                                s.detail
                            );
                        }
                        println!("\n{}", r.summary);
                    }
                    core.shutdown().await;
                    if !r.reachable {
                        std::process::exit(2);
                    }
                }
            }
        }
        Cmd::Org { cmd } => org_cmd(paths, cmd).await?,
        Cmd::Enroll {
            admin_host,
            admin_port,
            name,
            token,
            timeout,
        } => {
            let core = AppCore::start(paths).await?;
            tokio::time::sleep(Duration::from_millis(500)).await;
            core.enroll_start(qtonz_core::api::identity::JoinRequest {
                display_name: name,
                admin_host,
                admin_port,
                token,
                designation: None,
            })
            .await?;
            let mut rx = core.bus().subscribe();
            let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout);
            let mut last_msg = String::new();
            let mut shown_sas = String::new();
            let mut code = 0;
            loop {
                let st = core.identity_status().await;
                if let Some(m) = &st.pending_message {
                    if *m != last_msg {
                        eprintln!("[{}] {m}", st.state);
                        last_msg = m.clone();
                    }
                }
                if let Some(s) = &st.pending_sas {
                    if s.code != shown_sas {
                        println!("\n  PAIRING CODE: {}   (administrator device {} at {})\n  Tell this code to the administrator and wait for approval.\n", s.code, s.admin_fingerprint, s.admin_addr);
                        shown_sas = s.code.clone();
                    }
                }
                if st.state == "enrolled" {
                    println!(
                        "Enrolled as {} ({}) in organization {}",
                        st.display_name.unwrap_or_default(),
                        st.employee_id.unwrap_or_default(),
                        st.org_name.unwrap_or_default()
                    );
                    break;
                }
                if st.state == "none"
                    && st
                        .pending_message
                        .as_deref()
                        .map(|m| m.starts_with("Rejected"))
                        .unwrap_or(false)
                {
                    code = 2;
                    break;
                }
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => { code = 130; break; }
                    _ = tokio::time::sleep_until(deadline) => { eprintln!("timed out"); code = 3; break; }
                    _ = rx.recv() => {}
                    _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                }
            }
            core.shutdown().await;
            if code != 0 {
                std::process::exit(code);
            }
        }
        Cmd::Admin { cmd } => admin_cmd(paths, cmd).await?,
        Cmd::Peers { seconds, json } => {
            let core = AppCore::start(paths).await?;
            let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
            loop {
                let peers = core.connected_peers().await;
                if json {
                    println!("{}", serde_json::to_string(&peers)?);
                } else {
                    println!(
                        "[{}] {} connected: {}",
                        chrono::Local::now().format("%H:%M:%S"),
                        peers.len(),
                        peers
                            .iter()
                            .map(|p| format!(
                                "{} ({}, {} {}ms)",
                                p.info.display_name, p.info.employee_id, p.direction, p.rtt_ms
                            ))
                            .collect::<Vec<_>>()
                            .join("; ")
                    );
                }
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => break,
                    _ = tokio::time::sleep_until(deadline) => break,
                    _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                }
            }
            core.shutdown().await;
        }
        Cmd::Audit { category, limit } => {
            let core = AppCore::start(paths).await?;
            let rows = core.audit_recent(category, limit).await;
            let mut t = Table::new();
            t.load_style(UTF8_FULL_CONDENSED);
            t.set_header(["Time", "Category", "Action", "Actor", "Subject", "Detail"]);
            for r in &rows {
                let when = chrono::DateTime::from_timestamp_millis(r.ts_ms)
                    .map(|d| {
                        d.with_timezone(&chrono::Local)
                            .format("%H:%M:%S")
                            .to_string()
                    })
                    .unwrap_or_default();
                t.add_row(vec![
                    Cell::new(when),
                    Cell::new(&r.category),
                    Cell::new(&r.action),
                    Cell::new(
                        r.actor_employee
                            .clone()
                            .or_else(|| r.actor_device.map(|d| d.short()))
                            .unwrap_or_default(),
                    ),
                    Cell::new(r.subject.clone().unwrap_or_default()),
                    Cell::new(r.detail.clone().unwrap_or_default()),
                ]);
            }
            println!("{t}");
            core.shutdown().await;
        }
        Cmd::Send {
            employee,
            text,
            wait,
        } => {
            let core = AppCore::start(paths).await?;
            let conv = core.open_dm(&employee).await?;
            let id = core.send_message(&conv, &text, None).await?;
            println!("stored  message {id} in conversation {conv}");
            let deadline = tokio::time::Instant::now() + Duration::from_secs(wait);
            let mut state = String::from("pending");
            let mut devices = 0;
            while tokio::time::Instant::now() < deadline {
                if let Some(m) = core
                    .messages(&conv, None, 500)
                    .await?
                    .into_iter()
                    .find(|m| m.message_id.to_string() == id)
                {
                    state = m.send_state.clone();
                    devices = m.delivered_devices;
                    if state == "delivered_all" || state == "stored" {
                        break;
                    }
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            match state.as_str() {
                "delivered_all" => println!("delivered to {devices} device(s) of {employee}"),
                "delivered_some" => println!(
                    "delivered to {devices} device(s); still queued for the others"
                ),
                "stored" => println!("{employee} has no active device yet; stored locally"),
                _ => println!(
                    "queued: no device of {employee} is reachable right now. It will be delivered when one connects (keep a peer running: qtonz-cli run)."
                ),
            }
            core.shutdown().await;
        }
        Cmd::Tail { seconds } => {
            let core = AppCore::start(paths).await?;
            let mut rx = core.bus().subscribe();
            let deadline = seconds.map(|s| tokio::time::Instant::now() + Duration::from_secs(s));
            // message id -> last printed (text, state), so edits and receipts show too.
            let mut seen: std::collections::HashMap<String, (Option<String>, String)> =
                std::collections::HashMap::new();
            loop {
                for c in core.conversations().await {
                    let id = c.row.conversation_id.to_string();
                    for m in core.messages(&id, None, 500).await.unwrap_or_default() {
                        let key = m.message_id.to_string();
                        let now = (m.text.clone(), m.send_state.clone());
                        if seen.get(&key) == Some(&now) {
                            continue;
                        }
                        let first = !seen.contains_key(&key);
                        seen.insert(key, now);
                        let when = chrono::DateTime::from_timestamp_millis(m.created_ms as i64)
                            .map(|d| {
                                d.with_timezone(&chrono::Local)
                                    .format("%H:%M:%S")
                                    .to_string()
                            })
                            .unwrap_or_default();
                        println!(
                            "[{when}] {:<10} {:<14} {}: {}{}{}  [{}]",
                            qtonz_core::source::label(&c.source),
                            c.display_title,
                            m.sender_employee,
                            match (&m.text, m.deleted_ms) {
                                (_, Some(_)) => "(deleted)".to_string(),
                                (Some(t), _) => t.clone(),
                                (None, None) => String::new(),
                            },
                            if m.edited_ms.is_some() && m.deleted_ms.is_none() {
                                " (edited)"
                            } else {
                                ""
                            },
                            if first { "" } else { "  (updated)" },
                            m.send_state
                        );
                        if first {
                            for a in &m.attachments {
                                println!(
                                    "           file: {} ({} bytes, {}) [{}]  id {}",
                                    a.name, a.size, a.mime, a.state, a.attachment_id
                                );
                            }
                        }
                    }
                }
                for b in core.broadcasts().await {
                    let key = format!("broadcast:{}", b.row.conversation_id);
                    let status = format!(
                        "{} recipient(s), {} confirmed, {} read",
                        b.row.recipient_count, b.row.delivered_count, b.row.read_count
                    );
                    let now = (b.row.text.clone(), status.clone());
                    if seen.get(&key) == Some(&now) {
                        continue;
                    }
                    let first = !seen.contains_key(&key);
                    seen.insert(key, now);
                    println!(
                        "[{}] {:<10} {:<14} {}: {}{}  [{}]  id {}",
                        clock(b.row.created_ms as i64),
                        qtonz_core::source::label(&b.source),
                        "Broadcast",
                        b.row.sender_employee,
                        match (&b.row.text, b.row.deleted_ms) {
                            (_, Some(_)) => "(deleted)".to_string(),
                            (Some(t), _) => t.clone(),
                            (None, None) => String::new(),
                        },
                        if first { "" } else { "  (updated)" },
                        status,
                        b.row.conversation_id
                    );
                }
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => break,
                    _ = async { match deadline { Some(d) => tokio::time::sleep_until(d).await, None => std::future::pending().await } } => break,
                    ev = rx.recv() => {
                        if matches!(ev, Err(tokio::sync::broadcast::error::RecvError::Closed)) { break; }
                        // Coalesce bursts.
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        while rx.try_recv().is_ok() {}
                    }
                }
            }
            core.shutdown().await;
        }
        Cmd::Dump {
            conversation_id,
            json,
        } => {
            let core = AppCore::start(paths).await?;
            match conversation_id {
                None => {
                    let list = core.conversations().await;
                    let st = core.sync_status().await;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&list)?);
                    } else {
                        let mut t = Table::new();
                        t.load_style(UTF8_FULL_CONDENSED);
                        t.set_header(["Conversation", "Source", "With", "Unread", "Last message"]);
                        for c in &list {
                            t.add_row(vec![
                                Cell::new(c.row.conversation_id.to_string()),
                                Cell::new(qtonz_core::source::label(&c.source)),
                                Cell::new(format!(
                                    "{} ({})",
                                    c.display_title,
                                    c.peer_employee.clone().unwrap_or_default()
                                )),
                                Cell::new(c.row.unread_count),
                                Cell::new(c.row.last_text.clone().unwrap_or_default()),
                            ]);
                        }
                        println!("{t}");
                        println!(
                            "{} conversation(s), {} event(s) stored, {} waiting for delivery",
                            st.conversations, st.events_total, st.pending_events
                        );
                    }
                }
                Some(id) => {
                    let events = core.dump_events(&id).await?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&events)?);
                    } else {
                        for e in &events {
                            println!(
                                "{} {} seq={:<4} lamport={:<4} {:<16} {} bytes  {}",
                                e.id,
                                e.author_device,
                                e.seq,
                                e.lamport,
                                e.kind,
                                e.body_len,
                                e.author_employee
                            );
                        }
                        println!("{} event(s)", events.len());
                    }
                }
            }
            core.shutdown().await;
        }
        Cmd::Backup { cmd } => {
            let core = AppCore::start(paths).await?;
            match cmd {
                BackupCmd::Now => {
                    let b = core.backup_now().await?;
                    println!("backup written: {} ({} bytes)", b.path, b.size_bytes);
                }
                BackupCmd::List => {
                    for b in core.backups() {
                        let when = chrono::DateTime::from_timestamp_millis(b.modified_ms as i64)
                            .map(|d| {
                                d.with_timezone(&chrono::Local)
                                    .format("%Y-%m-%d %H:%M:%S")
                                    .to_string()
                            })
                            .unwrap_or_default();
                        println!("{when}  {:>10} bytes  {}", b.size_bytes, b.path);
                    }
                }
                BackupCmd::Restore { file } => {
                    core.backup_restore(&file.display().to_string()).await?;
                    println!(
                        "database restored from {}. Anything newer than the backup is fetched from peers as they connect.",
                        file.display()
                    );
                }
            }
            core.shutdown().await;
        }
        Cmd::SendFile {
            to,
            path,
            caption,
            serve,
        } => {
            let core = AppCore::start(paths).await?;
            // A conversation id is a UUID; anything else is an employee id.
            let conv = if to.len() == 36 && to.matches('-').count() == 4 {
                to.clone()
            } else {
                core.open_dm(&to).await?
            };
            let id = core
                .send_file(&conv, &path.display().to_string(), &caption)
                .await?;
            println!("sent    message {id} in conversation {conv}");
            println!("serving the file for {serve}s (recipients fetch it from this device)…");
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = tokio::time::sleep(Duration::from_secs(serve)) => {}
            }
            core.shutdown().await;
        }
        Cmd::Files { conversation_id } => {
            let core = AppCore::start(paths).await?;
            let rows = core.conversation_files(&conversation_id).await?;
            let mut t = Table::new();
            t.load_style(UTF8_FULL_CONDENSED);
            t.set_header(["File", "Bytes", "Type", "State", "Message", "Attachment id"]);
            for a in &rows {
                t.add_row(vec![
                    Cell::new(&a.name),
                    Cell::new(a.size),
                    Cell::new(a.mime_sniffed.as_deref().unwrap_or(&a.mime)),
                    if a.state == "local" {
                        Cell::new("local").fg(Color::Green)
                    } else {
                        Cell::new(&a.state)
                    },
                    Cell::new(a.message_id.to_string()),
                    Cell::new(a.attachment_id.to_hex()),
                ]);
            }
            println!("{t}");
            core.shutdown().await;
        }
        Cmd::Fetch {
            message_id,
            attachment_id,
            timeout,
        } => {
            let core = AppCore::start(paths).await?;
            // Give the holders a moment to connect before asking.
            let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout);
            let mut started = false;
            let mut code = 3;
            while tokio::time::Instant::now() < deadline {
                if !started {
                    match core.download_attachment(&message_id, &attachment_id).await {
                        Ok(()) => started = true,
                        Err(e) if e.to_string().contains("reachable") => {}
                        Err(e) => {
                            eprintln!("{e:#}");
                            code = 1;
                            break;
                        }
                    }
                }
                let all = core.conversations().await;
                let mut found = None;
                for c in &all {
                    let id = c.row.conversation_id.to_string();
                    if let Some(a) = core
                        .conversation_files(&id)
                        .await?
                        .into_iter()
                        .find(|a| a.attachment_id.to_hex() == attachment_id.trim())
                    {
                        found = Some(a);
                        break;
                    }
                }
                match found {
                    Some(a) if a.state == "local" => {
                        println!(
                            "downloaded and verified: {}",
                            a.local_path.unwrap_or_default()
                        );
                        code = 0;
                        break;
                    }
                    Some(a) if (a.state == "failed" || a.state == "interrupted") && started => {
                        eprintln!(
                            "download {}: {}",
                            a.state,
                            a.transfer_error
                                .as_deref()
                                .unwrap_or("no reachable device could provide a matching file")
                        );
                        code = 2;
                        break;
                    }
                    _ => {}
                }
                if let Some(t) = core.transfers().first() {
                    println!("  {} / {} bytes", t.done_bytes, t.total_bytes);
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            if code == 3 {
                eprintln!("timed out: nobody who has this file was reachable");
            }
            core.shutdown().await;
            if code != 0 {
                std::process::exit(code);
            }
        }
        Cmd::Group { cmd } => {
            let core = AppCore::start(paths).await?;
            // Changes are stored and queued at once; stay up briefly so that devices
            // that are reachable receive them now rather than at the next start.
            let mut linger = Duration::from_secs(3);
            match cmd {
                GroupCmd::Create {
                    name,
                    description,
                    members,
                    share_history,
                } => {
                    let id = core
                        .create_group(qtonz_core::api::messaging::CreateGroupRequest {
                            name,
                            description,
                            members,
                            permissions: share_history.then_some(
                                qtonz_core::api::messaging::GroupPermissionsView {
                                    allow_member_invite: false,
                                    allow_member_post: true,
                                    share_history_on_join: true,
                                },
                            ),
                        })
                        .await?;
                    println!("group created: {id}");
                }
                GroupCmd::Info { conversation_id } => {
                    let g = core.group_info(&conversation_id).await?;
                    println!("{}  ({})", g.name, g.conversation_id);
                    if !g.description.is_empty() {
                        println!("{}", g.description);
                    }
                    println!(
                        "created by {} · members may invite: {} · members may post: {} · history for newcomers: {}",
                        g.created_by,
                        g.permissions.allow_member_invite,
                        g.permissions.allow_member_post,
                        g.permissions.share_history_on_join
                    );
                    for m in &g.members {
                        println!("  {:<10} {:<24} {}", m.employee_id, m.display_name, m.role);
                    }
                    println!(
                        "you are: {}",
                        g.my_role.as_deref().unwrap_or("not a member any more")
                    );
                    linger = Duration::ZERO;
                }
                GroupCmd::Send {
                    conversation_id,
                    text,
                    wait,
                } => {
                    let id = core.send_message(&conversation_id, &text, None).await?;
                    println!("stored  message {id}");
                    linger = Duration::from_secs(wait);
                }
                GroupCmd::Add {
                    conversation_id,
                    employee,
                } => {
                    core.group_add_member(&conversation_id, &employee).await?;
                    println!("{employee} added");
                }
                GroupCmd::Remove {
                    conversation_id,
                    employee,
                } => {
                    core.group_remove_member(&conversation_id, &employee)
                        .await?;
                    println!("{employee} removed");
                }
                GroupCmd::Leave { conversation_id } => {
                    core.group_leave(&conversation_id).await?;
                    println!("you left the group");
                }
                GroupCmd::Admin {
                    conversation_id,
                    employee,
                    revoke,
                } => {
                    core.group_set_admin(&conversation_id, &employee, !revoke)
                        .await?;
                    println!(
                        "{employee} is {} an administrator",
                        if revoke { "no longer" } else { "now" }
                    );
                }
                GroupCmd::Rename {
                    conversation_id,
                    name,
                } => {
                    core.group_update(&conversation_id, Some(name), None, None)
                        .await?;
                    println!("renamed");
                }
            }
            tokio::time::sleep(linger).await;
            let pending = core.network_status().await.pending_messages;
            if pending > 0 {
                println!("{pending} event(s) still waiting for devices that are not reachable");
            }
            core.shutdown().await;
        }
        Cmd::React {
            conversation_id,
            message_id,
            emoji,
            remove,
        } => {
            let core = AppCore::start(paths).await?;
            core.react(&conversation_id, &message_id, &emoji, remove)
                .await?;
            println!(
                "{}",
                if remove {
                    "reaction removed"
                } else {
                    "reacted"
                }
            );
            tokio::time::sleep(Duration::from_secs(3)).await;
            core.shutdown().await;
        }
        Cmd::Delete {
            conversation_id,
            message_id,
            for_me,
            wait,
        } => {
            let core = AppCore::start(paths).await?;
            if for_me {
                core.delete_message_for_me(&message_id).await?;
                println!("hidden on this device; nothing was sent to anyone");
            } else {
                core.delete_message(&conversation_id, &message_id).await?;
                tokio::time::sleep(Duration::from_secs(wait)).await;
                print_deletion(&core, &message_id).await?;
            }
            core.shutdown().await;
        }
        Cmd::DeletionStatus { message_id } => {
            let core = AppCore::start(paths).await?;
            tokio::time::sleep(Duration::from_secs(3)).await;
            print_deletion(&core, &message_id).await?;
            core.shutdown().await;
        }
        Cmd::Notifications { mark_read } => {
            let core = AppCore::start(paths).await?;
            if mark_read {
                core.notifications_mark_read(None).await?;
            }
            let list = core.notifications().await;
            println!("{} unread", core.notifications_unread().await);
            let mut t = Table::new();
            t.load_style(UTF8_FULL_CONDENSED);
            t.set_header([
                "When", "Who", "Reaction", "Source", "Where", "Message", "Read",
            ]);
            for n in &list {
                t.add_row(vec![
                    Cell::new(clock(n.row.ts_ms)),
                    Cell::new(&n.actor_name),
                    Cell::new(n.row.emoji.clone().unwrap_or_default()),
                    Cell::new(qtonz_core::source::label(&n.source)),
                    Cell::new(&n.place),
                    Cell::new(n.excerpt.clone().unwrap_or_else(|| "(deleted)".into())),
                    Cell::new(if n.row.is_read { "yes" } else { "" }),
                ]);
            }
            println!("{t}");
            core.shutdown().await;
        }
        Cmd::Channel { cmd } => {
            let core = AppCore::start(paths).await?;
            let mut linger = Duration::from_secs(3);
            match cmd {
                ChannelCmd::Create {
                    department,
                    name,
                    description,
                } => {
                    let id = core
                        .channel_create(qtonz_core::api::messaging::CreateChannelRequest {
                            department_id: department,
                            name,
                            description,
                        })
                        .await?;
                    println!("channel created: {id}");
                }
                ChannelCmd::List => {
                    linger = Duration::ZERO;
                    println!(
                        "permission to create channels: {}",
                        if core.channel_can_create().await {
                            "yes"
                        } else {
                            "no"
                        }
                    );
                    let mut t = Table::new();
                    t.load_style(UTF8_FULL_CONDENSED);
                    t.set_header([
                        "Channel",
                        "Name",
                        "Department",
                        "Members",
                        "Member",
                        "Unread",
                    ]);
                    for c in core.conversations().await {
                        if c.row.kind != "channel" {
                            continue;
                        }
                        t.add_row(vec![
                            Cell::new(c.row.conversation_id.to_string()),
                            Cell::new(&c.display_title),
                            Cell::new(c.department_name.clone().unwrap_or_default()),
                            Cell::new(c.row.members.join(", ")),
                            Cell::new(if c.i_am_member { "yes" } else { "no" }),
                            Cell::new(c.row.unread_count),
                        ]);
                    }
                    println!("{t}");
                }
                ChannelCmd::Send {
                    conversation_id,
                    text,
                    wait,
                } => {
                    let id = core.send_message(&conversation_id, &text, None).await?;
                    println!("stored  message {id}");
                    linger = Duration::from_secs(wait);
                }
            }
            tokio::time::sleep(linger).await;
            let pending = core.network_status().await.pending_messages;
            if pending > 0 {
                println!("{pending} event(s) still waiting for devices that are not reachable");
            }
            core.shutdown().await;
        }
        Cmd::Broadcast { cmd } => {
            let core = AppCore::start(paths).await?;
            let mut linger = Duration::from_secs(3);
            match cmd {
                BroadcastCmd::Send {
                    text,
                    departments,
                    to,
                    files,
                    wait,
                } => {
                    let audience = if !departments.is_empty() {
                        "departments"
                    } else if !to.is_empty() {
                        "selected"
                    } else {
                        "everyone"
                    };
                    let id = core
                        .broadcast_send(qtonz_core::api::messaging::SendBroadcastRequest {
                            audience: audience.into(),
                            departments,
                            recipients: to,
                            text,
                            files: files.iter().map(|p| p.display().to_string()).collect(),
                        })
                        .await?;
                    let st = core.broadcast_status(&id).await?;
                    println!(
                        "{} broadcast {id} stored for {} recipient(s)",
                        qtonz_core::source::label(&st.broadcast.source),
                        st.broadcast.row.recipient_count
                    );
                    tokio::time::sleep(Duration::from_secs(wait)).await;
                    linger = Duration::ZERO;
                    let st = core.broadcast_status(&id).await?;
                    println!(
                        "confirmed by {} of {}; the others get it when their computer is on while this one, or another recipient, is running",
                        st.broadcast.row.delivered_count, st.broadcast.row.recipient_count
                    );
                }
                BroadcastCmd::List { json } => {
                    linger = Duration::ZERO;
                    let list = core.broadcasts().await;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&list)?);
                    } else {
                        let mut t = Table::new();
                        t.load_style(UTF8_FULL_CONDENSED);
                        t.set_header([
                            "Broadcast",
                            "Source",
                            "From",
                            "Sent",
                            "Recipients",
                            "Confirmed",
                            "Read",
                            "Unread",
                            "Text",
                        ]);
                        for b in &list {
                            t.add_row(vec![
                                Cell::new(b.row.conversation_id.to_string()),
                                Cell::new(qtonz_core::source::label(&b.source)),
                                Cell::new(format!("{} ({})", b.sender_name, b.row.sender_employee)),
                                Cell::new(clock(b.row.created_ms as i64)),
                                Cell::new(b.row.recipient_count),
                                Cell::new(b.row.delivered_count),
                                Cell::new(b.row.read_count),
                                Cell::new(if b.row.unread_count > 0 { "yes" } else { "" }),
                                Cell::new(match (&b.row.text, b.row.deleted_ms) {
                                    (_, Some(_)) => "(deleted)".to_string(),
                                    (Some(t), _) => t.clone(),
                                    (None, None) => String::new(),
                                }),
                            ]);
                        }
                        println!("{t}");
                    }
                }
                BroadcastCmd::Status {
                    conversation_id,
                    json,
                } => {
                    linger = Duration::ZERO;
                    let st = core.broadcast_status(&conversation_id).await?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&st)?);
                    } else {
                        let b = &st.broadcast;
                        println!(
                            "{} broadcast from {} ({})",
                            qtonz_core::source::label(&b.source),
                            b.sender_name,
                            b.row.sender_employee
                        );
                        println!(
                            "{} recipient(s): {} confirmed to have it, {} read (as known to this device)",
                            b.row.recipient_count, b.row.delivered_count, b.row.read_count
                        );
                        let mut t = Table::new();
                        t.load_style(UTF8_FULL_CONDENSED);
                        t.set_header(["Employee", "Name", "Has it", "Read"]);
                        for r in &st.recipients {
                            t.add_row(vec![
                                Cell::new(&r.employee_id),
                                Cell::new(&r.display_name),
                                Cell::new(
                                    r.delivered_ms
                                        .map(clock)
                                        .unwrap_or_else(|| "not known".into()),
                                ),
                                Cell::new(r.read_ms.map(clock).unwrap_or_default()),
                            ]);
                        }
                        println!("{t}");
                        for r in &b.reactions {
                            println!("reaction {} from {}", r.emoji, r.employee_id);
                        }
                        for a in &b.attachments {
                            println!(
                                "file: {} ({} bytes, {}) [{}]  id {}",
                                a.name, a.size, a.mime, a.state, a.attachment_id
                            );
                        }
                    }
                }
                BroadcastCmd::Read { conversation_id } => {
                    core.mark_read(&conversation_id).await?;
                    println!("marked as read");
                }
                BroadcastCmd::React {
                    conversation_id,
                    emoji,
                    remove,
                } => {
                    core.react(&conversation_id, &conversation_id, &emoji, remove)
                        .await?;
                    println!(
                        "{}",
                        if remove {
                            "reaction removed"
                        } else {
                            "reacted"
                        }
                    );
                }
                BroadcastCmd::Delete { conversation_id } => {
                    core.delete_message(&conversation_id, &conversation_id)
                        .await?;
                    println!("deleted here; other devices remove it as they receive the deletion");
                }
            }
            tokio::time::sleep(linger).await;
            let pending = core.network_status().await.pending_messages;
            if pending > 0 {
                println!("{pending} event(s) still waiting for devices that are not reachable");
            }
            core.shutdown().await;
        }
        Cmd::Connections { limit, json } => {
            let core = AppCore::start(paths).await?;
            let rows = core.recent_connections(limit).await;
            if json {
                println!("{}", serde_json::to_string_pretty(&rows)?);
            } else {
                let mut t = Table::new();
                t.load_style(UTF8_FULL_CONDENSED);
                t.set_header(["Time", "Dir", "Remote", "Phase", "Outcome", "Detail", "ms"]);
                for r in &rows {
                    let when = chrono::DateTime::from_timestamp_millis(r.ts_ms)
                        .map(|d| {
                            d.with_timezone(&chrono::Local)
                                .format("%H:%M:%S")
                                .to_string()
                        })
                        .unwrap_or_else(|| r.ts_ms.to_string());
                    t.add_row(vec![
                        Cell::new(when),
                        Cell::new(&r.direction),
                        Cell::new(r.remote_addr.clone().unwrap_or_default()),
                        Cell::new(&r.phase),
                        if r.outcome == "ok" {
                            Cell::new("ok").fg(Color::Green)
                        } else {
                            Cell::new("fail").fg(Color::Red)
                        },
                        Cell::new(r.detail.clone().unwrap_or_default()),
                        Cell::new(r.duration_ms.map(|d| d.to_string()).unwrap_or_default()),
                    ]);
                }
                println!("{t}");
            }
            core.shutdown().await;
        }
    }
    Ok(())
}

/// Print what this device knows about a deletion for everyone.
async fn print_deletion(core: &AppCore, message_id: &str) -> Result<()> {
    match core.deletion_status(message_id).await? {
        None => println!("this message has not been deleted for everyone"),
        Some(st) if !st.issued_here => println!(
            "deleted by {} ({}); the deletion was issued on another device, which is the one that knows how far it has got",
            st.deleted_by_name, st.kind
        ),
        Some(st) => {
            println!(
                "deleted here; confirmed by {} of {} other device(s)",
                st.confirmed,
                st.targets.len()
            );
            for t in &st.targets {
                println!(
                    "  {:<20} {:<16} {}",
                    t.display_name,
                    t.device_name,
                    match t.confirmed_ms {
                        Some(ms) => format!("removed, confirmed {}", clock(ms)),
                        None => "not confirmed yet".into(),
                    }
                );
            }
        }
    }
    Ok(())
}

/// Local wall-clock time of a millisecond timestamp.
fn clock(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|d| {
            d.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}

async fn org_cmd(paths: AppPaths, cmd: OrgCmd) -> Result<()> {
    let core = AppCore::start(paths).await?;
    match cmd {
        OrgCmd::Create {
            name,
            display_name,
            department,
            designation,
            passphrase,
        } => {
            let r = core
                .org_create(qtonz_core::api::identity::CreateOrgRequest {
                    org_name: name,
                    display_name,
                    department_id: department.clone(),
                    department_name: department,
                    designation,
                    export_passphrase: passphrase,
                })
                .await?;
            println!("organization created: {}\nyour employee ID: {}\norganization key exported to: {}\nKEEP THAT FILE SAFE: without it no new devices can ever be enrolled.", r.org_id, r.employee_id, r.export_path);
        }
        OrgCmd::Export { passphrase, path } => {
            let p = core.org_export_key(&passphrase, path).await?;
            println!("exported to {p}");
        }
        OrgCmd::Status => {
            println!(
                "{}",
                serde_json::to_string_pretty(&core.identity_status().await)?
            );
        }
        OrgCmd::Reset { yes } => {
            if !yes {
                eprintln!("this forgets the organization, all trusted devices and the organization key on this device; re-run with --yes");
                core.shutdown().await;
                std::process::exit(2);
            }
            core.identity_reset().await?;
            println!("identity reset; this device is no longer a member of any organization");
        }
    }
    core.shutdown().await;
    Ok(())
}

async fn admin_cmd(paths: AppPaths, cmd: AdminCmd) -> Result<()> {
    let core = AppCore::start(paths).await?;
    match cmd {
        AdminCmd::Pending { seconds } => {
            tokio::time::sleep(Duration::from_secs(seconds)).await;
            let p = core.pending_enrollments().await;
            if p.is_empty() {
                println!("no pending enrollment requests");
            }
            for e in &p {
                println!(
                    "{}  {}  {} <{}>  device {}  SAS {}  from {}  {}s left",
                    e.row.request_id,
                    e.row.requested_employee.clone().unwrap_or_default(),
                    e.row.requested_name.clone().unwrap_or_default(),
                    e.row.device_name.clone().unwrap_or_default(),
                    e.row.device_id.fingerprint(),
                    e.row.sas_code.clone().unwrap_or_default(),
                    e.row.remote_addr.clone().unwrap_or_default(),
                    e.seconds_left
                );
            }
        }
        AdminCmd::Approve {
            request_id,
            employee,
            department,
            designation,
            admin,
        } => {
            let s = core
                .admin_approve(
                    &request_id,
                    qtonz_identity::authorization::AuthorizationRequest {
                        employee_id: employee,
                        display_name: String::new(),
                        department_id: department,
                        designation,
                        roles: if admin { vec!["admin".into()] } else { vec![] },
                        device_name: String::new(),
                        platform: String::new(),
                        expires_days: None,
                    },
                )
                .await?;
            println!(
                "approved {} ({}) device {}",
                s.display_name, s.employee_id, s.fingerprint
            );
        }
        AdminCmd::Reject { request_id, reason } => {
            core.admin_reject(&request_id, &reason).await?;
            println!("rejected {request_id}");
        }
        AdminCmd::Serve {
            seconds,
            auto_approve,
            department,
            designation,
        } => {
            if !core.has_org_key() {
                eprintln!("this device does not hold the organization key");
                core.shutdown().await;
                std::process::exit(2);
            }
            eprintln!("accepting enrollment requests for {seconds}s (Ctrl+C to stop)");
            let mut rx = core.bus().subscribe();
            let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
            let mut seen: std::collections::HashSet<String> = Default::default();
            loop {
                for e in core.pending_enrollments().await {
                    if !seen.insert(e.row.request_id.clone()) {
                        continue;
                    }
                    println!(
                        "\n  REQUEST {}  {} <{}> on {}  device {}  from {}\n  PAIRING CODE SHOWN ON THAT DEVICE MUST READ: {}\n",
                        e.row.request_id,
                        e.row.requested_name.clone().unwrap_or_default(),
                        e.row.requested_employee.clone().unwrap_or_default(),
                        e.row.device_name.clone().unwrap_or_default(),
                        e.row.device_id.fingerprint(),
                        e.row.remote_addr.clone().unwrap_or_default(),
                        e.row.sas_code.clone().unwrap_or_default()
                    );
                    if auto_approve {
                        match core
                            .admin_approve(
                                &e.row.request_id,
                                qtonz_identity::authorization::AuthorizationRequest {
                                    employee_id: String::new(),
                                    display_name: String::new(),
                                    department_id: department.clone(),
                                    designation: designation.clone(),
                                    roles: vec![],
                                    device_name: String::new(),
                                    platform: String::new(),
                                    expires_days: None,
                                },
                            )
                            .await
                        {
                            Ok(s) => {
                                println!("  auto-approved {} ({})", s.display_name, s.employee_id)
                            }
                            Err(err) => println!("  approval failed: {err:#}"),
                        }
                    } else {
                        println!("  approve with: qtonz-cli admin approve {}   (in another terminal, same --data-dir)", e.row.request_id);
                    }
                }
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => break,
                    _ = tokio::time::sleep_until(deadline) => break,
                    _ = rx.recv() => {}
                    _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                }
            }
        }
        AdminCmd::Devices { json } => {
            let v = core.directory_view().await;
            if json {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                println!(
                    "organization: {}  directory v{}  revocations v{}  policy v{}",
                    v.org_name, v.versions.directory, v.versions.revocation, v.versions.policy
                );
                let mut t = Table::new();
                t.load_style(UTF8_FULL_CONDENSED);
                t.set_header([
                    "Fingerprint",
                    "Employee",
                    "Name",
                    "Device",
                    "Admin",
                    "Status",
                    "Trust",
                    "Connected",
                ]);
                for d in &v.devices {
                    t.add_row(vec![
                        Cell::new(&d.fingerprint),
                        Cell::new(&d.employee_id),
                        Cell::new(&d.display_name),
                        Cell::new(&d.device_name),
                        Cell::new(if d.is_admin { "yes" } else { "" }),
                        if d.status == "active" {
                            Cell::new("active").fg(Color::Green)
                        } else {
                            Cell::new(&d.status).fg(Color::Red)
                        },
                        Cell::new(&d.trust),
                        Cell::new(if d.connected { "yes" } else { "" }),
                    ]);
                }
                println!("{t}");
            }
        }
        AdminCmd::Revoke { device_id, reason } => {
            // Give the peer manager a moment to connect so the revocation is pushed
            // to online devices before this one-shot command exits.
            for _ in 0..12 {
                if !core.connected_peers().await.is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            let online = core.connected_peers().await.len();
            core.admin_revoke_device(&device_id, &reason).await?;
            tokio::time::sleep(Duration::from_secs(2)).await;
            let p = core.propagation_view().await;
            println!(
                "revoked {device_id}; revocation list v{} pushed to {online} connected device(s). Offline devices receive it when they next connect to any peer.",
                p.current.revocation
            );
        }
        AdminCmd::ChannelCreator { employee, revoke } => {
            for _ in 0..12 {
                if !core.connected_peers().await.is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            core.admin_set_channel_creator(&employee, !revoke).await?;
            tokio::time::sleep(Duration::from_secs(2)).await;
            let dv = core.directory_view().await;
            println!(
                "{employee} {} create department channels (directory v{})",
                if revoke { "can no longer" } else { "may now" },
                dv.versions.directory
            );
        }
        AdminCmd::Preauth {
            employee,
            display_name,
            department,
            designation,
            days,
        } => {
            let r = core
                .admin_create_preauth(
                    qtonz_identity::documents::EmployeeRecord {
                        employee_id: employee,
                        display_name,
                        department_id: department,
                        designation,
                        email: String::new(),
                        is_admin: false,
                        status: "active".into(),
                        name_revision: 0,
                    },
                    days,
                )
                .await?;
            println!(
                "pre-authorization token for {}: {}   (valid {} days, single use)",
                r.employee_id, r.token, days
            );
        }
        AdminCmd::SettingsPassword { password } => {
            let v = core.admin_set_settings_password(&password).await?;
            println!("settings password set; policy v{v} published (it carries only the hash)");
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
        AdminCmd::Policy {
            networks,
            seeds,
            auto_download_mb,
            edit_window_min,
            share_history,
            lock_minutes,
        } => {
            let mut p = core.current_policy().await;
            let list =
                |v: Vec<String>| -> Vec<String> { v.into_iter().filter(|x| x != "none").collect() };
            let changing = !networks.is_empty()
                || !seeds.is_empty()
                || auto_download_mb.is_some()
                || edit_window_min.is_some()
                || share_history.is_some()
                || lock_minutes.is_some();
            if !networks.is_empty() {
                p.broadcast_targets = list(networks);
            }
            if !seeds.is_empty() {
                p.seed_peers = list(seeds);
            }
            if let Some(v) = auto_download_mb {
                p.auto_download_mb = v;
            }
            if let Some(v) = edit_window_min {
                p.message_edit_window_min = v;
            }
            if let Some(v) = share_history {
                p.share_history_on_join = v;
            }
            if let Some(v) = lock_minutes {
                p.settings_lock_minutes = v;
            }
            if changing {
                let v = core.admin_publish_policy(p.clone()).await?;
                println!("policy v{v} published; connected devices receive it now, the others when they connect");
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
            println!(
                "announce to networks : {}",
                if p.broadcast_targets.is_empty() {
                    "(none added)".into()
                } else {
                    p.broadcast_targets.join(", ")
                }
            );
            println!(
                "seed peers           : {}",
                if p.seed_peers.is_empty() {
                    "(none)".into()
                } else {
                    p.seed_peers.join(", ")
                }
            );
            println!("auto-download images : up to {} MB", p.auto_download_mb);
            println!(
                "message edit window  : {}",
                if p.message_edit_window_min == 0 {
                    "no limit".into()
                } else {
                    format!("{} min", p.message_edit_window_min)
                }
            );
            println!(
                "new groups share history with newcomers: {}",
                p.share_history_on_join
            );
        }
        AdminCmd::PullAudit {
            device_id,
            limit,
            wait,
        } => {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(wait);
            let rows = loop {
                match core.admin_pull_audit(&device_id, 0, limit).await {
                    Ok(rows) => break rows,
                    Err(e)
                        if e.to_string().contains("not connected")
                            && tokio::time::Instant::now() < deadline =>
                    {
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                    Err(e) => {
                        core.shutdown().await;
                        return Err(e);
                    }
                }
            };
            let mut t = Table::new();
            t.load_style(UTF8_FULL_CONDENSED);
            t.set_header(["Time", "Category", "Action", "Actor", "Subject", "Detail"]);
            for r in &rows {
                let when = chrono::DateTime::from_timestamp_millis(r.ts_ms)
                    .map(|d| {
                        d.with_timezone(&chrono::Local)
                            .format("%m-%d %H:%M:%S")
                            .to_string()
                    })
                    .unwrap_or_default();
                t.add_row(vec![
                    Cell::new(when),
                    Cell::new(&r.category),
                    Cell::new(&r.action),
                    Cell::new(
                        r.actor_employee
                            .clone()
                            .or_else(|| r.actor_device.map(|d| d.short()))
                            .unwrap_or_default(),
                    ),
                    Cell::new(r.subject.clone().unwrap_or_default()),
                    Cell::new(r.detail.clone().unwrap_or_default()),
                ]);
            }
            println!("{t}");
            println!("{} row(s) from that device's log", rows.len());
        }
        AdminCmd::Propagation => {
            let p = core.propagation_view().await;
            println!(
                "current: directory v{}  revocations v{}  policy v{}",
                p.current.directory, p.current.revocation, p.current.policy
            );
            let mut t = Table::new();
            t.load_style(UTF8_FULL_CONDENSED);
            t.set_header([
                "Device",
                "Employee",
                "Connected",
                "Directory",
                "Revocations",
                "Policy",
            ]);
            for r in &p.rows {
                t.add_row(vec![
                    Cell::new(format!("{} ({})", r.device_name, r.fingerprint)),
                    Cell::new(&r.employee_id),
                    Cell::new(if r.connected { "yes" } else { "no" }),
                    Cell::new(format!(
                        "v{}{}",
                        r.acked.directory,
                        if r.acked.directory < p.current.directory {
                            " ✗"
                        } else {
                            " ✓"
                        }
                    )),
                    Cell::new(format!(
                        "v{}{}",
                        r.acked.revocation,
                        if r.acked.revocation < p.current.revocation {
                            " ✗"
                        } else {
                            " ✓"
                        }
                    )),
                    Cell::new(format!(
                        "v{}{}",
                        r.acked.policy,
                        if r.acked.policy < p.current.policy {
                            " ✗"
                        } else {
                            " ✓"
                        }
                    )),
                ]);
            }
            println!("{t}");
        }
    }
    core.shutdown().await;
    Ok(())
}

fn config_cmd(paths: &AppPaths, cmd: ConfigCmd) -> Result<()> {
    let fail = |issues: &[qtonz_net::config::ConfigIssue]| {
        for i in issues {
            eprintln!("{}: {}", i.field, i.message);
        }
        std::process::exit(2);
    };
    match cmd {
        ConfigCmd::Show => {
            let cfg = AppConfig::load_or_create(&paths.config_path)?;
            println!("{}", serde_json::to_string_pretty(&cfg)?);
        }
        ConfigCmd::Path => println!("{}", paths.config_path.display()),
        ConfigCmd::Validate => {
            let cfg = AppConfig::load_or_create(&paths.config_path)?;
            let issues = cfg.validate();
            if issues.is_empty() {
                println!("OK: {} is valid", paths.config_path.display());
            } else {
                fail(&issues);
            }
        }
        ConfigCmd::Reset => {
            AppConfig::default().save(&paths.config_path)?;
            println!("reset {}", paths.config_path.display());
        }
        ConfigCmd::SetPorts {
            discovery,
            messaging,
            file,
        } => {
            let mut cfg = AppConfig::load_or_create(&paths.config_path)?;
            if let Some(p) = discovery {
                cfg.discovery.discovery_port = p;
            }
            if let Some(p) = messaging {
                cfg.discovery.messaging_port = p;
            }
            if let Some(p) = file {
                cfg.discovery.file_port = p;
            }
            let issues = cfg.validate();
            if !issues.is_empty() {
                fail(&issues);
            }
            cfg.save(&paths.config_path)?;
            println!(
                "ports: discovery={} messaging={} file={}",
                cfg.discovery.discovery_port, cfg.discovery.messaging_port, cfg.discovery.file_port
            );
        }
        ConfigCmd::AddPeer {
            host,
            label,
            discovery_port,
        } => {
            let mut cfg = AppConfig::load_or_create(&paths.config_path)?;
            cfg.discovery.manual_peers.push(qtonz_net::ManualPeer {
                label: label.unwrap_or_else(|| host.clone()),
                host: host.clone(),
                discovery_port,
                ..Default::default()
            });
            let issues = cfg.validate();
            if !issues.is_empty() {
                fail(&issues);
            }
            cfg.save(&paths.config_path)?;
            println!("added manual peer {host}");
        }
        ConfigCmd::Broadcast { state } => {
            let mut cfg = AppConfig::load_or_create(&paths.config_path)?;
            cfg.discovery.udp_broadcast = state == "on";
            cfg.save(&paths.config_path)?;
            println!("udp_broadcast = {}", cfg.discovery.udp_broadcast);
        }
    }
    Ok(())
}

fn print_ifaces(list: &[qtonz_net::NetInterface]) {
    let mut t = Table::new();
    t.load_style(UTF8_FULL_CONDENSED);
    t.set_header([
        "Interface",
        "Type",
        "IPv4",
        "Mask",
        "Broadcast",
        "Gateway",
        "State",
        "Discovery",
    ]);
    for i in list {
        let state = if i.is_up { "up" } else { "down" };
        let disc = if i.eligible {
            Cell::new("eligible").fg(Color::Green)
        } else {
            Cell::new(i.ineligible_reason.clone().unwrap_or_default()).fg(Color::DarkGrey)
        };
        let name = if i.is_default {
            format!("{} *", i.friendly_name)
        } else {
            i.friendly_name.clone()
        };
        t.add_row(vec![
            Cell::new(name),
            Cell::new(i.kind.label()),
            Cell::new(i.ipv4.map(|a| a.to_string()).unwrap_or_default()),
            Cell::new(i.netmask.map(|a| a.to_string()).unwrap_or_default()),
            Cell::new(i.broadcast.map(|a| a.to_string()).unwrap_or_default()),
            Cell::new(i.gateway.map(|a| a.to_string()).unwrap_or_default()),
            Cell::new(state),
            disc,
        ]);
    }
    println!("{t}");
    println!("* = default route");
}

fn print_devices(list: &[DiscoveredDevice]) {
    if list.is_empty() {
        println!("no devices discovered");
        return;
    }
    let mut t = Table::new();
    t.load_style(UTF8_FULL_CONDENSED);
    t.set_header([
        "Fingerprint",
        "Name",
        "Employee",
        "Address",
        "Ports",
        "Source",
        "Seen",
        "State",
    ]);
    for d in list {
        let a = d.addresses.first();
        t.add_row(vec![
            Cell::new(&d.fingerprint),
            Cell::new(&d.display_name),
            Cell::new(d.employee_id.clone().unwrap_or_default()),
            Cell::new(a.map(|a| a.ip.clone()).unwrap_or_default()),
            Cell::new(
                a.map(|a| format!("{}/{}", a.msg_port, a.file_port))
                    .unwrap_or_default(),
            ),
            Cell::new(a.map(|a| a.source.clone()).unwrap_or_default()),
            Cell::new(format!("{}×", d.seen_count)),
            if d.online {
                Cell::new("online · unauthorized").fg(Color::Yellow)
            } else {
                Cell::new("offline").fg(Color::DarkGrey)
            },
        ]);
    }
    println!("{t}");
}
