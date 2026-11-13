//! Trust table and authenticator: the bridge between the store (authorizations,
//! revocations, directory) and the transport (TLS verifier, HELLO verification).
//!
//! Everything here is synchronous and lock-light because the TLS verifier calls it
//! from inside the handshake.

use qtonz_identity::device_key::verify_signature;
use qtonz_identity::{DeviceAuthorization, DeviceKey};
use qtonz_net::transport::handshake::{
    hello_signing_input, hello_template, Authenticator, HandshakeOutcome, PeerInfo,
};
use qtonz_net::transport::{TrustDecision, TrustOracle, CAP_PEX};
use qtonz_proto::hello::{AuthFailReason, Hello, Presence};
use qtonz_proto::{DeviceId, EmployeeId, OrgId, PROTOCOL_VERSION};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use tokio::sync::mpsc;
use tracing::debug;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrustStatus {
    Trusted,
    Revoked,
    Blocked,
}

#[derive(Clone, Debug)]
pub struct TrustEntry {
    pub device_id: DeviceId,
    pub pubkey: [u8; 32],
    pub employee_id: EmployeeId,
    pub display_name: String,
    pub device_name: String,
    pub is_admin: bool,
    pub serial: u64,
    pub status: TrustStatus,
}

/// What this device presents and knows about itself; swapped atomically when
/// enrollment or a policy update changes it.
#[derive(Clone, Debug, Default)]
pub struct LocalState {
    pub org_id: OrgId,
    pub org_pubkey: Option<[u8; 32]>,
    pub employee_id: Option<EmployeeId>,
    pub display_name: String,
    pub device_name: String,
    pub auth_cert: Vec<u8>,
    pub is_admin: bool,
    pub msg_port: u16,
    pub file_port: u16,
    pub pex_enabled: bool,
    pub directory_version: u64,
    pub revocation_version: u64,
    pub policy_version: u64,
}

pub struct TrustTable {
    pub(crate) entries: RwLock<HashMap<DeviceId, TrustEntry>>,
    pub(crate) revoked_serials: RwLock<HashSet<u64>>,
    pub(crate) deactivated: RwLock<HashSet<String>>,
    pub(crate) accept_enrollment: AtomicBool,
    pub(crate) local: RwLock<LocalState>,
    pub(crate) our_id: DeviceId,
}

impl TrustTable {
    pub fn new(our_id: DeviceId, local: LocalState) -> Arc<Self> {
        Arc::new(Self {
            entries: RwLock::new(HashMap::new()),
            revoked_serials: RwLock::new(HashSet::new()),
            deactivated: RwLock::new(HashSet::new()),
            accept_enrollment: AtomicBool::new(false),
            local: RwLock::new(local),
            our_id,
        })
    }

    pub fn local(&self) -> LocalState {
        self.local.read().unwrap().clone()
    }
    pub fn update_local(&self, f: impl FnOnce(&mut LocalState)) {
        f(&mut self.local.write().unwrap());
    }
    pub fn set_accept_enrollment(&self, v: bool) {
        self.accept_enrollment.store(v, Ordering::Relaxed);
    }
    pub fn accepts_enrollment(&self) -> bool {
        self.accept_enrollment.load(Ordering::Relaxed)
    }

    /// Replace the whole table (after loading from the store / applying a directory).
    pub fn replace(
        &self,
        entries: Vec<TrustEntry>,
        revoked: HashSet<u64>,
        deactivated: HashSet<String>,
    ) {
        *self.entries.write().unwrap() = entries.into_iter().map(|e| (e.device_id, e)).collect();
        *self.revoked_serials.write().unwrap() = revoked;
        *self.deactivated.write().unwrap() = deactivated;
    }

    pub fn insert(&self, e: TrustEntry) {
        self.entries.write().unwrap().insert(e.device_id, e);
    }
    pub fn get(&self, id: &DeviceId) -> Option<TrustEntry> {
        self.entries.read().unwrap().get(id).cloned()
    }
    pub fn set_status(&self, id: &DeviceId, status: TrustStatus) {
        if let Some(e) = self.entries.write().unwrap().get_mut(id) {
            e.status = status;
        }
    }
    pub fn revoke_serial(&self, serial: u64) {
        self.revoked_serials.write().unwrap().insert(serial);
        for e in self.entries.write().unwrap().values_mut() {
            if e.serial == serial {
                e.status = TrustStatus::Revoked;
            }
        }
    }
    pub fn is_serial_revoked(&self, serial: u64) -> bool {
        self.revoked_serials.read().unwrap().contains(&serial)
    }
    pub fn is_employee_deactivated(&self, employee: &EmployeeId) -> bool {
        self.deactivated.read().unwrap().contains(employee.as_str())
    }
    /// Devices we should keep connections to.
    pub fn trusted_devices(&self) -> Vec<DeviceId> {
        let deact = self.deactivated.read().unwrap();
        self.entries
            .read()
            .unwrap()
            .values()
            .filter(|e| {
                e.status == TrustStatus::Trusted
                    && e.device_id != self.our_id
                    && !deact.contains(e.employee_id.as_str())
            })
            .map(|e| e.device_id)
            .collect()
    }
    pub fn all(&self) -> Vec<TrustEntry> {
        self.entries.read().unwrap().values().cloned().collect()
    }

