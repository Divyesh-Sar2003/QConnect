//! Enrollment over a Restricted TLS session (`docs/05` §4).
//!
//! The joining device dials an administrator device and sends `ENROLL_REQUEST`; the
//! administrator answers `ENROLL_CHALLENGE`; both derive the SAS from the TLS exporter
//! and show it; the administrator approves (sending `ENROLL_APPROVED` with the signed
//! authorization and documents) or rejects. Sessions are bounded by [`ENROLL_TTL`].

use super::framed::{expect, framed, read_frame, write, FramedStream};
use super::handshake::{self, Authenticator, HandshakeOutcome};
use super::tls::{exporter, peer_device_id, TlsConfigs, EXPORTER_ENROLL, EXPORTER_HELLO};
use crate::error::NetError;
use qtonz_identity::sas::sas_code;
use qtonz_proto::consts::{TCP_CONNECT_TIMEOUT_SECS, TLS_HANDSHAKE_TIMEOUT_SECS};
use qtonz_proto::enroll::{EnrollApproved, EnrollChallenge, EnrollRejected, EnrollRequest};
use qtonz_proto::hello::Hello;
use qtonz_proto::{DeviceId, FrameType};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_rustls::server::TlsStream as ServerTlsStream;

/// Maximum time an administrator has to decide while the session is open.
pub const ENROLL_TTL: Duration = Duration::from_secs(10 * 60);

/// An inbound session from an unknown device, handed to the core's enrollment handler.
pub struct RestrictedSession {
    pub device_id: DeviceId,
    pub hello: Hello,
    pub remote: SocketAddr,
    pub exporter_enroll: [u8; 32],
    pub stream: FramedStream<ServerTlsStream<TcpStream>>,
    pub(crate) guard: super::manager::RestrictedGuard,
}

