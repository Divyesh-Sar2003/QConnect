//! DTOs for Test Connection, the port self-test and the connection log.

use qtonz_net::transport::{ClaimedPeer, ProbeOutcome};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TestStep {
    pub name: String,
    pub ok: bool,
    pub duration_ms: u32,
    pub detail: String,
}

/// Result of Network Settings ▸ Manual peers ▸ Test Connection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PeerTestResult {
    pub host: String,
    pub resolved: Vec<String>,
    pub steps: Vec<TestStep>,
    /// TCP reachable and answered with a valid HELLO.
    pub reachable: bool,
    /// A signed discovery reply arrived from that address.
    pub udp_reply: bool,
    pub claimed: Option<ClaimedPeer>,
    pub summary: String,
}

impl PeerTestResult {
    pub fn push_outcome(&mut self, o: &ProbeOutcome) {
        for s in &o.steps {
            self.steps.push(TestStep {
                name: format!("{} {}", o.addr, s.name),
                ok: s.ok,
                duration_ms: s.duration_ms,
                detail: s.detail.clone(),
            });
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PortCheck {
    pub label: String,
    pub protocol: String,
    pub addr: String,
    pub ok: bool,
    pub detail: String,
}

/// Diagnostics ▸ Port self-test.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PortSelfTest {
    pub checks: Vec<PortCheck>,
    pub all_ok: bool,
}
