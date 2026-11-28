//! Sign-up (`docs/10` §3 and §4).
//!
//! The joining side: the person gives a name and a designation once. They are kept
//! on this computer and the request is sent, and sent again after a restart, until
//! an administrator's computer has answered. Nothing else is asked.
//!
//! The administrator's side: with automatic registration on, the device that is the
//! registration authority registers a new employee as soon as the request arrives.
//! It decides here what it will not register by itself; such a request waits under
//! Administration for a person to decide, exactly as every request did before.
//!
//! What this does not change: the request still travels on the restricted enrollment
//! connection, the device still proves that it holds its key, and what the new
//! device receives is still an authorization signed with the organization key.
//! Nobody takes part in a conversation without one.

use crate::api::identity::JoinRequest;
use crate::app::AppCore;
use qtonz_identity::authorization::AuthorizationRequest;
use qtonz_identity::name_change::{clean_name, name_problem, same_name};
use qtonz_identity::DeviceAuthorization;
use qtonz_proto::enroll::EnrollRequest;
use qtonz_proto::DeviceId;
use qtonz_store::repo::settings;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::warn;
use ts_rs::TS;

const KEY_PROFILE: &str = "signup.profile";
/// The department a person is put in when nobody chose one. An administrator moves
/// them afterwards.
pub const DEFAULT_DEPARTMENT: &str = "General";
pub const DESIGNATION_MAX: usize = 60;
/// More requests than this in one hour are not an office filling up: the rest wait
/// for a person.
const AUTO_PER_HOUR: usize = 60;

/// What the sign-up screen sends.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SignupRequest {
    pub display_name: String,
    pub designation: String,
    /// Only where the administrator's computer is not found by itself (another
    /// subnet): its address.
    #[serde(default)]
    pub admin_host: Option<String>,
    #[serde(default)]
    pub admin_port: Option<u16>,
    /// An enrollment token, where the administrator handed one out: it names the
    /// employee this computer belongs to.
    #[serde(default)]
    pub token: Option<String>,
}

impl SignupRequest {
    fn join_request(&self) -> JoinRequest {
        JoinRequest {
            display_name: self.display_name.clone(),
            admin_host: self.admin_host.clone(),
            admin_port: self.admin_port,
            token: self.token.clone(),
            designation: Some(self.designation.clone()),
        }
    }
}

/// The designation as it is stored: trimmed, inner runs of white space made one space.
pub fn clean_designation(d: &str) -> String {
    d.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Why `d` cannot be a designation, or `None`.
pub fn designation_problem(d: &str) -> Option<&'static str> {
    if d.chars().any(|c| c.is_control()) {
        return Some("the designation contains a character that cannot be shown");
    }
    let n = clean_designation(d).chars().count();
    if n < 2 {
        Some("the designation needs at least 2 characters")
    } else if n > DESIGNATION_MAX {
        Some("the designation can have at most 60 characters")
    } else {
        None
    }
}

/// What the administrator's device does with a request by itself.
#[derive(Debug)]
pub(crate) enum AutoDecision {
    /// Register a new employee with these details.
    Register(AuthorizationRequest),
    /// Answer the joining device with this reason; nothing is registered.
    Refuse(String),
    /// Leave it for an administrator to decide; the text says why.
    Hold(String),
}

impl AppCore {
    /* -------------------------------------------------------- joining side */

