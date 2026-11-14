//! TLS 1.3 configuration with pinned Ed25519 device keys (`docs/02` §2.1, `docs/05` §5).
//!
//! The verifiers ignore chains, names and expiry. They extract the peer's public key
//! from its self-signed certificate, derive the device id, and ask the
//! [`TrustOracle`]. The server additionally admits *unknown* devices only when the
//! oracle says enrollment is open; the client always admits unknown servers at the
//! TLS layer because every outbound session is then gated by the signed `HELLO`
//! (an unknown server can only ever yield a *Restricted* or failed session).

use crate::error::NetError;
use qtonz_identity::tls_cert::{device_id_from_cert, TlsIdentity};
use qtonz_proto::consts::ALPN_CONTROL;
use qtonz_proto::DeviceId;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName, Error, ServerConfig,
    SignatureScheme,
};
use std::sync::Arc;
use tokio::net::TcpStream;
use tokio_rustls::{
    client::TlsStream as ClientTlsStream, server::TlsStream as ServerTlsStream, TlsAcceptor,
    TlsConnector,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrustDecision {
    /// In `trusted_peers` with `trust = active`.
    Trusted,
    /// Never authorized (or authorization not yet received).
    Unknown,
    /// Revoked by policy or the employee is deactivated.
    Revoked,
    /// Blocked on this device by the local user/admin.
    Blocked,
}

pub trait TrustOracle: Send + Sync + 'static {
    fn check(&self, device_id: &DeviceId) -> TrustDecision;
    /// Admit unknown devices on inbound TLS (admin device accepting enrollment).
    fn accept_unknown_inbound(&self) -> bool;
}

/// Server name used by clients; verifiers ignore it.
pub const SERVER_NAME: &str = "qtonz.local";

struct PinnedVerifier {
    oracle: Arc<dyn TrustOracle>,
    algs: WebPkiSupportedAlgorithms,
    /// Admit unknown peers (client side: always; server side: oracle decides).
    is_client: bool,
}

impl std::fmt::Debug for PinnedVerifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PinnedVerifier(client={})", self.is_client)
    }
}

impl PinnedVerifier {
    fn check(&self, end_entity: &CertificateDer<'_>) -> Result<DeviceId, Error> {
        let id = device_id_from_cert(end_entity).map_err(|e| {
            Error::InvalidCertificate(CertificateError::Other(rustls::OtherError(Arc::new(e))))
        })?;
        match self.oracle.check(&id) {
            TrustDecision::Trusted => Ok(id),
            TrustDecision::Unknown if self.is_client || self.oracle.accept_unknown_inbound() => {
                Ok(id)
            }
            TrustDecision::Unknown => {
                Err(Error::InvalidCertificate(CertificateError::UnknownIssuer))
            }
            TrustDecision::Revoked => Err(Error::InvalidCertificate(CertificateError::Revoked)),
            TrustDecision::Blocked => Err(Error::InvalidCertificate(
                CertificateError::ApplicationVerificationFailure,
            )),
        }
    }
}

impl ServerCertVerifier for PinnedVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        self.check(end_entity)?;
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(message, cert, dss, &self.algs)
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(message, cert, dss, &self.algs)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algs.supported_schemes()
    }
}

impl ClientCertVerifier for PinnedVerifier {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        self.check(end_entity)?;
        Ok(ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(message, cert, dss, &self.algs)
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(message, cert, dss, &self.algs)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algs.supported_schemes()
    }
}

#[derive(Clone)]
pub struct TlsConfigs {
    pub server: Arc<ServerConfig>,
    pub client: Arc<ClientConfig>,
}

impl TlsConfigs {
    pub fn build(identity: &TlsIdentity, oracle: Arc<dyn TrustOracle>) -> Result<Self, NetError> {
        Self::build_with_alpn(identity, oracle, ALPN_CONTROL)
    }

    /// Same pinning rules, for another protocol on another port (the file port uses
    /// `qcp-file/1`). A session negotiated for one protocol cannot be used for the other.
    pub fn build_with_alpn(
        identity: &TlsIdentity,
        oracle: Arc<dyn TrustOracle>,
        alpn: &[u8],
    ) -> Result<Self, NetError> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let algs = provider.signature_verification_algorithms;
        let certs = vec![identity.cert_der.clone()];

        let server_verifier = Arc::new(PinnedVerifier {
            oracle: oracle.clone(),
            algs,
            is_client: false,
        });
        let mut server = ServerConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|e| NetError::Config(e.to_string()))?
            .with_client_cert_verifier(server_verifier)
            .with_single_cert(certs.clone(), identity.key_der.clone_key())
            .map_err(|e| NetError::Config(e.to_string()))?;
        server.alpn_protocols = vec![alpn.to_vec()];

        let client_verifier = Arc::new(PinnedVerifier {
            oracle,
            algs,
            is_client: true,
        });
        let mut client = ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|e| NetError::Config(e.to_string()))?
            .dangerous()
            .with_custom_certificate_verifier(client_verifier)
            .with_client_auth_cert(certs, identity.key_der.clone_key())
            .map_err(|e| NetError::Config(e.to_string()))?;
        client.alpn_protocols = vec![alpn.to_vec()];

        Ok(Self {
            server: Arc::new(server),
            client: Arc::new(client),
        })
    }

    pub async fn accept(&self, stream: TcpStream) -> Result<ServerTlsStream<TcpStream>, NetError> {
        Ok(TlsAcceptor::from(self.server.clone())
            .accept(stream)
            .await?)
    }

    pub async fn connect(&self, stream: TcpStream) -> Result<ClientTlsStream<TcpStream>, NetError> {
        let name =
            ServerName::try_from(SERVER_NAME).map_err(|e| NetError::Config(e.to_string()))?;
        Ok(TlsConnector::from(self.client.clone())
            .connect(name, stream)
            .await?)
    }
}

