//! Device Authorization (`docs/05` §3.3): the org-signed binding of a device key to an
//! employee, with roles, serial and optional expiry.

use crate::device_key::verify_signature;
use crate::error::IdentityError;
use crate::org_key::OrgKey;
use qtonz_proto::cbor;
use qtonz_proto::{DeviceId, EmployeeId, OrgId};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub const ROLE_EMPLOYEE: &str = "employee";
pub const ROLE_ADMIN: &str = "admin";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceAuthorization {
    pub version: u8,
    pub org_id: OrgId,
    #[serde(with = "serde_bytes")]
    pub org_pubkey: Vec<u8>,
    pub serial: u64,
    pub device_id: DeviceId,
    #[serde(with = "serde_bytes")]
    pub device_pubkey: Vec<u8>,
    pub employee_id: EmployeeId,
    pub display_name: String,
    pub department_id: String,
    pub designation: String,
    pub roles: Vec<String>,
    pub device_name: String,
    pub platform: String,
    pub issued_ms: u64,
    pub expires_ms: Option<u64>,
    pub issued_by: DeviceId,
    #[serde(with = "serde_bytes")]
    pub signature: Vec<u8>,
}

/// What a UI needs to show about an authorization.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AuthorizationSummary {
    pub serial: String,
    pub device_id: String,
    pub fingerprint: String,
    pub employee_id: String,
    pub display_name: String,
    pub department_id: String,
    pub designation: String,
    pub roles: Vec<String>,
    pub device_name: String,
    pub platform: String,
    #[ts(type = "number")]
    pub issued_ms: u64,
    #[ts(type = "number | null")]
    pub expires_ms: Option<u64>,
    pub issued_by: String,
}

/// Fields the administrator fills in when approving (doc 05 §4 step 8).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AuthorizationRequest {
    pub employee_id: String,
    pub display_name: String,
    pub department_id: String,
    pub designation: String,
    pub roles: Vec<String>,
    pub device_name: String,
    pub platform: String,
    /// Days until expiry; `null` = never.
    pub expires_days: Option<u32>,
}

impl DeviceAuthorization {
    pub fn issue(
        org: &mut OrgKey,
        device_pubkey: &[u8; 32],
        req: &AuthorizationRequest,
        issued_by: DeviceId,
        now_ms: u64,
    ) -> Result<Self, IdentityError> {
        let mut roles: Vec<String> = req.roles.clone();
        if !roles.iter().any(|r| r == ROLE_EMPLOYEE) {
            roles.insert(0, ROLE_EMPLOYEE.into());
        }
        let mut a = Self {
            version: 1,
            org_id: org.org_id(),
            org_pubkey: org.public_key_bytes().to_vec(),
            serial: org.next_serial(),
            device_id: DeviceId::from_public_key(device_pubkey),
            device_pubkey: device_pubkey.to_vec(),
            employee_id: EmployeeId::new(req.employee_id.trim()),
            display_name: req.display_name.trim().to_string(),
            department_id: req.department_id.trim().to_string(),
            designation: req.designation.trim().to_string(),
            roles,
            device_name: req.device_name.clone(),
            platform: req.platform.clone(),
            issued_ms: now_ms,
            expires_ms: req
                .expires_days
                .map(|d| now_ms + d as u64 * 24 * 60 * 60 * 1000),
            issued_by,
            signature: vec![],
        };
        a.signature = org.sign(&a.signing_bytes()?).to_vec();
        Ok(a)
    }

    pub fn signing_bytes(&self) -> Result<Vec<u8>, IdentityError> {
        let mut c = self.clone();
        c.signature.clear();
        Ok(cbor::encode(&c)?)
    }

