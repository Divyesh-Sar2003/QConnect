//! Administrator operations (`docs/05` §3.2, §3.4, §7): organization creation, key
//! export/import, directory & revocation publishing, pre-authorization tokens, views.

use crate::api::identity::{
    CreateOrgRequest, CreateOrgResult, DeviceView, DirectoryView, DocumentVersions,
    ImportOrgKeyRequest, PreAuthResult, PropagationRow, PropagationView,
};
use crate::app::AppCore;
use crate::bus::CoreEvent;
use anyhow::{anyhow, bail, Context};
use qtonz_identity::authorization::{AuthorizationRequest, ROLE_ADMIN};
use qtonz_identity::documents::{
    DepartmentRecord, DirectorySnapshot, EmployeeRecord, PolicyBundle, PreAuthRecord,
    RevocationEntry, RevocationList, SignedDocument,
};
use qtonz_identity::{preauth, DeviceAuthorization, OrgKey};
use qtonz_proto::policy::PolicyKind;
use qtonz_proto::{DeviceId, EmployeeId};
use qtonz_store::repo::{
    audit, devices as devices_repo, directory as dir_repo, identity as identity_repo,
    policy as policy_repo,
};
use serde_bytes::ByteBuf;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use tracing::info;

impl AppCore {
    pub fn has_org_key(&self) -> bool {
        self.has_org_key.load(Ordering::Relaxed)
    }

    pub(crate) fn load_org_key(&self) -> anyhow::Result<OrgKey> {
        OrgKey::load(&self.keystore)?
            .map(|(k, _)| k)
            .ok_or_else(|| anyhow!("this device does not hold the organization key"))
    }

    fn platform_name() -> String {
        crate::platform::os_name().to_string()
    }

    pub(crate) async fn audit_admin(
        &self,
        action: &str,
        subject: Option<String>,
        detail: Option<String>,
    ) {
        let now = qtonz_store::now_ms();
        let me = self.key.device_id();
        let emp = self.trust.local().employee_id.map(|e| e.to_string());
        let action = action.to_string();
        let _ = self
            .store
            .run(move |c| {
                audit::log(
                    c,
                    now,
                    "admin",
                    &action,
                    Some(&me),
                    emp.as_deref(),
                    subject.as_deref(),
                    detail.as_deref(),
                    "info",
                )
            })
            .await;
    }

    /* ------------------------------------------------------ organization */

