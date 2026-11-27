//! What the application does while it starts, reported step by step so that the
//! startup screen can show real progress instead of an animation that means nothing.
//!
//! The steps are the nine of the requirement. Two of them are carried out in the
//! opposite order to the list there: the trusted devices are loaded *before* the
//! listeners and UDP discovery are started, because a device that announces itself
//! must be checked against that list from the first packet on. They are shown in the
//! order in which they really happen.
//!
//! Nothing here waits for something that may never come. The two steps that depend
//! on other computers (connections, pending messages) are given a short time and then
//! reported as they stand; the work continues in the background as it always has.

use crate::app::AppCore;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use ts_rs::TS;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum StartupStep {
    Config,
    Database,
    Networking,
    Interfaces,
    TrustedPeers,
    Discovery,
    Connections,
    Sync,
    /// Reported by the desktop shell: the core cannot open a window.
    Dashboard,
}

impl StartupStep {
    /// In the order in which they are carried out.
    pub const ALL: [StartupStep; 9] = [
        StartupStep::Config,
        StartupStep::Database,
        StartupStep::Networking,
        StartupStep::Interfaces,
        StartupStep::TrustedPeers,
        StartupStep::Discovery,
        StartupStep::Connections,
        StartupStep::Sync,
        StartupStep::Dashboard,
    ];

    pub fn label(self) -> &'static str {
        match self {
            StartupStep::Config => "Load configuration",
            StartupStep::Database => "Initialize SQLite database",
            StartupStep::Networking => "Initialize networking engine",
            StartupStep::Interfaces => "Detect network interfaces",
            StartupStep::TrustedPeers => "Load trusted peers",
            StartupStep::Discovery => "Start UDP discovery",
            StartupStep::Connections => "Establish available peer connections",
            StartupStep::Sync => "Synchronize pending messages",
            StartupStep::Dashboard => "Open main dashboard",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum StepState {
    Running,
    Done,
    /// Finished, with something the user should know (no network, nobody reachable).
    Warning,
    /// Not applicable right now (not enrolled, no network).
    Skipped,
    /// The application cannot start.
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct StartupReport {
    pub step: StartupStep,
    pub label: String,
    pub state: StepState,
    /// What actually happened, in a few words.
    pub detail: String,
}

pub type Progress = Arc<dyn Fn(StartupReport) + Send + Sync>;

/// How to start. The default reports to nobody and waits for nobody, which is what
/// the command line and the tests want.
#[derive(Clone, Default)]
pub struct StartupOptions {
    pub progress: Option<Progress>,
    /// Longest wait for a first connection to a trusted device.
    pub wait_for_peers: Duration,
    /// Longest wait for queued messages to be delivered once someone is connected.
    pub wait_for_sync: Duration,
}

impl StartupOptions {
    /// What the desktop application uses: a first connection normally takes well
    /// under a second on a LAN, so three seconds is long enough to show it and short
    /// enough not to be felt when nobody is there.
    pub fn desktop(progress: Progress) -> Self {
        Self {
            progress: Some(progress),
            wait_for_peers: Duration::from_secs(3),
            wait_for_sync: Duration::from_secs(2),
        }
    }
}

/// Sends the reports and remembers which step is under way, so that a failure can be
/// attributed to it.
pub(crate) struct Reporter {
    progress: Option<Progress>,
    current: Mutex<StartupStep>,
}

impl Reporter {
    pub fn new(progress: Option<Progress>) -> Self {
        Self {
            progress,
            current: Mutex::new(StartupStep::Config),
        }
    }
    fn send(&self, step: StartupStep, state: StepState, detail: impl Into<String>) {
        if let Some(p) = &self.progress {
            p(StartupReport {
                step,
                label: step.label().to_string(),
                state,
                detail: detail.into(),
            });
        }
    }
    pub fn begin(&self, step: StartupStep) {
        *self.current.lock().unwrap() = step;
        self.send(step, StepState::Running, "");
    }
    pub fn done(&self, step: StartupStep, detail: impl Into<String>) {
        self.send(step, StepState::Done, detail);
    }
    pub fn warn(&self, step: StartupStep, detail: impl Into<String>) {
        self.send(step, StepState::Warning, detail);
    }
    pub fn skip(&self, step: StartupStep, detail: impl Into<String>) {
        self.send(step, StepState::Skipped, detail);
    }
    /// The step under way could not be completed.
    pub fn fail(&self, detail: impl Into<String>) {
        let step = *self.current.lock().unwrap();
        self.send(step, StepState::Failed, detail);
    }
}

impl AppCore {
    /// Other devices of the organization this device would connect to.
    async fn trusted_others(&self) -> u32 {
        let ours = self.key.device_id();
        self.store
            .run(move |c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM devices WHERE status = 'active' AND device_id != ?1",
                    [&ours],
                    |r| r.get::<_, i64>(0),
                )?)
            })
            .await
            .unwrap_or(0) as u32
    }

