//! Channel-bound, authenticated `HELLO` exchange after TLS (`docs/02` §3.1, `docs/05` §5).
//!
//! The client sends `HELLO` first; the server verifies it, then sends its own; the
//! client verifies that. Each `HELLO` is signed by the device key over the HELLO body
//! concatenated with the TLS exporter value, so a captured HELLO cannot be replayed in
//! another session. The [`Authenticator`] (implemented by the core, which holds the
//! org public key and the trust tables) decides between:
//!
//! * `Established` — pinned key matches, `auth_cert` valid, not revoked;
//! * `Restricted`  — unknown device with an empty `auth_cert` (enrollment);
//! * rejection with an [`AuthFailReason`].

use super::framed::{expect, read_frame, write, FramedStream};
use crate::error::NetError;
use qtonz_proto::consts::{HELLO_TIMEOUT_SECS, PROTOCOL_VERSION};
use qtonz_proto::hello::{AuthFail, AuthFailReason, Hello, ListenPorts, Presence};
use qtonz_proto::{DeviceId, EmployeeId, FrameType};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use ts_rs::TS;

/// Verified facts about an Established peer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PeerInfo {
    #[ts(type = "string")]
    pub device_id: DeviceId,
    #[ts(type = "string")]
    pub employee_id: EmployeeId,
    pub display_name: String,
    pub device_name: String,
    pub is_admin: bool,
    pub app_version: String,
    pub capabilities: Vec<String>,
    #[ts(type = "{ msg: number; file: number }")]
    pub listen_ports: ListenPorts,
    /// 0 online, 1 away, 2 busy, 3 do-not-disturb.
    #[ts(type = "number")]
    pub presence: Presence,
    #[ts(type = "number")]
    pub policy_version: u64,
    #[ts(type = "number")]
    pub revocation_version: u64,
    #[ts(type = "number")]
    pub directory_version: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HandshakeOutcome {
    Established(PeerInfo),
    /// Unknown device presenting no authorization: enrollment only.
    Restricted {
        device_id: DeviceId,
        hello: Hello,
    },
}

pub trait Authenticator: Send + Sync + 'static {
    /// Our HELLO for this session (signature covers body ‖ exporter).
    fn build_hello(&self, exporter: &[u8; 32]) -> Hello;
    /// Verify the peer's HELLO against the TLS-pinned device id and the exporter.
    fn verify_hello(
        &self,
        hello: &Hello,
        tls_device_id: DeviceId,
        exporter: &[u8; 32],
    ) -> Result<HandshakeOutcome, AuthFailReason>;
}