    /// First-run: create the organization on this device (it becomes the first admin).
    pub async fn org_create(&self, req: CreateOrgRequest) -> anyhow::Result<CreateOrgResult> {
        if self.identity_state().await != "none" {
            bail!("this device already belongs to an organization");
        }
        for (name, v) in [
            ("organization name", &req.org_name),
            ("display name", &req.display_name),
            ("department id", &req.department_id),
        ] {
            if v.trim().is_empty() {
                bail!("{name} is required");
            }
        }
        if req.export_passphrase.chars().count() < 8 {
            bail!("the export passphrase must be at least 8 characters");
        }
        let now = crate::now_ms();
        let me = self.key.device_id();
        let mut org = OrgKey::create();
        // The creator's device is the registration authority and allocates the
        // first employee ID to its own user.
        let mut directory = DirectorySnapshot {
            org_name: req.org_name.trim().to_string(),
            registration_authority: Some(me.to_hex()),
            ..Default::default()
        };
        let employee_id = directory.register_employee(&me, now).employee_id;
        let cert = DeviceAuthorization::issue(
            &mut org,
            &self.key.public_key_bytes(),
            &AuthorizationRequest {
                employee_id: employee_id.clone(),
                display_name: req.display_name.clone(),
                department_id: req.department_id.clone(),
                designation: req.designation.clone(),
                roles: vec![ROLE_ADMIN.into()],
                device_name: self.config.read().await.device_name.clone(),
                platform: Self::platform_name(),
                expires_days: None,
            },
            self.key.device_id(),
            now,
        )?;
        directory.employees = vec![EmployeeRecord {
            employee_id: employee_id.clone(),
            display_name: req.display_name.trim().into(),
            department_id: req.department_id.trim().into(),
            designation: req.designation.trim().into(),
            email: String::new(),
            is_admin: true,
            status: "active".into(),
            name_revision: 0,
        }];
        directory.departments = vec![DepartmentRecord {
            department_id: req.department_id.trim().into(),
            name: if req.department_name.trim().is_empty() {
                req.department_id.trim().into()
            } else {
                req.department_name.trim().into()
            },
            description: String::new(),
        }];
        directory.authorizations = vec![ByteBuf::from(cert.encode()?)];
        let d_doc =
            SignedDocument::sign(&org, PolicyKind::DirectorySnapshot, 1, me, now, &directory)?;
        let r_doc = SignedDocument::sign(
            &org,
            PolicyKind::RevocationList,
            1,
            me,
            now,
            &RevocationList::default(),
        )?;
        let p_doc = SignedDocument::sign(
            &org,
            PolicyKind::PolicyBundle,
            1,
            me,
            now,
            &PolicyBundle::default(),
        )?;

        // Export first: losing the key means no further enrollments (doc 05 §3.2).
        let export_path = self.export_dir().join(format!(
            "qtonz-org-key-{}.qtk",
            chrono::Local::now().format("%Y%m%d-%H%M")
        ));
        let bytes = org.export(&req.export_passphrase)?;
        std::fs::create_dir_all(self.export_dir())?;
        qtonz_identity::keystore::write_private(&export_path, &bytes)?;
        org.save(&self.keystore)?;
        self.has_org_key.store(true, Ordering::Relaxed);

        self.install_membership(&org.org_id(), &org.public_key_bytes(), &cert, true)
            .await?;
        self.apply_document(&d_doc.encode()?, None).await?;
        self.apply_document(&r_doc.encode()?, None).await?;
        self.apply_document(&p_doc.encode()?, None).await?;
        self.trust
            .set_accept_enrollment(self.config.read().await.admin.accept_enrollment);
        self.after_identity_change().await;
        self.audit_admin(
            "org_created",
            Some(org.org_id().to_hex()),
            Some(req.org_name.clone()),
        )
        .await;
        self.audit_admin(
            "org_key_exported",
            None,
            Some(export_path.display().to_string()),
        )
        .await;
        info!(org = %org.org_id().short(), "organization created");
        Ok(CreateOrgResult {
            org_id: org.org_id().to_hex(),
            employee_id,
            export_path: export_path.display().to_string(),
        })
    }

    fn export_dir(&self) -> PathBuf {
        self.paths.data_dir.join("exports")
    }

