//! "Test Connection" over TLS: TCP → TLS → signed HELLO, reporting each step.
//! Never installs a long-lived connection.

use super::framed::framed;
use super::handshake::{self, Authenticator, HandshakeError, HandshakeOutcome};
use super::tls::{exporter, peer_device_id, TlsConfigs, EXPORTER_HELLO};
use super::ClaimedPeer;
use qtonz_proto::consts::{TCP_CONNECT_TIMEOUT_SECS, TLS_HANDSHAKE_TIMEOUT_SECS};
use qtonz_proto::hello::{Bye, ByeReason};
use qtonz_proto::FrameType;
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use ts_rs::TS;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ProbeStep {
    pub name: String,
    pub ok: bool,
    pub duration_ms: u32,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ProbeOutcome {
    pub addr: String,
    pub steps: Vec<ProbeStep>,
    /// TLS completed and the remote answered the HELLO (verified or restricted).
    pub reachable: bool,
    /// The remote is an authorized member of our organization (Established).
    pub verified: bool,
    pub claimed: Option<ClaimedPeer>,
}

pub async fn probe_secure(
    addr: SocketAddr,
    configs: &TlsConfigs,
    auth: &dyn Authenticator,
) -> ProbeOutcome {
    let mut out = ProbeOutcome {
        addr: addr.to_string(),
        steps: vec![],
        reachable: false,
        verified: false,
        claimed: None,
    };
    let step = |out: &mut ProbeOutcome, name: &str, started: Instant, r: Result<String, String>| {
        let ok = r.is_ok();
        out.steps.push(ProbeStep {
            name: name.into(),
            ok,
            duration_ms: started.elapsed().as_millis() as u32,
            detail: r.unwrap_or_else(|e| e),
        });
        ok
    };

    let t0 = Instant::now();
    let stream = match tokio::time::timeout(
        Duration::from_secs(TCP_CONNECT_TIMEOUT_SECS),
        TcpStream::connect(addr),
    )
    .await
    {
        Ok(Ok(s)) => {
            step(
                &mut out,
                "tcp_connect",
                t0,
                Ok(format!(
                    "connected from {}",
                    s.local_addr().map(|a| a.to_string()).unwrap_or_default()
                )),
            );
            s
        }
        Ok(Err(e)) => {
            step(&mut out, "tcp_connect", t0, Err(classify_io(&e)));
            return out;
        }
        Err(_) => {
            step(
                &mut out,
                "tcp_connect",
                t0,
                Err("timed out (host down, wrong IP, or a firewall drops the packets)".into()),
            );
            return out;
        }
    };
    let _ = stream.set_nodelay(true);

    let t1 = Instant::now();
    let tls = match tokio::time::timeout(
        Duration::from_secs(TLS_HANDSHAKE_TIMEOUT_SECS),
        configs.connect(stream),
    )
    .await
    {
        Ok(Ok(t)) => t,
        Ok(Err(e)) => {
            let msg = e.to_string();
            let hint = if msg.contains("Revoked") {
                "the device at this address is revoked"
            } else if msg.contains("ApplicationVerificationFailure") {
                "the device at this address is blocked locally"
            } else {
                "not a QTONZ CONNECT peer, or it refused our certificate"
            };
            step(&mut out, "tls", t1, Err(format!("{hint} ({msg})")));
            return out;
        }
        Err(_) => {
            step(
                &mut out,
                "tls",
                t1,
                Err("TLS handshake timed out (another service on this port?)".into()),
            );
            return out;
        }
    };
    let Some(tls_id) = peer_device_id(tls.get_ref().1) else {
        step(
            &mut out,
            "tls",
            t1,
            Err("peer presented no certificate".into()),
        );
        return out;
    };
    step(
        &mut out,
        "tls",
        t1,
        Ok(format!(
            "TLS 1.3 established · peer key {}",
            tls_id.fingerprint()
        )),
    );
    let Ok(ex) = exporter(tls.get_ref().1, EXPORTER_HELLO) else {
        return out;
    };

    let t2 = Instant::now();
    let mut f = framed(tls);
    match handshake::client(&mut f, &ex, tls_id, auth).await {
        Ok(HandshakeOutcome::Established(info)) => {
            out.reachable = true;
            out.verified = true;
            out.claimed = Some(ClaimedPeer {
                device_id: info.device_id.to_hex(),
                fingerprint: info.device_id.fingerprint(),
                org_id: String::new(),
                employee_id: Some(info.employee_id.to_string()),
                display_name: Some(info.display_name.clone()),
                app_version: info.app_version.clone(),
                protocol_version: qtonz_proto::PROTOCOL_VERSION,
                msg_port: info.listen_ports.msg,
                file_port: info.listen_ports.file,
                capabilities: info.capabilities.clone(),
                verified: true,
            });
            step(
                &mut out,
                "hello",
                t2,
                Ok(format!(
                    "authorized device of {} ({}) · QTONZ CONNECT {}",
                    info.display_name, info.employee_id, info.app_version
                )),
            );
        }
        Ok(HandshakeOutcome::Restricted { device_id, hello }) => {
            out.reachable = true;
            out.claimed = Some(ClaimedPeer {
                device_id: device_id.to_hex(),
                fingerprint: device_id.fingerprint(),
                org_id: hello.org_id.to_hex(),
                employee_id: None,
                display_name: None,
                app_version: hello.app_version.clone(),
                protocol_version: hello.protocol_version,
                msg_port: hello.listen_ports.msg,
                file_port: hello.listen_ports.file,
                capabilities: hello.capabilities.clone(),
                verified: false,
            });
            step(
                &mut out,
                "hello",
                t2,
                Ok(format!(
                    "QTONZ CONNECT {} but not authorized in our organization (device {})",
                    hello.app_version,
                    device_id.fingerprint()
                )),
            );
        }
        Err(HandshakeError::RefusedByPeer(r)) => {
            step(
                &mut out,
                "hello",
                t2,
                Err(format!(
                    "peer refused us: {}",
                    super::manager::describe_auth_fail(r)
                )),
            );
        }
        Err(HandshakeError::Rejected(r)) => {
            step(
                &mut out,
                "hello",
                t2,
                Err(format!(
                    "we rejected the peer: {}",
                    super::manager::describe_auth_fail(r)
                )),
            );
        }
        Err(HandshakeError::Net(e)) => {
            // In TLS 1.3 the server validates our certificate after our side of the
            // handshake completes, so its refusal surfaces here as a fatal alert.
            let msg = e.to_string();
            let detail = if msg.contains("CertificateRevoked") {
                "the peer refused us: this device's authorization has been revoked".to_string()
            } else if msg.contains("UnknownCA") || msg.contains("UnknownCa") {
                "the peer refused us: this device is not authorized there (and it is not accepting enrollment)".to_string()
            } else if msg.contains("AccessDenied") || msg.contains("ApplicationVerificationFailure")
            {
                "the peer refused us: this device is blocked on that device".to_string()
            } else {
                format!("no valid HELLO: {msg}")
            };
            step(&mut out, "hello", t2, Err(detail));
        }
    }
    let _ = super::framed::write(
        &mut f,
        FrameType::Bye,
        &Bye {
            reason: ByeReason::AppExit,
        },
        Duration::from_secs(1),
    )
    .await;
    out
}

fn classify_io(e: &std::io::Error) -> String {
    use std::io::ErrorKind::*;
    match e.kind() {
        ConnectionRefused => "connection refused (nothing listening: app not running, wrong port, or a firewall rejects it)".into(),
        TimedOut => "timed out (host down, wrong IP, or a firewall drops the packets)".into(),
        HostUnreachable | NetworkUnreachable => "host unreachable (no route to that subnet)".into(),
        _ => e.to_string(),
    }
}