    /// The sign-up screen's one action. Returns as soon as the request is on its
    /// way; the answer arrives through `IdentityChanged`.
    pub async fn signup_start(self: &Arc<Self>, req: SignupRequest) -> anyhow::Result<()> {
        if self.identity_state().await == "enrolled" {
            anyhow::bail!("this computer is already registered");
        }
        if let Some(p) = name_problem(&req.display_name) {
            anyhow::bail!("{p}");
        }
        if let Some(p) = designation_problem(&req.designation) {
            anyhow::bail!("{p}");
        }
        let profile = SignupRequest {
            display_name: clean_name(&req.display_name),
            designation: clean_designation(&req.designation),
            admin_host: req
                .admin_host
                .map(|h| h.trim().to_string())
                .filter(|h| !h.is_empty()),
            admin_port: req.admin_port,
            token: req
                .token
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty()),
        };
        let join = profile.join_request();
        self.store_signup(Some(profile)).await?;
        self.enroll_start(join).await
    }

    /// Give up the sign-up: the stored name is forgotten and the request stops.
    pub async fn signup_cancel(&self) {
        self.clear_signup().await;
        self.enroll_cancel().await;
    }

    /// The name and designation that are waiting to be registered, if any.
    pub async fn signup_profile(&self) -> Option<SignupRequest> {
        self.store
            .run(|c| settings::get::<Option<SignupRequest>>(c, KEY_PROFILE))
            .await
            .ok()
            .flatten()
            .flatten()
    }

    async fn store_signup(&self, profile: Option<SignupRequest>) -> anyhow::Result<()> {
        let now = qtonz_store::now_ms();
        self.store
            .run(move |c| settings::set(c, KEY_PROFILE, &profile, "local", now))
            .await?;
        Ok(())
    }

    /// The sign-up is over: registered, refused, or given up.
    pub(crate) async fn clear_signup(&self) {
        if self.signup_profile().await.is_some() {
            if let Err(e) = self.store_signup(None).await {
                warn!("could not clear the stored sign-up: {e}");
            }
        }
    }

    /// At start: go on with a sign-up that has not been answered yet.
    pub(crate) async fn resume_signup(self: &Arc<Self>) {
        let Some(profile) = self.signup_profile().await else {
            return;
        };
        if self.identity_state().await == "enrolled" {
            self.clear_signup().await;
            return;
        }
        if let Err(e) = self.enroll_start(profile.join_request()).await {
            warn!("could not resume the sign-up: {e}");
        }
    }

    /* ------------------------------------------------- administrator's side */

    /// Decide about a request without a person. Called only with automatic
    /// registration on.
    pub(crate) async fn auto_registration(
        &self,
        device: &DeviceId,
        request: &EnrollRequest,
    ) -> AutoDecision {
        let dir = self.current_directory().await;
        // Only the registration authority allocates employee IDs.
        if self.require_registration_authority(&dir).is_err() {
            return AutoDecision::Hold(
                "this computer is not the registration authority, so it cannot register a new employee by itself"
                    .into(),
            );
        }
        let dev = device.to_hex();
        if self
            .current_revocations()
            .await
            .entries
            .iter()
            .any(|e| e.device_id == dev)
        {
            return AutoDecision::Refuse(
                "This computer has been blocked by the administrator.".into(),
            );
        }
        // A computer the organization already knows is not a new employee.
        let known = dir.authorizations.iter().find_map(|a| {
            DeviceAuthorization::decode(a)
                .ok()
                .filter(|c| c.device_id == *device)
        });
        if let Some(c) = known {
            return AutoDecision::Hold(format!(
                "this computer is already registered for {} ({})",
                c.display_name, c.employee_id
            ));
        }
        if let Some(p) = name_problem(&request.display_name) {
            return AutoDecision::Refuse(format!("Your name was not accepted: {p}."));
        }
        let name = clean_name(&request.display_name);
        // The same name again may be the same person on a new computer, or
        // somebody using a colleague's name. A person has to look at that.
        if let Some(e) = dir
            .employees
            .iter()
            .find(|e| same_name(&e.display_name, &name))
        {
            return AutoDecision::Hold(format!(
                "the name {} is already registered ({}): confirm that this is the same person, or reject",
                e.display_name, e.employee_id
            ));
        }
        let designation = if designation_problem(&request.designation).is_none() {
            clean_designation(&request.designation)
        } else {
            // Not worth refusing somebody for: an administrator can set it.
            String::new()
        };
        {
            let mut times = self.enroll.auto_times.lock().unwrap();
            let hour = Duration::from_secs(3600);
            times.retain(|t| t.elapsed() < hour);
            if times.len() >= AUTO_PER_HOUR {
                return AutoDecision::Hold(format!(
                    "more than {AUTO_PER_HOUR} employees were registered automatically within an hour"
                ));
            }
            times.push(Instant::now());
        }
        AutoDecision::Register(AuthorizationRequest {
            // Empty: a new employee, the next ID is allocated when it is issued.
            employee_id: String::new(),
            display_name: name,
            department_id: DEFAULT_DEPARTMENT.into(),
            designation,
            roles: vec![],
            device_name: request.device_name.clone(),
            platform: request.platform.clone(),
            expires_days: None,
        })
    }

    /// Switch automatic registration on this administrator device.
    pub async fn admin_set_auto_register(&self, on: bool) -> anyhow::Result<()> {
        if !self.has_org_key() {
            anyhow::bail!("only administrator devices register employees");
        }
        {
            let mut cfg = self.config.write().await;
            cfg.admin.auto_register = on;
            let _ = cfg.save(&self.paths.config_path);
        }
        self.audit_admin(
            "auto_register_changed",
            None,
            Some(if on { "on" } else { "off" }.to_string()),
        )
        .await;
        self.after_identity_change().await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn designations_are_cleaned_and_checked() {
        assert_eq!(
            clean_designation("  Senior \t Engineer "),
            "Senior Engineer"
        );
        assert!(designation_problem("E").is_some());
        assert!(designation_problem("QA").is_none());
        assert!(designation_problem(&"x".repeat(60)).is_none());
        assert!(designation_problem(&"x".repeat(61)).is_some());
        assert!(designation_problem("Lead\nEngineer").is_some());
        assert!(designation_problem("ડિઝાઇનર").is_none());
    }
}