#[derive(Debug, thiserror::Error)]
pub enum HandshakeError {
    /// We rejected the peer (and told it why).
    #[error("peer rejected: {0:?}")]
    Rejected(AuthFailReason),
    /// The peer rejected us.
    #[error("refused by peer: {0:?}")]
    RefusedByPeer(AuthFailReason),
    #[error(transparent)]
    Net(#[from] NetError),
}

/// Signature input for a HELLO: `signing_bytes ‖ exporter`.
pub fn hello_signing_input(hello: &Hello, exporter: &[u8; 32]) -> Result<Vec<u8>, NetError> {
    let mut v = hello.signing_bytes()?;
    v.extend_from_slice(exporter);
    Ok(v)
}

/// Unsigned HELLO skeleton; the authenticator fills identity fields and signs.
pub fn hello_template(
    device_id: DeviceId,
    msg_port: u16,
    file_port: u16,
    capabilities: Vec<String>,
) -> Hello {
    Hello {
        protocol_version: PROTOCOL_VERSION,
        device_id,
        auth_cert: Vec::new(),
        org_id: qtonz_proto::OrgId::ZERO,
        app_version: String::new(),
        capabilities,
        listen_ports: ListenPorts {
            msg: msg_port,
            file: file_port,
        },
        now_ms: crate::now_ms(),
        policy_version: 0,
        revocation_version: 0,
        directory_version: 0,
        presence: Presence::Online,
        nonce: rand::random::<[u8; 16]>().to_vec(),
        signature: Vec::new(),
    }
}

fn timeout() -> Duration {
    Duration::from_secs(HELLO_TIMEOUT_SECS)
}

/// Client side: send HELLO, receive the server's HELLO (or AuthFail), verify.
pub async fn client<S: AsyncRead + AsyncWrite + Unpin>(
    f: &mut FramedStream<S>,
    exporter: &[u8; 32],
    tls_device_id: DeviceId,
    auth: &dyn Authenticator,
) -> Result<HandshakeOutcome, HandshakeError> {
    let ours = auth.build_hello(exporter);
    write(f, FrameType::Hello, &ours, timeout()).await?;
    let frame = read_frame(f, timeout()).await?;
    match frame.ty {
        FrameType::Hello => {
            let theirs: Hello = frame.decode_payload().map_err(NetError::from)?;
            match auth.verify_hello(&theirs, tls_device_id, exporter) {
                Ok(outcome) => Ok(outcome),
                Err(reason) => {
                    let _ = write(
                        f,
                        FrameType::AuthFail,
                        &AuthFail {
                            reason,
                            message: None,
                        },
                        Duration::from_secs(1),
                    )
                    .await;
                    Err(HandshakeError::Rejected(reason))
                }
            }
        }
        FrameType::AuthFail => {
            let af: AuthFail = frame.decode_payload().map_err(NetError::from)?;
            Err(HandshakeError::RefusedByPeer(af.reason))
        }
        got => Err(NetError::UnexpectedFrame {
            expected: FrameType::Hello,
            got,
        }
        .into()),
    }
}

/// Server side: receive the client's HELLO, verify, answer with ours (or AuthFail).
pub async fn server<S: AsyncRead + AsyncWrite + Unpin>(
    f: &mut FramedStream<S>,
    exporter: &[u8; 32],
    tls_device_id: DeviceId,
    auth: &dyn Authenticator,
) -> Result<HandshakeOutcome, HandshakeError> {
    let theirs: Hello = expect(f, FrameType::Hello, timeout()).await?;
    match auth.verify_hello(&theirs, tls_device_id, exporter) {
        Ok(outcome) => {
            let ours = auth.build_hello(exporter);
            write(f, FrameType::Hello, &ours, timeout()).await?;
            Ok(outcome)
        }
        Err(reason) => {
            let _ = write(
                f,
                FrameType::AuthFail,
                &AuthFail {
                    reason,
                    message: None,
                },
                Duration::from_secs(1),
            )
            .await;
            Err(HandshakeError::Rejected(reason))
        }
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use qtonz_identity::DeviceKey;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// Test authenticator: trusts a static set of device ids and verifies the
    /// channel-bound signature exactly as the core does.
    pub struct StaticAuth {
        pub key: DeviceKey,
        pub trusted: Mutex<HashMap<DeviceId, (Vec<u8>, EmployeeId)>>,
        pub msg_port: u16,
        pub enrolling: bool,
    }

    impl StaticAuth {
        pub fn new(key: DeviceKey, msg_port: u16) -> std::sync::Arc<Self> {
            std::sync::Arc::new(Self {
                key,
                trusted: Mutex::new(HashMap::new()),
                msg_port,
                enrolling: false,
            })
        }
        pub fn trust(&self, other: &DeviceKey, employee: &str) {
            self.trusted.lock().unwrap().insert(
                other.device_id(),
                (other.public_key_bytes().to_vec(), EmployeeId::new(employee)),
            );
        }
    }

    impl Authenticator for StaticAuth {
        fn build_hello(&self, exporter: &[u8; 32]) -> Hello {
            let mut h = hello_template(self.key.device_id(), self.msg_port, 0, vec![]);
            h.app_version = "test".into();
            if !self.enrolling {
                h.auth_cert = vec![1]; // non-empty marks "authorized" for the static test
            }
            h.signature = self
                .key
                .sign(&hello_signing_input(&h, exporter).unwrap())
                .to_vec();
            h
        }
        fn verify_hello(
            &self,
            hello: &Hello,
            tls_device_id: DeviceId,
            exporter: &[u8; 32],
        ) -> Result<HandshakeOutcome, AuthFailReason> {
            if hello.device_id != tls_device_id {
                return Err(AuthFailReason::DeviceIdMismatch);
            }
            if hello.protocol_version != PROTOCOL_VERSION {
                return Err(AuthFailReason::IncompatibleVersion);
            }
            let trusted = self.trusted.lock().unwrap();
            match trusted.get(&hello.device_id) {
                Some((pk, emp)) => {
                    let input = hello_signing_input(hello, exporter)
                        .map_err(|_| AuthFailReason::Internal)?;
                    if !qtonz_identity::device_key::verify_signature(pk, &input, &hello.signature) {
                        return Err(AuthFailReason::BadSignature);
                    }
                    Ok(HandshakeOutcome::Established(PeerInfo {
                        device_id: hello.device_id,
                        employee_id: emp.clone(),
                        display_name: emp.to_string(),
                        device_name: "pc".into(),
                        is_admin: false,
                        app_version: hello.app_version.clone(),
                        capabilities: hello.capabilities.clone(),
                        listen_ports: hello.listen_ports.clone(),
                        presence: hello.presence,
                        policy_version: hello.policy_version,
                        revocation_version: hello.revocation_version,
                        directory_version: hello.directory_version,
                    }))
                }
                None if hello.auth_cert.is_empty() => Ok(HandshakeOutcome::Restricted {
                    device_id: hello.device_id,
                    hello: hello.clone(),
                }),
                None => Err(AuthFailReason::UnknownDevice),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::StaticAuth;
    use super::*;
    use crate::transport::framed::framed;
    use crate::transport::tls::{
        exporter, peer_device_id, testing::MapOracle, TlsConfigs, TrustDecision, EXPORTER_HELLO,
    };
    use qtonz_identity::tls_cert::make_tls_identity;
    use qtonz_identity::DeviceKey;
    use tokio::net::{TcpListener, TcpStream};

    async fn run(
        trust_each_other: bool,
        tamper_exporter: bool,
    ) -> (
        Result<HandshakeOutcome, HandshakeError>,
        Result<HandshakeOutcome, HandshakeError>,
    ) {
        let ks = DeviceKey::generate();
        let kc = DeviceKey::generate();
        let os = MapOracle::new(true);
        let oc = MapOracle::new(false);
        os.set(
            kc.device_id(),
            if trust_each_other {
                TrustDecision::Trusted
            } else {
                TrustDecision::Unknown
            },
        );
        oc.set(ks.device_id(), TrustDecision::Trusted);
        let auth_s = StaticAuth::new(ks.clone(), 1);
        let auth_c = StaticAuth::new(kc.clone(), 2);
        if trust_each_other {
            auth_s.trust(&kc, "QT-C");
            auth_c.trust(&ks, "QT-S");
        } else {
            auth_c.trust(&ks, "QT-S");
        }
        let cs = TlsConfigs::build(&make_tls_identity(&ks).unwrap(), os).unwrap();
        let cc = TlsConfigs::build(&make_tls_identity(&kc).unwrap(), oc).unwrap();
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let (s, _) = l.accept().await.unwrap();
            let tls = cs.accept(s).await.unwrap();
            let id = peer_device_id(tls.get_ref().1).unwrap();
            let ex = exporter(tls.get_ref().1, EXPORTER_HELLO).unwrap();
            let mut f = framed(tls);
            server(&mut f, &ex, id, &*auth_s).await
        });
        let s = TcpStream::connect(addr).await.unwrap();
        let tls = cc.connect(s).await.unwrap();
        let id = peer_device_id(tls.get_ref().1).unwrap();
        let mut ex = exporter(tls.get_ref().1, EXPORTER_HELLO).unwrap();
        if tamper_exporter {
            ex[0] ^= 1; // simulates a HELLO lifted from another session
        }
        let mut f = framed(tls);
        let c = client(&mut f, &ex, id, &*auth_c).await;
        let s = srv.await.unwrap();
        (c, s)
    }

    #[tokio::test]
    async fn mutual_established() {
        let (c, s) = run(true, false).await;
        match (c, s) {
            (Ok(HandshakeOutcome::Established(pc)), Ok(HandshakeOutcome::Established(ps))) => {
                assert_eq!(pc.employee_id.as_str(), "QT-S");
                assert_eq!(ps.employee_id.as_str(), "QT-C");
                assert_eq!(pc.listen_ports.msg, 1);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[tokio::test]
    async fn unknown_client_becomes_restricted_when_cert_empty() {
        // The client is unknown to the server and sends an empty auth cert.
        let ks = DeviceKey::generate();
        let kc = DeviceKey::generate();
        let os = MapOracle::new(true);
        let oc = MapOracle::new(false);
        let auth_s = StaticAuth::new(ks.clone(), 1);
        let c = StaticAuth {
            key: kc.clone(),
            trusted: Default::default(),
            msg_port: 2,
            enrolling: true,
        };
        c.trust(&ks, "QT-S");
        let auth_c = std::sync::Arc::new(c);
        let cs = TlsConfigs::build(&make_tls_identity(&ks).unwrap(), os).unwrap();
        let cc = TlsConfigs::build(&make_tls_identity(&kc).unwrap(), oc).unwrap();
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let (s, _) = l.accept().await.unwrap();
            let tls = cs.accept(s).await.unwrap();
            let id = peer_device_id(tls.get_ref().1).unwrap();
            let ex = exporter(tls.get_ref().1, EXPORTER_HELLO).unwrap();
            let mut f = framed(tls);
            server(&mut f, &ex, id, &*auth_s).await
        });
        let s = TcpStream::connect(addr).await.unwrap();
        let tls = cc.connect(s).await.unwrap();
        let id = peer_device_id(tls.get_ref().1).unwrap();
        let ex = exporter(tls.get_ref().1, EXPORTER_HELLO).unwrap();
        let mut f = framed(tls);
        let c = client(&mut f, &ex, id, &*auth_c).await;
        let s = srv.await.unwrap();
        assert!(
            matches!(s, Ok(HandshakeOutcome::Restricted { .. })),
            "{s:?}"
        );
        assert!(matches!(c, Ok(HandshakeOutcome::Established(_))), "{c:?}");
    }

    #[tokio::test]
    async fn replayed_hello_from_another_session_is_rejected() {
        let (c, s) = run(true, true).await;
        assert!(
            matches!(
                s,
                Err(HandshakeError::Rejected(AuthFailReason::BadSignature))
            ),
            "{s:?}"
        );
        assert!(
            matches!(
                c,
                Err(HandshakeError::RefusedByPeer(AuthFailReason::BadSignature))
            ),
            "{c:?}"
        );
    }
}