#[derive(Debug, thiserror::Error)]
pub enum EnrollError {
    #[error("administrator rejected the request: {0}")]
    Rejected(String),
    #[error("no decision within {0:?}")]
    Timeout(Duration),
    #[error("the device at this address is not accepting enrollment")]
    NotAccepting,
    #[error(transparent)]
    Net(#[from] NetError),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

/// Administrator side of the session: read the request, send the challenge, compute
/// the SAS, then hand control back to the caller (who waits for the human decision).
pub struct AdminEnrollSession {
    pub request: EnrollRequest,
    pub sas: String,
    pub remote: SocketAddr,
    pub device_id: DeviceId,
    /// The joining device's HELLO (carries the ports it listens on).
    pub hello: Hello,
    session: RestrictedSession,
}

impl AdminEnrollSession {
    /// Read the request, build the challenge for it, send it, derive the SAS.
    pub async fn open(
        mut session: RestrictedSession,
        make_challenge: impl FnOnce(&EnrollRequest) -> EnrollChallenge,
    ) -> Result<Self, NetError> {
        let request: EnrollRequest = expect(
            &mut session.stream,
            FrameType::EnrollRequest,
            Duration::from_secs(10),
        )
        .await?;
        let challenge = make_challenge(&request);
        write(
            &mut session.stream,
            FrameType::EnrollChallenge,
            &challenge,
            Duration::from_secs(5),
        )
        .await?;
        let sas = sas_code(
            &session.exporter_enroll,
            &request.device_pubkey,
            &challenge.org_pubkey,
            &request.nonce,
            &challenge.nonce,
        );
        Ok(Self {
            request,
            sas,
            remote: session.remote,
            device_id: session.device_id,
            hello: session.hello.clone(),
            session,
        })
    }

    pub async fn approve(mut self, approved: &EnrollApproved) -> Result<(), NetError> {
        write(
            &mut self.session.stream,
            FrameType::EnrollApproved,
            approved,
            Duration::from_secs(10),
        )
        .await?;
        // Give the peer a moment to read before the stream drops.
        let _ = read_frame(&mut self.session.stream, Duration::from_secs(2)).await;
        drop(self.session.guard);
        Ok(())
    }

    pub async fn reject(mut self, reason: &str) -> Result<(), NetError> {
        let msg = EnrollRejected {
            request_id: self.request.request_id,
            reason: reason.to_string(),
        };
        write(
            &mut self.session.stream,
            FrameType::EnrollRejected,
            &msg,
            Duration::from_secs(5),
        )
        .await?;
        drop(self.session.guard);
        Ok(())
    }

    pub fn remote_addr(&self) -> SocketAddr {
        self.remote
    }
}

/// Reject a restricted session without reading a request (e.g. this device is not an
/// administrator).
pub async fn reject_session(mut session: RestrictedSession, reason: &str) {
    let msg = EnrollRejected {
        request_id: uuid_nil(),
        reason: reason.to_string(),
    };
    let _ = write(
        &mut session.stream,
        FrameType::EnrollRejected,
        &msg,
        Duration::from_secs(2),
    )
    .await;
    drop(session.guard);
}

fn uuid_nil() -> qtonz_proto::enroll::Uuid {
    qtonz_proto::enroll::Uuid::nil()
}

/// Joining-device side: dial an administrator and run the enrollment exchange.
/// `on_sas` is called as soon as the code is known so the UI can display it.
pub async fn enroll(
    addr: SocketAddr,
    configs: &TlsConfigs,
    auth: &dyn Authenticator,
    request: EnrollRequest,
    on_sas: impl Fn(String, EnrollChallenge) + Send,
) -> Result<EnrollApproved, EnrollError> {
    let stream = tokio::time::timeout(
        Duration::from_secs(TCP_CONNECT_TIMEOUT_SECS),
        TcpStream::connect(addr),
    )
    .await
    .map_err(|_| NetError::Timeout(Duration::from_secs(TCP_CONNECT_TIMEOUT_SECS)))??;
    let _ = stream.set_nodelay(true);
    let tls = tokio::time::timeout(
        Duration::from_secs(TLS_HANDSHAKE_TIMEOUT_SECS),
        configs.connect(stream),
    )
    .await
    .map_err(|_| NetError::Timeout(Duration::from_secs(TLS_HANDSHAKE_TIMEOUT_SECS)))??;
    let tls_id = peer_device_id(tls.get_ref().1).ok_or(NetError::Closed)?;
    let ex = exporter(tls.get_ref().1, EXPORTER_HELLO)?;
    let ex_enroll = exporter(tls.get_ref().1, EXPORTER_ENROLL)?;
    let mut f = framed(tls);
    match handshake::client(&mut f, &ex, tls_id, auth).await {
        Ok(HandshakeOutcome::Established(_)) | Ok(HandshakeOutcome::Restricted { .. }) => {}
        Err(handshake::HandshakeError::RefusedByPeer(_))
        | Err(handshake::HandshakeError::Rejected(_)) => return Err(EnrollError::NotAccepting),
        Err(handshake::HandshakeError::Net(e)) => return Err(e.into()),
    }
    write(
        &mut f,
        FrameType::EnrollRequest,
        &request,
        Duration::from_secs(5),
    )
    .await?;
    let challenge: EnrollChallenge = match read_frame(&mut f, Duration::from_secs(10)).await {
        Ok(fr) if fr.ty == FrameType::EnrollChallenge => {
            fr.decode_payload().map_err(NetError::from)?
        }
        Ok(fr) if fr.ty == FrameType::EnrollRejected => {
            let r: EnrollRejected = fr.decode_payload().map_err(NetError::from)?;
            return Err(EnrollError::Rejected(r.reason));
        }
        Ok(_) => return Err(EnrollError::NotAccepting),
        Err(e) => return Err(e.into()),
    };
    let sas = sas_code(
        &ex_enroll,
        &request.device_pubkey,
        &challenge.org_pubkey,
        &request.nonce,
        &challenge.nonce,
    );
    on_sas(sas, challenge.clone());
    match read_frame(&mut f, ENROLL_TTL).await {
        Ok(fr) if fr.ty == FrameType::EnrollApproved => {
            Ok(fr.decode_payload().map_err(NetError::from)?)
        }
        Ok(fr) if fr.ty == FrameType::EnrollRejected => {
            let r: EnrollRejected = fr.decode_payload().map_err(NetError::from)?;
            Err(EnrollError::Rejected(r.reason))
        }
        Ok(fr) => Err(NetError::UnexpectedFrame {
            expected: FrameType::EnrollApproved,
            got: fr.ty,
        }
        .into()),
        Err(NetError::Timeout(d)) => Err(EnrollError::Timeout(d)),
        Err(e) => Err(e.into()),
    }
}