/// 32-byte keying material exported from the TLS session for `label` (RFC 8446 §7.5).
/// Both ends obtain the same value, which binds HELLO signatures and the SAS to this
/// specific session.
pub fn exporter<D>(conn: &rustls::ConnectionCommon<D>, label: &[u8]) -> Result<[u8; 32], NetError> {
    let mut out = [0u8; 32];
    conn.export_keying_material(&mut out, label, None)
        .map_err(|e| NetError::Config(format!("exporter: {e}")))?;
    Ok(out)
}

/// Device id of the peer, from its end-entity certificate.
pub fn peer_device_id<D>(conn: &rustls::ConnectionCommon<D>) -> Option<DeviceId> {
    let certs = conn.peer_certificates()?;
    device_id_from_cert(certs.first()?).ok()
}

pub const EXPORTER_HELLO: &[u8] = b"qtonz-hello";
pub const EXPORTER_ENROLL: &[u8] = b"qtonz-enroll";

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// A static oracle for tests.
    pub struct MapOracle {
        pub map: Mutex<HashMap<DeviceId, TrustDecision>>,
        pub accept_unknown: bool,
    }
    impl MapOracle {
        pub fn new(accept_unknown: bool) -> Arc<Self> {
            Arc::new(Self {
                map: Mutex::new(HashMap::new()),
                accept_unknown,
            })
        }
        pub fn set(&self, id: DeviceId, d: TrustDecision) {
            self.map.lock().unwrap().insert(id, d);
        }
    }
    impl TrustOracle for MapOracle {
        fn check(&self, device_id: &DeviceId) -> TrustDecision {
            *self
                .map
                .lock()
                .unwrap()
                .get(device_id)
                .unwrap_or(&TrustDecision::Unknown)
        }
        fn accept_unknown_inbound(&self) -> bool {
            self.accept_unknown
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::MapOracle;
    use super::*;
    use qtonz_identity::tls_cert::make_tls_identity;
    use qtonz_identity::DeviceKey;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn pair(
        server_accepts_unknown: bool,
        trust_client: bool,
        trust_server: bool,
    ) -> Result<(DeviceId, DeviceId, [u8; 32], [u8; 32]), String> {
        let ks = DeviceKey::generate();
        let kc = DeviceKey::generate();
        let os = MapOracle::new(server_accepts_unknown);
        let oc = MapOracle::new(false);
        if trust_client {
            os.set(kc.device_id(), TrustDecision::Trusted);
        }
        if trust_server {
            oc.set(ks.device_id(), TrustDecision::Trusted);
        }
        let cs = TlsConfigs::build(&make_tls_identity(&ks).unwrap(), os).unwrap();
        let cc = TlsConfigs::build(&make_tls_identity(&kc).unwrap(), oc).unwrap();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (s, _) = l.accept().await.unwrap();
            let mut tls = cs.accept(s).await.map_err(|e| e.to_string())?;
            let id = peer_device_id(tls.get_ref().1).ok_or("no peer cert")?;
            let ex = exporter(tls.get_ref().1, b"t").unwrap();
            let mut buf = [0u8; 2];
            let _ = tls.read_exact(&mut buf).await;
            Ok::<_, String>((id, ex))
        });
        let s = TcpStream::connect(addr).await.unwrap();
        let mut tls = cc.connect(s).await.map_err(|e| e.to_string())?;
        let sid = peer_device_id(tls.get_ref().1).ok_or("no peer cert")?;
        let exc = exporter(tls.get_ref().1, b"t").unwrap();
        tls.write_all(b"hi").await.map_err(|e| e.to_string())?;
        let (cid, exs) = server.await.unwrap()?;
        assert_eq!(cid, kc.device_id());
        assert_eq!(sid, ks.device_id());
        Ok((cid, sid, exc, exs))
    }

    #[tokio::test]
    async fn trusted_pair_handshakes_and_exporters_match() {
        let (_, _, exc, exs) = pair(false, true, true).await.unwrap();
        assert_eq!(exc, exs);
    }

    #[tokio::test]
    async fn unknown_client_rejected_unless_enrollment_open() {
        assert!(pair(false, false, true).await.is_err());
        assert!(pair(true, false, true).await.is_ok());
    }

    #[tokio::test]
    async fn unknown_server_admitted_by_client_at_tls_layer() {
        // Trust is decided by the signed HELLO afterwards (see handshake tests).
        assert!(pair(false, true, false).await.is_ok());
    }
}