    pub fn encode(&self) -> Result<Vec<u8>, IdentityError> {
        Ok(cbor::encode(self)?)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, IdentityError> {
        Ok(cbor::decode(bytes)?)
    }

    /// Full verification against the pinned org public key. Does **not** consult the
    /// revocation list or employee status; the caller does that.
    pub fn verify(&self, org_pubkey: &[u8; 32], now_ms: u64) -> Result<(), IdentityError> {
        if self.org_pubkey.as_slice() != org_pubkey
            || self.org_id != OrgId::from_public_key(org_pubkey)
        {
            return Err(IdentityError::WrongOrganization);
        }
        let dev_pk: [u8; 32] = self
            .device_pubkey
            .as_slice()
            .try_into()
            .map_err(|_| IdentityError::DeviceMismatch)?;
        if DeviceId::from_public_key(&dev_pk) != self.device_id {
            return Err(IdentityError::DeviceMismatch);
        }
        if !verify_signature(org_pubkey, &self.signing_bytes()?, &self.signature) {
            return Err(IdentityError::BadSignature);
        }
        if let Some(exp) = self.expires_ms {
            if now_ms > exp {
                return Err(IdentityError::Expired);
            }
        }
        Ok(())
    }

    pub fn is_admin(&self) -> bool {
        self.roles.iter().any(|r| r == ROLE_ADMIN)
    }

    pub fn summary(&self) -> AuthorizationSummary {
        AuthorizationSummary {
            serial: format!("{:x}", self.serial),
            device_id: self.device_id.to_hex(),
            fingerprint: self.device_id.fingerprint(),
            employee_id: self.employee_id.to_string(),
            display_name: self.display_name.clone(),
            department_id: self.department_id.clone(),
            designation: self.designation.clone(),
            roles: self.roles.clone(),
            device_name: self.device_name.clone(),
            platform: self.platform.clone(),
            issued_ms: self.issued_ms,
            expires_ms: self.expires_ms,
            issued_by: self.issued_by.to_hex(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DeviceKey;

    fn req() -> AuthorizationRequest {
        AuthorizationRequest {
            employee_id: "QT-0042".into(),
            display_name: "Siddharth".into(),
            department_id: "DEV".into(),
            designation: "Engineer".into(),
            roles: vec![],
            device_name: "laptop".into(),
            platform: "windows".into(),
            expires_days: Some(365),
        }
    }

    #[test]
    fn issue_verify_tamper_expiry() {
        let mut org = OrgKey::create();
        let dev = DeviceKey::generate();
        let admin = DeviceKey::generate();
        let a = DeviceAuthorization::issue(
            &mut org,
            &dev.public_key_bytes(),
            &req(),
            admin.device_id(),
            1_000,
        )
        .unwrap();
        assert_eq!(a.roles, vec!["employee"]);
        assert!(!a.is_admin());
        let bytes = a.encode().unwrap();
        let back = DeviceAuthorization::decode(&bytes).unwrap();
        assert_eq!(back, a);
        assert!(back.verify(&org.public_key_bytes(), 2_000).is_ok());
        assert!(matches!(
            back.verify(&org.public_key_bytes(), 1_000 + 366 * 86_400_000),
            Err(IdentityError::Expired)
        ));
        assert!(matches!(
            back.verify(&OrgKey::create().public_key_bytes(), 2_000),
            Err(IdentityError::WrongOrganization)
        ));

        let mut t = a.clone();
        t.roles.push("admin".into());
        assert!(matches!(
            t.verify(&org.public_key_bytes(), 2_000),
            Err(IdentityError::BadSignature)
        ));

        let mut m = a.clone();
        m.device_id = DeviceId::from_bytes([1; 32]);
        assert!(matches!(
            m.verify(&org.public_key_bytes(), 2_000),
            Err(IdentityError::DeviceMismatch)
        ));

        let b = DeviceAuthorization::issue(
            &mut org,
            &dev.public_key_bytes(),
            &req(),
            admin.device_id(),
            1_000,
        )
        .unwrap();
        assert_ne!(a.serial, b.serial);
    }
}