    fn decide(&self, id: &DeviceId) -> TrustDecision {
        if *id == self.our_id {
            return TrustDecision::Trusted;
        }
        match self.entries.read().unwrap().get(id) {
            Some(e) => match e.status {
                TrustStatus::Blocked => TrustDecision::Blocked,
                TrustStatus::Revoked => TrustDecision::Revoked,
                TrustStatus::Trusted => {
                    if self
                        .deactivated
                        .read()
                        .unwrap()
                        .contains(e.employee_id.as_str())
                    {
                        TrustDecision::Revoked
                    } else {
                        TrustDecision::Trusted
                    }
                }
            },
            None => TrustDecision::Unknown,
        }
    }
}

impl TrustOracle for TrustTable {
    fn check(&self, device_id: &DeviceId) -> TrustDecision {
        self.decide(device_id)
    }
    fn accept_unknown_inbound(&self) -> bool {
        self.accepts_enrollment()
    }
}

/// Implements the HELLO rules of `docs/02` §3.1 / `docs/05` §5.
pub struct CoreAuthenticator {
    pub key: DeviceKey,
    pub trust: Arc<TrustTable>,
    pub app_version: String,
    /// Authorizations learned from valid HELLOs that the store does not know yet.
    pub learned: Mutex<mpsc::UnboundedSender<DeviceAuthorization>>,
}

impl CoreAuthenticator {
    pub fn new(
        key: DeviceKey,
        trust: Arc<TrustTable>,
        learned: mpsc::UnboundedSender<DeviceAuthorization>,
    ) -> Arc<Self> {
        Arc::new(Self {
            key,
            trust,
            app_version: crate::APP_VERSION.into(),
            learned: Mutex::new(learned),
        })
    }
}

impl Authenticator for CoreAuthenticator {
    fn build_hello(&self, exporter: &[u8; 32]) -> Hello {
        let l = self.trust.local();
        let caps = if l.pex_enabled {
            vec![CAP_PEX.to_string()]
        } else {
            vec![]
        };
        let mut h = hello_template(self.key.device_id(), l.msg_port, l.file_port, caps);
        h.auth_cert = l.auth_cert.clone();
        h.org_id = l.org_id;
        h.app_version = self.app_version.clone();
        h.directory_version = l.directory_version;
        h.revocation_version = l.revocation_version;
        h.policy_version = l.policy_version;
        h.presence = Presence::Online;
        if let Ok(input) = hello_signing_input(&h, exporter) {
            h.signature = self.key.sign(&input).to_vec();
        }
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
        let l = self.trust.local();
        // No authorization presented, or we cannot verify one: enrollment-only session.
        // TLS client authentication already proved possession of the key for
        // `tls_device_id`, so no application-layer signature is needed here.
        let Some(org_pubkey) = l.org_pubkey else {
            return Ok(HandshakeOutcome::Restricted {
                device_id: tls_device_id,
                hello: hello.clone(),
            });
        };
        if hello.auth_cert.is_empty() {
            return Ok(HandshakeOutcome::Restricted {
                device_id: tls_device_id,
                hello: hello.clone(),
            });
        }
        let cert = DeviceAuthorization::decode(&hello.auth_cert)
            .map_err(|_| AuthFailReason::BadAuthCert)?;
        if cert.org_id != l.org_id {
            return Err(AuthFailReason::OrgMismatch);
        }
        cert.verify(&org_pubkey, crate::now_ms()).map_err(|e| {
            debug!("authorization rejected: {e}");
            match e {
                qtonz_identity::IdentityError::Expired => AuthFailReason::BadAuthCert,
                qtonz_identity::IdentityError::WrongOrganization => AuthFailReason::OrgMismatch,
                _ => AuthFailReason::BadAuthCert,
            }
        })?;
        if cert.device_id != tls_device_id {
            return Err(AuthFailReason::DeviceIdMismatch);
        }
        if self.trust.is_serial_revoked(cert.serial) {
            return Err(AuthFailReason::Revoked);
        }
        if self.trust.is_employee_deactivated(&cert.employee_id) {
            return Err(AuthFailReason::EmployeeDeactivated);
        }
        match self.trust.get(&tls_device_id) {
            Some(e) if e.status == TrustStatus::Blocked => {
                return Err(AuthFailReason::UnknownDevice)
            }
            Some(e) if e.status == TrustStatus::Revoked => return Err(AuthFailReason::Revoked),
            _ => {}
        }
        let input = hello_signing_input(hello, exporter).map_err(|_| AuthFailReason::Internal)?;
        if !verify_signature(&cert.device_pubkey, &input, &hello.signature) {
            return Err(AuthFailReason::BadSignature);
        }
        // A valid org-signed authorization we had not recorded yet: remember it.
        if self.trust.get(&tls_device_id).is_none() {
            let pk: [u8; 32] = cert
                .device_pubkey
                .as_slice()
                .try_into()
                .map_err(|_| AuthFailReason::BadAuthCert)?;
            self.trust.insert(TrustEntry {
                device_id: cert.device_id,
                pubkey: pk,
                employee_id: cert.employee_id.clone(),
                display_name: cert.display_name.clone(),
                device_name: cert.device_name.clone(),
                is_admin: cert.is_admin(),
                serial: cert.serial,
                status: TrustStatus::Trusted,
            });
            let _ = self.learned.lock().unwrap().send(cert.clone());
        }
        Ok(HandshakeOutcome::Established(PeerInfo {
            device_id: cert.device_id,
            employee_id: cert.employee_id.clone(),
            display_name: cert.display_name.clone(),
            device_name: cert.device_name.clone(),
            is_admin: cert.is_admin(),
            app_version: hello.app_version.clone(),
            capabilities: hello.capabilities.clone(),
            listen_ports: hello.listen_ports.clone(),
            presence: hello.presence,
            policy_version: hello.policy_version,
            revocation_version: hello.revocation_version,
            directory_version: hello.directory_version,
        }))
    }
}