    /// Step 4: what the interface watcher found. Returns whether there is a network.
    pub(crate) async fn startup_interfaces(&self, r: &Reporter) -> bool {
        r.begin(StartupStep::Interfaces);
        let st = self.network_status().await;
        if st.lan_connected {
            r.done(
                StartupStep::Interfaces,
                format!(
                    "{} of {} usable{}",
                    st.interfaces_eligible,
                    st.interfaces_total,
                    match (&st.primary_interface, &st.primary_ip) {
                        (Some(n), Some(ip)) => format!(": {n} {ip}"),
                        _ => String::new(),
                    }
                ),
            );
        } else {
            r.warn(
                StartupStep::Interfaces,
                "No network connection. Conversations stored on this computer stay available.",
            );
        }
        st.lan_connected
    }

    /// Step 5 (in the order carried out): who this device trusts.
    pub(crate) async fn startup_trusted(&self, r: &Reporter) {
        if self.employee_id().is_none() {
            r.skip(
                StartupStep::TrustedPeers,
                "This computer is not enrolled in an organization yet",
            );
            return;
        }
        let n = self.trusted_others().await;
        r.done(
            StartupStep::TrustedPeers,
            match n {
                0 => "No other device in the directory yet".to_string(),
                1 => "1 other device in the directory".to_string(),
                n => format!("{n} other devices in the directory"),
            },
        );
    }

    /// Step 6: the listeners and UDP discovery, as they actually came up.
    pub(crate) async fn startup_discovery(&self, r: &Reporter, enabled: bool) {
        let st = self.network_status().await;
        let listener = match self.peers.bound_port() {
            Some(p) => format!("messages on TCP {p}"),
            None => format!("TCP {} could not be opened", st.ports.messaging),
        };
        if !enabled {
            r.warn(
                StartupStep::Discovery,
                format!("{listener} · discovery is switched off in Network Settings"),
            );
        } else if st.discovery_active && st.listener_bound {
            r.done(
                StartupStep::Discovery,
                format!("{listener} · discovery on UDP {}", st.ports.discovery),
            );
        } else if st.discovery_active {
            r.warn(
                StartupStep::Discovery,
                format!("{listener} · discovery on UDP {}", st.ports.discovery),
            );
        } else {
            r.warn(
                StartupStep::Discovery,
                format!(
                    "{listener} · UDP {} could not be opened: other computers will not find this one by themselves",
                    st.ports.discovery
                ),
            );
        }
    }

    /// Steps 7 and 8: give other computers a short time, then say how things stand.
    /// Never longer than the two limits together; nothing is waited for when there
    /// is no network, no enrollment or nobody to reach.
    pub(crate) async fn startup_wait(&self, r: &Reporter, opts: &StartupOptions, online: bool) {
        r.begin(StartupStep::Connections);
        let enrolled = self.employee_id().is_some();
        let others = if enrolled {
            self.trusted_others().await
        } else {
            0
        };
        let mut connected = self.peers.connected().await.len() as u32;
        if !enrolled {
            r.skip(StartupStep::Connections, "Not enrolled yet");
        } else if !online {
            r.skip(StartupStep::Connections, "No network connection");
        } else if others == 0 {
            r.skip(StartupStep::Connections, "Nobody else to connect to yet");
        } else {
            let until = Instant::now() + opts.wait_for_peers;
            while connected == 0 && Instant::now() < until {
                tokio::time::sleep(Duration::from_millis(100)).await;
                connected = self.peers.connected().await.len() as u32;
            }
            if connected > 0 {
                // The others that are on usually follow within a moment.
                tokio::time::sleep(Duration::from_millis(250).min(opts.wait_for_peers)).await;
                connected = self.peers.connected().await.len() as u32;
                r.done(
                    StartupStep::Connections,
                    format!("{connected} of {others} devices connected; the rest are tried in the background"),
                );
            } else {
                r.warn(
                    StartupStep::Connections,
                    format!(
                        "None of {others} device(s) reachable right now; this keeps trying in the background"
                    ),
                );
            }
        }

        r.begin(StartupStep::Sync);
        let mut pending = self.sync.pending_count();
        if pending == 0 {
            r.done(StartupStep::Sync, "Nothing waiting to be sent");
        } else if connected == 0 {
            r.warn(
                StartupStep::Sync,
                format!("{pending} waiting; delivered when their computers are reachable"),
            );
        } else {
            let until = Instant::now() + opts.wait_for_sync;
            while pending > 0 && Instant::now() < until {
                tokio::time::sleep(Duration::from_millis(100)).await;
                pending = self.sync.pending_count();
            }
            if pending == 0 {
                r.done(StartupStep::Sync, "Everything waiting has been delivered");
            } else {
                r.warn(
                    StartupStep::Sync,
                    format!("{pending} still waiting for computers that are not reachable"),
                );
            }
        }
    }
}