    /// Export the organization key (admin devices only).
    pub async fn org_export_key(
        &self,
        passphrase: &str,
        path: Option<String>,
    ) -> anyhow::Result<String> {
        if passphrase.chars().count() < 8 {
            bail!("the export passphrase must be at least 8 characters");
        }
        let mut org = self.load_org_key()?;
        let bytes = org.export(passphrase)?;
        org.save(&self.keystore)?;
        let path = match path {
            Some(p) => PathBuf::from(p),
            None => self.export_dir().join(format!(
                "qtonz-org-key-{}.qtk",
                chrono::Local::now().format("%Y%m%d-%H%M")
            )),
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        qtonz_identity::keystore::write_private(&path, &bytes)?;
        self.audit_admin("org_key_exported", None, Some(path.display().to_string()))
            .await;
        Ok(path.display().to_string())
    }

    /// Import the organization key on an already-enrolled device, making it an
    /// administrator device (`docs/05` §3.2). Recovery on a fresh machine is not
    /// supported in this phase: enroll first, then import.
    pub async fn org_import_key(&self, req: ImportOrgKeyRequest) -> anyhow::Result<()> {
        if self.identity_state().await != "enrolled" {
            bail!("enroll this device first, then import the organization key to make it an administrator device");
        }
        let bytes = std::fs::read(&req.path).with_context(|| format!("reading {}", req.path))?;
        let mut org = OrgKey::import(&bytes, &req.passphrase)?;
        let local = self.trust.local();
        if local.org_id != org.org_id() {
            bail!("this key belongs to a different organization");
        }
        // Re-issue our own authorization with the admin role and publish it.
        let old = DeviceAuthorization::decode(&local.auth_cert)?;
        let now = crate::now_ms();
        let cert = DeviceAuthorization::issue(
            &mut org,
            &self.key.public_key_bytes(),
            &AuthorizationRequest {
                employee_id: old.employee_id.to_string(),
                display_name: old.display_name.clone(),
                department_id: old.department_id.clone(),
                designation: old.designation.clone(),
                roles: vec![ROLE_ADMIN.into()],
                device_name: old.device_name.clone(),
                platform: old.platform.clone(),
                expires_days: None,
            },
            self.key.device_id(),
            now,
        )?;
        org.save(&self.keystore)?;
        self.has_org_key.store(true, Ordering::Relaxed);
        self.install_membership(&org.org_id(), &org.public_key_bytes(), &cert, true)
            .await?;
        let mut dir = self.current_directory().await;
        dir.authorizations.retain(|a| {
            DeviceAuthorization::decode(a)
                .map(|c| c.device_id != cert.device_id)
                .unwrap_or(true)
        });
        dir.authorizations.push(ByteBuf::from(cert.encode()?));
        if let Some(e) = dir
            .employees
            .iter_mut()
            .find(|e| e.employee_id == old.employee_id.as_str())
        {
            e.is_admin = true;
        }
        self.publish_directory(&org, dir).await?;
        self.trust
            .set_accept_enrollment(self.config.read().await.admin.accept_enrollment);
        self.after_identity_change().await;
        self.audit_admin("org_key_imported", None, Some(req.path.clone()))
            .await;
        Ok(())
    }

    /// Persist membership and update the live local state.
    pub(crate) async fn install_membership(
        &self,
        org_id: &qtonz_proto::OrgId,
        org_pubkey: &[u8; 32],
        cert: &DeviceAuthorization,
        holds_key: bool,
    ) -> anyhow::Result<()> {
        let now = qtonz_store::now_ms();
        let cert_bytes = cert.encode()?;
        let emp = cert.employee_id.to_string();
        let (oid, opk, cb) = (*org_id, org_pubkey.to_vec(), cert_bytes.clone());
        self.store
            .run(move |c| {
                identity_repo::set_membership(
                    c,
                    &oid,
                    &opk,
                    Some(&emp),
                    Some(&cb),
                    "enrolled",
                    holds_key,
                    now,
                )
            })
            .await?;
        let is_admin = cert.is_admin();
        self.trust.update_local(|l| {
            l.org_id = *org_id;
            l.org_pubkey = Some(*org_pubkey);
            l.employee_id = Some(cert.employee_id.clone());
            l.display_name = cert.display_name.clone();
            l.auth_cert = cert_bytes.clone();
            l.is_admin = is_admin;
        });
        Ok(())
    }

    /* ------------------------------------------------------- publishing */

    pub(crate) async fn publish_directory(
        &self,
        org: &OrgKey,
        snap: DirectorySnapshot,
    ) -> anyhow::Result<u64> {
        let v = self
            .latest_document(PolicyKind::DirectorySnapshot)
            .await
            .map(|(v, _)| v)
            .unwrap_or(0)
            + 1;
        let doc = SignedDocument::sign(
            org,
            PolicyKind::DirectorySnapshot,
            v,
            self.key.device_id(),
            crate::now_ms(),
            &snap,
        )?;
        self.apply_document(&doc.encode()?, None).await?;
        Ok(v)
    }

    pub(crate) async fn publish_revocations(
        &self,
        org: &OrgKey,
        list: RevocationList,
    ) -> anyhow::Result<u64> {
        let v = self
            .latest_document(PolicyKind::RevocationList)
            .await
            .map(|(v, _)| v)
            .unwrap_or(0)
            + 1;
        let doc = SignedDocument::sign(
            org,
            PolicyKind::RevocationList,
            v,
            self.key.device_id(),
            crate::now_ms(),
            &list,
        )?;
        self.apply_document(&doc.encode()?, None).await?;
        Ok(v)
    }

    /// Publish a policy edited by an administrator. The settings password is not
    /// part of what can be edited this way: its hash is carried over from the policy
    /// in force (see `admin_set_settings_password`).
    pub async fn admin_publish_policy(&self, bundle: PolicyBundle) -> anyhow::Result<u64> {
        let mut bundle = bundle;
        bundle.settings_password_hash = self.current_policy().await.settings_password_hash;
        bundle.settings_lock_minutes = bundle.lock_minutes();
        let v = self.publish_policy_signed(bundle).await?;
        self.audit_admin("policy_published", Some(format!("v{v}")), None)
            .await;
        Ok(v)
    }

    pub(crate) async fn publish_policy_signed(&self, bundle: PolicyBundle) -> anyhow::Result<u64> {
        let org = self.load_org_key()?;
        let v = self
            .latest_document(PolicyKind::PolicyBundle)
            .await
            .map(|(v, _)| v)
            .unwrap_or(0)
            + 1;
        let doc = SignedDocument::sign(
            &org,
            PolicyKind::PolicyBundle,
            v,
            self.key.device_id(),
            crate::now_ms(),
            &bundle,
        )?;
        self.apply_document(&doc.encode()?, None).await?;
        Ok(v)
    }

    /// Issue an authorization for a device and publish the directory containing it.
    pub(crate) async fn issue_and_publish(
        &self,
        device_pubkey: &[u8; 32],
        req: &AuthorizationRequest,
    ) -> anyhow::Result<DeviceAuthorization> {
        // One at a time: two requests approved at the same moment must not read
        // the same counter.
        let _one_at_a_time = self.registration.lock().await;
        let mut org = self.load_org_key()?;
        let mut dir = self.current_directory().await;
        let mut req = req.clone();
        req.employee_id = req.employee_id.trim().to_string();
        let registered = if req.employee_id.is_empty() {
            // A new employee: the next ID, allocated here and nowhere else.
            self.require_registration_authority(&dir)?;
            if req.display_name.trim().is_empty() {
                bail!("a display name is required for a new employee");
            }
            let rec = dir.register_employee(&self.key.device_id(), crate::now_ms());
            req.employee_id = rec.employee_id.clone();
            Some(rec)
        } else {
            // A further device of somebody who already has an ID.
            if !dir.is_registered(&req.employee_id) {
                bail!(
                    "{} is not a registered employee ID; a new employee gets the next ID automatically",
                    req.employee_id
                );
            }
            if let Some(e) = dir
                .employees
                .iter()
                .find(|e| e.employee_id == req.employee_id)
            {
                // The name is the one the directory has, not the one typed on the
                // new device.
                req.display_name = e.display_name.clone();
                if req.department_id.trim().is_empty() {
                    req.department_id = e.department_id.clone();
                }
                if req.designation.trim().is_empty() {
                    req.designation = e.designation.clone();
                }
            }
            None
        };
        let req = &req;
        let cert = DeviceAuthorization::issue(
            &mut org,
            device_pubkey,
            req,
            self.key.device_id(),
            crate::now_ms(),
        )?;
        org.save(&self.keystore)?;
        dir.authorizations.retain(|a| {
            DeviceAuthorization::decode(a)
                .map(|c| c.device_id != cert.device_id)
                .unwrap_or(true)
        });
        dir.authorizations.push(ByteBuf::from(cert.encode()?));
        match dir
            .employees
            .iter_mut()
            .find(|e| e.employee_id == cert.employee_id.as_str())
        {
            Some(e) => {
                if !req.display_name.trim().is_empty() {
                    e.display_name = req.display_name.trim().into();
                }
                if !req.department_id.trim().is_empty() {
                    e.department_id = req.department_id.trim().into();
                }
                if !req.designation.trim().is_empty() {
                    e.designation = req.designation.trim().into();
                }
                e.is_admin = e.is_admin || cert.is_admin();
            }
            None => dir.employees.push(EmployeeRecord {
                employee_id: cert.employee_id.to_string(),
                display_name: cert.display_name.clone(),
                department_id: cert.department_id.clone(),
                designation: cert.designation.clone(),
                email: String::new(),
                is_admin: cert.is_admin(),
                status: "active".into(),
                name_revision: 0,
            }),
        }
        if !cert.department_id.is_empty()
            && !dir
                .departments
                .iter()
                .any(|d| d.department_id == cert.department_id)
        {
            dir.departments.push(DepartmentRecord {
                department_id: cert.department_id.clone(),
                name: cert.department_id.clone(),
                description: String::new(),
            });
        }
        // A consumed pre-auth token leaves the directory.
        dir.preauth
            .retain(|p| p.employee_id != cert.employee_id.as_str());
        self.publish_directory(&org, dir).await?;
        if let Some(rec) = registered {
            self.audit_admin(
                "employee_registered",
                Some(rec.employee_id.clone()),
                Some(format!(
                    "{} · registration {}",
                    cert.display_name, rec.registration_id
                )),
            )
            .await;
            info!(employee = %rec.employee_id, "employee ID allocated");
        }
        Ok(cert)
    }

    /// Only the device the directory names may allocate employee IDs. Two devices
    /// allocating on their own could hand out the same number.
    pub(crate) fn require_registration_authority(
        &self,
        dir: &DirectorySnapshot,
    ) -> anyhow::Result<()> {
        let me = self.key.device_id().to_hex();
        match dir.registration_authority.as_deref() {
            Some(a) if a == me => Ok(()),
            Some(a) => bail!(
                "only the registration authority (device {}) can register a new employee. Approve the request there. No ID has been allocated.",
                DeviceId::from_hex(a)
                    .map(|d| d.fingerprint())
                    .unwrap_or_else(|_| a.to_string())
            ),
            None => bail!(
                "this organization has no registration authority; make an administrator device the authority first. No ID has been allocated."
            ),
        }
    }

    /// Move the registration authority to this administrator device. To be used
    /// when the previous authority is gone for good: while both devices exist only
    /// the one named in the newest directory allocates.
    pub async fn admin_take_registration_authority(&self) -> anyhow::Result<()> {
        let _one_at_a_time = self.registration.lock().await;
        let org = self.load_org_key()?;
        let mut dir = self.current_directory().await;
        let me = self.key.device_id().to_hex();
        if dir.registration_authority.as_deref() == Some(me.as_str()) {
            return Ok(());
        }
        let before = dir.registration_authority.replace(me.clone());
        dir.next_employee_seq = dir.next_seq();
        self.publish_directory(&org, dir).await?;
        self.audit_admin(
            "registration_authority_moved",
            Some(me),
            before.map(|b| format!("from {b}")),
        )
        .await;
        Ok(())
    }

    /* -------------------------------------------------------- admin ops */

    pub async fn admin_revoke_device(
        &self,
        device_id_hex: &str,
        reason: &str,
    ) -> anyhow::Result<()> {
        let org = self.load_org_key()?;
        let id = DeviceId::from_hex(device_id_hex)?;
        if id == self.key.device_id() {
            bail!("refusing to revoke this device's own authorization");
        }
        let row = self
            .store
            .run(move |c| devices_repo::get_device(c, &id))
            .await?
            .ok_or_else(|| anyhow!("unknown device"))?;
        let mut list = self.current_revocations().await;
        if !list
            .entries
            .iter()
            .any(|e| e.serial == row.auth_serial as u64)
        {
            list.entries.push(RevocationEntry {
                serial: row.auth_serial as u64,
                device_id: id.to_hex(),
                employee_id: row.employee_id.clone(),
                reason: reason.to_string(),
                revoked_ms: crate::now_ms(),
            });
        }
        self.publish_revocations(&org, list).await?;
        let mut dir = self.current_directory().await;
        dir.authorizations.retain(|a| {
            DeviceAuthorization::decode(a)
                .map(|c| c.device_id != id)
                .unwrap_or(true)
        });
        self.publish_directory(&org, dir).await?;
        self.audit_admin(
            "device_revoked",
            Some(id.to_hex()),
            Some(reason.to_string()),
        )
        .await;
        Ok(())
    }

    pub async fn admin_set_employee_status(
        &self,
        employee_id: &str,
        active: bool,
    ) -> anyhow::Result<()> {
        let org = self.load_org_key()?;
        let me = self.trust.local().employee_id;
        if !active
            && me
                .as_ref()
                .map(|m| m.as_str() == employee_id)
                .unwrap_or(false)
        {
            bail!("refusing to deactivate the administrator's own account");
        }
        let mut dir = self.current_directory().await;
        let rec = dir
            .employees
            .iter_mut()
            .find(|e| e.employee_id == employee_id)
            .ok_or_else(|| anyhow!("unknown employee"))?;
        rec.status = if active {
            "active".into()
        } else {
            "deactivated".into()
        };
        self.publish_directory(&org, dir).await?;
        self.audit_admin(
            if active {
                "employee_reactivated"
            } else {
                "employee_deactivated"
            },
            Some(employee_id.into()),
            None,
        )
        .await;
        // Deactivation revokes every device of that employee for connection purposes.
        if !active {
            let peers = self.peers.connected().await;
            for p in peers {
                if p.info.employee_id.as_str() == employee_id {
                    self.peers
                        .disconnect(&p.device_id(), qtonz_proto::hello::ByeReason::RevokedYou)
                        .await;
                }
            }
        }
        Ok(())
    }

    pub async fn admin_upsert_employee(&self, rec: EmployeeRecord) -> anyhow::Result<()> {
        let org = self.load_org_key()?;
        if rec.employee_id.trim().is_empty() || rec.display_name.trim().is_empty() {
            bail!("employee id and display name are required");
        }
        let mut dir = self.current_directory().await;
        if !dir.is_registered(&rec.employee_id) {
            bail!(
                "{} is not a registered employee ID. A new employee gets an ID when their device is approved or a token is created for them.",
                rec.employee_id
            );
        }
        let mut rec = rec;
        match dir
            .employees
            .iter_mut()
            .find(|e| e.employee_id == rec.employee_id)
        {
            Some(e) => {
                // A name set by an administrator counts as the next revision, so
                // that it stands against the name the employee chose before it.
                rec.name_revision = if e.display_name == rec.display_name {
                    e.name_revision
                } else {
                    e.name_revision + 1
                };
                *e = rec.clone();
            }
            None => {
                rec.name_revision = 0;
                dir.employees.push(rec.clone());
            }
        }
        if !rec.department_id.is_empty()
            && !dir
                .departments
                .iter()
                .any(|d| d.department_id == rec.department_id)
        {
            dir.departments.push(DepartmentRecord {
                department_id: rec.department_id.clone(),
                name: rec.department_id.clone(),
                description: String::new(),
            });
        }
        self.publish_directory(&org, dir).await?;
        self.audit_admin("employee_upserted", Some(rec.employee_id), None)
            .await;
        Ok(())
    }

    pub async fn admin_upsert_department(&self, rec: DepartmentRecord) -> anyhow::Result<()> {
        let org = self.load_org_key()?;
        if rec.department_id.trim().is_empty() {
            bail!("department id is required");
        }
        let mut dir = self.current_directory().await;
        match dir
            .departments
            .iter_mut()
            .find(|d| d.department_id == rec.department_id)
        {
            Some(d) => *d = rec.clone(),
            None => dir.departments.push(rec.clone()),
        }
        self.publish_directory(&org, dir).await?;
        Ok(())
    }

    /// Remove a department that no employee belongs to.
    pub async fn admin_remove_department(&self, department_id: &str) -> anyhow::Result<()> {
        let org = self.load_org_key()?;
        let mut dir = self.current_directory().await;
        let users = dir
            .employees
            .iter()
            .filter(|e| e.department_id == department_id)
            .count();
        if users > 0 {
            bail!("{users} employee(s) are still in this department; move them first");
        }
        let before = dir.departments.len();
        dir.departments.retain(|d| d.department_id != department_id);
        if dir.departments.len() == before {
            bail!("unknown department");
        }
        self.publish_directory(&org, dir).await?;
        self.audit_admin("department_removed", Some(department_id.into()), None)
            .await;
        Ok(())
    }

    /// Create a single-use pre-authorization token for an employee (`docs/05` §4.2).
    pub async fn admin_create_preauth(
        &self,
        rec: EmployeeRecord,
        valid_days: u32,
    ) -> anyhow::Result<PreAuthResult> {
        let _one_at_a_time = self.registration.lock().await;
        let org = self.load_org_key()?;
        let mut rec = rec;
        rec.employee_id = rec.employee_id.trim().to_string();
        let token = preauth::generate_token();
        let expires_ms = crate::now_ms() + valid_days.max(1) as u64 * 86_400_000;
        let mut dir = self.current_directory().await;
        if rec.employee_id.is_empty() {
            // A token for somebody new: their ID is allocated now, by the authority.
            self.require_registration_authority(&dir)?;
            if rec.display_name.trim().is_empty() {
                bail!("a display name is required for a new employee");
            }
            rec.employee_id = dir
                .register_employee(&self.key.device_id(), crate::now_ms())
                .employee_id;
            if rec.status.is_empty() {
                rec.status = "active".into();
            }
        } else if !dir.is_registered(&rec.employee_id) {
            bail!(
                "{} is not a registered employee ID; leave the ID empty for a new employee",
                rec.employee_id
            );
        }
        if !dir
            .employees
            .iter()
            .any(|e| e.employee_id == rec.employee_id)
        {
            dir.employees.push(rec.clone());
        }
        if !rec.department_id.is_empty()
            && !dir
                .departments
                .iter()
                .any(|d| d.department_id == rec.department_id)
        {
            dir.departments.push(DepartmentRecord {
                department_id: rec.department_id.clone(),
                name: rec.department_id.clone(),
                description: String::new(),
            });
        }
        dir.preauth.retain(|p| p.employee_id != rec.employee_id);
        dir.preauth.push(PreAuthRecord {
            employee_id: rec.employee_id.clone(),
            token_hash: preauth::token_hash(&token),
            expires_ms,
            department_id: rec.department_id.clone(),
            designation: rec.designation.clone(),
            display_name: rec.display_name.clone(),
        });
        self.publish_directory(&org, dir).await?;
        self.audit_admin("preauth_created", Some(rec.employee_id.clone()), None)
            .await;
        Ok(PreAuthResult {
            employee_id: rec.employee_id,
            token,
            expires_ms,
        })
    }

    pub async fn admin_set_accept_enrollment(&self, accept: bool) -> anyhow::Result<()> {
        if !self.has_org_key() {
            bail!("only administrator devices accept enrollment");
        }
        {
            let mut cfg = self.config.write().await;
            cfg.admin.accept_enrollment = accept;
            let _ = cfg.save(&self.paths.config_path);
        }
        self.trust.set_accept_enrollment(accept);
        self.after_identity_change().await;
        Ok(())
    }

    pub async fn admin_block_device(
        &self,
        device_id_hex: &str,
        blocked: bool,
    ) -> anyhow::Result<()> {
        let id = DeviceId::from_hex(device_id_hex)?;
        let now = qtonz_store::now_ms();
        self.store
            .run(move |c| devices_repo::set_local_block(c, &id, blocked, now))
            .await?;
        self.load_trust_from_store().await;
        if blocked {
            self.peers
                .disconnect(&id, qtonz_proto::hello::ByeReason::RevokedYou)
                .await;
        } else {
            self.peers.kick();
        }
        self.bus.emit(CoreEvent::DirectoryChanged);
        Ok(())
    }

    /* ---------------------------------------------------------- views */

    pub async fn directory_view(&self) -> DirectoryView {
        let snap = self.current_directory().await;
        let devices = self
            .store
            .run(devices_repo::list_devices)
            .await
            .unwrap_or_default();
        let connected: std::collections::HashSet<DeviceId> = self
            .peers
            .connected()
            .await
            .iter()
            .map(|c| c.device_id())
            .collect();
        let mut views = Vec::new();
        for d in devices {
            let cert = DeviceAuthorization::decode(&d.auth_cert).ok();
            views.push(DeviceView {
                device_id: d.device_id.to_hex(),
                fingerprint: d.device_id.fingerprint(),
                employee_id: d.employee_id.clone(),
                display_name: cert
                    .as_ref()
                    .map(|c| c.display_name.clone())
                    .unwrap_or_default(),
                device_name: d.device_name.clone(),
                platform: d.platform.clone(),
                is_admin: cert.as_ref().map(|c| c.is_admin()).unwrap_or(false),
                status: d.status.clone(),
                trust: d.trust.clone(),
                connected: connected.contains(&d.device_id) || d.device_id == self.key.device_id(),
                revoked_reason: d.revoked_reason.clone(),
                last_seen_ms: d.last_seen_ms,
                authorization: cert.map(|c| c.summary()),
            });
        }
        let next_employee_id = qtonz_identity::documents::format_employee_id(snap.next_seq());
        DirectoryView {
            org_name: snap.org_name,
            employees: snap.employees,
            departments: snap.departments,
            channel_grants: snap.channel_grants,
            devices: views,
            versions: self.our_versions(),
            is_registration_authority: snap.registration_authority.as_deref()
                == Some(self.key.device_id().to_hex().as_str()),
            next_employee_id,
            registration_authority: snap.registration_authority,
            registrations: snap.registrations,
        }
    }

    pub async fn propagation_view(&self) -> PropagationView {
        let acks = self
            .store
            .run(policy_repo::list_acks)
            .await
            .unwrap_or_default();
        let devices = self
            .store
            .run(devices_repo::list_devices)
            .await
            .unwrap_or_default();
        let connected: std::collections::HashSet<DeviceId> = self
            .peers
            .connected()
            .await
            .iter()
            .map(|c| c.device_id())
            .collect();
        let live = self.peer_versions.read().await.clone();
        let rows = devices
            .iter()
            .filter(|d| d.device_id != self.key.device_id() && d.status == "active")
            .map(|d| {
                let mut v = DocumentVersions {
                    directory: 0,
                    revocation: 0,
                    policy: 0,
                };
                for a in acks.iter().filter(|a| a.device_id == d.device_id) {
                    match a.kind.as_str() {
                        "directory_snapshot" => v.directory = a.version as u64,
                        "revocation_list" => v.revocation = a.version as u64,
                        "policy_bundle" => v.policy = a.version as u64,
                        _ => {}
                    }
                }
                if let Some(l) = live.get(&d.device_id) {
                    v.directory = v.directory.max(l.directory);
                    v.revocation = v.revocation.max(l.revocation);
                    v.policy = v.policy.max(l.policy);
                }
                PropagationRow {
                    device_id: d.device_id.to_hex(),
                    fingerprint: d.device_id.fingerprint(),
                    employee_id: d.employee_id.clone(),
                    device_name: d.device_name.clone(),
                    connected: connected.contains(&d.device_id),
                    acked: v,
                }
            })
            .collect();
        PropagationView {
            current: self.our_versions(),
            rows,
            acks_raw: acks,
        }
    }

    pub async fn audit_recent(
        &self,
        category: Option<String>,
        limit: u32,
    ) -> Vec<qtonz_store::repo::audit::AuditRow> {
        self.store
            .run(move |c| audit::recent(c, category.as_deref(), limit))
            .await
            .unwrap_or_default()
    }

    pub async fn users(&self) -> Vec<dir_repo::UserRow> {
        self.store
            .run(dir_repo::list_users)
            .await
            .unwrap_or_default()
    }

    pub fn employee_id(&self) -> Option<EmployeeId> {
        self.trust.local().employee_id
    }
}