/// Address book backed by an in-memory cache the core keeps up to date.
pub struct CoreAddressBook {
    pub trust: Arc<TrustTable>,
    pub addrs: RwLock<HashMap<DeviceId, Vec<std::net::SocketAddrV4>>>,
}

impl CoreAddressBook {
    pub fn new(trust: Arc<TrustTable>) -> Arc<Self> {
        Arc::new(Self {
            trust,
            addrs: RwLock::new(HashMap::new()),
        })
    }
    /// Record an address, most recent first, max 8 per device.
    pub fn note(&self, device_id: DeviceId, addr: std::net::SocketAddrV4) {
        let mut m = self.addrs.write().unwrap();
        let v = m.entry(device_id).or_default();
        v.retain(|a| *a != addr);
        v.insert(0, addr);
        v.truncate(8);
    }
    pub fn forget(&self, device_id: &DeviceId) {
        self.addrs.write().unwrap().remove(device_id);
    }
}

impl qtonz_net::transport::AddressBook for CoreAddressBook {
    fn trusted_devices(&self) -> Vec<DeviceId> {
        self.trust.trusted_devices()
    }
    fn addresses(&self, device_id: &DeviceId) -> Vec<std::net::SocketAddrV4> {
        self.addrs
            .read()
            .unwrap()
            .get(device_id)
            .cloned()
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use qtonz_identity::authorization::AuthorizationRequest;
    use qtonz_identity::OrgKey;

    fn local_for(org: &OrgKey, _key: &DeviceKey, cert: Vec<u8>) -> LocalState {
        LocalState {
            org_id: org.org_id(),
            org_pubkey: Some(org.public_key_bytes()),
            employee_id: Some(EmployeeId::new("QT-ME")),
            display_name: "Me".into(),
            device_name: "pc".into(),
            auth_cert: cert,
            is_admin: false,
            msg_port: 37021,
            file_port: 37022,
            pex_enabled: true,
            directory_version: 1,
            revocation_version: 1,
            policy_version: 1,
        }
    }

    fn req(emp: &str) -> AuthorizationRequest {
        AuthorizationRequest {
            employee_id: emp.into(),
            display_name: emp.into(),
            department_id: "DEV".into(),
            designation: "Eng".into(),
            roles: vec![],
            device_name: "pc".into(),
            platform: "test".into(),
            expires_days: None,
        }
    }

    #[test]
    fn hello_round_trip_between_two_authorized_devices() {
        let mut org = OrgKey::create();
        let admin = DeviceKey::generate();
        let (ka, kb) = (DeviceKey::generate(), DeviceKey::generate());
        let ca = DeviceAuthorization::issue(
            &mut org,
            &ka.public_key_bytes(),
            &req("QT-A"),
            admin.device_id(),
            1,
        )
        .unwrap();
        let cb = DeviceAuthorization::issue(
            &mut org,
            &kb.public_key_bytes(),
            &req("QT-B"),
            admin.device_id(),
            1,
        )
        .unwrap();
        let ta = TrustTable::new(ka.device_id(), local_for(&org, &ka, ca.encode().unwrap()));
        let tb = TrustTable::new(kb.device_id(), local_for(&org, &kb, cb.encode().unwrap()));
        let (ltx, mut lrx) = mpsc::unbounded_channel();
        let auth_a = CoreAuthenticator::new(ka.clone(), ta.clone(), ltx);
        let (ltx2, _) = mpsc::unbounded_channel();
        let auth_b = CoreAuthenticator::new(kb.clone(), tb.clone(), ltx2);
        let ex = [9u8; 32];

        let hb = auth_b.build_hello(&ex);
        let out = auth_a.verify_hello(&hb, kb.device_id(), &ex).unwrap();
        match out {
            HandshakeOutcome::Established(info) => assert_eq!(info.employee_id.as_str(), "QT-B"),
            other => panic!("{other:?}"),
        }
        // Learned and now trusted on A's side.
        assert!(lrx.try_recv().is_ok());
        assert_eq!(ta.check(&kb.device_id()), TrustDecision::Trusted);

        // Wrong exporter (replay) → bad signature.
        assert_eq!(
            auth_a
                .verify_hello(&hb, kb.device_id(), &[1u8; 32])
                .unwrap_err(),
            AuthFailReason::BadSignature
        );
        // TLS id mismatch.
        assert_eq!(
            auth_a.verify_hello(&hb, ka.device_id(), &ex).unwrap_err(),
            AuthFailReason::DeviceIdMismatch
        );
        // Revocation.
        ta.revoke_serial(cb.serial);
        assert_eq!(
            auth_a.verify_hello(&hb, kb.device_id(), &ex).unwrap_err(),
            AuthFailReason::Revoked
        );
        assert_eq!(ta.check(&kb.device_id()), TrustDecision::Revoked);
    }

    #[test]
    fn unenrolled_sides_yield_restricted_and_foreign_org_rejected() {
        let mut org = OrgKey::create();
        let other_org = OrgKey::create();
        let admin = DeviceKey::generate();
        let ka = DeviceKey::generate();
        let kn = DeviceKey::generate();
        let ca = DeviceAuthorization::issue(
            &mut org,
            &ka.public_key_bytes(),
            &req("QT-A"),
            admin.device_id(),
            1,
        )
        .unwrap();
        let ta = TrustTable::new(ka.device_id(), local_for(&org, &ka, ca.encode().unwrap()));
        let tn = TrustTable::new(
            kn.device_id(),
            LocalState {
                msg_port: 1,
                ..Default::default()
            },
        );
        let (tx, _) = mpsc::unbounded_channel();
        let auth_a = CoreAuthenticator::new(ka.clone(), ta.clone(), tx.clone());
        let auth_n = CoreAuthenticator::new(kn.clone(), tn.clone(), tx.clone());
        let ex = [2u8; 32];
        // N (no org) presenting an empty cert to A → Restricted on A.
        let hn = auth_n.build_hello(&ex);
        assert!(matches!(
            auth_a.verify_hello(&hn, kn.device_id(), &ex),
            Ok(HandshakeOutcome::Restricted { .. })
        ));
        // A's authorized hello to N (which cannot verify anything) → Restricted on N.
        let ha = auth_a.build_hello(&ex);
        assert!(matches!(
            auth_n.verify_hello(&ha, ka.device_id(), &ex),
            Ok(HandshakeOutcome::Restricted { .. })
        ));
        // A device of another organization → OrgMismatch.
        let mut oo = other_org;
        let kx = DeviceKey::generate();
        let cx = DeviceAuthorization::issue(
            &mut oo,
            &kx.public_key_bytes(),
            &req("X-1"),
            admin.device_id(),
            1,
        )
        .unwrap();
        let tx_table = TrustTable::new(kx.device_id(), local_for(&oo, &kx, cx.encode().unwrap()));
        let auth_x = CoreAuthenticator::new(kx.clone(), tx_table, tx);
        let hx = auth_x.build_hello(&ex);
        assert_eq!(
            auth_a.verify_hello(&hx, kx.device_id(), &ex).unwrap_err(),
            AuthFailReason::OrgMismatch
        );
    }
}
