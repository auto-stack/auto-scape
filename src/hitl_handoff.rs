//! Human-in-the-Loop (HITL) Live Handoff Manager (PLAN-029, Tier 2C).
//!
//! When an automated/headless agent encounters login, 2FA, CAPTCHA, or payment
//! confirmation, it MUST pause and request a live handoff so the human completes
//! the step in a visible browser tab sharing the same profile/context. This
//! module never attempts to bypass authentication or anti-bot gates.
//!
//! Zero external crate dependencies.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoffReason {
    LoginRequired,
    TwoFactorAuth,
    CaptchaChallenge,
    PaymentConfirmation,
    UserAttention(String),
}

impl HandoffReason {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "login" | "login_required" => Self::LoginRequired,
            "2fa" | "two_factor_auth" | "mfa" => Self::TwoFactorAuth,
            "captcha" | "captcha_challenge" => Self::CaptchaChallenge,
            "payment" | "payment_confirmation" => Self::PaymentConfirmation,
            other => Self::UserAttention(other.to_string()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoffState {
    Pending,
    ActiveVisible,
    Completed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoffRequest {
    pub id: String,
    pub context_id: String,
    pub tab_index: usize,
    pub url: String,
    pub reason: HandoffReason,
    pub instructions: String,
    pub state: HandoffState,
    pub created_at_ms: u64,
    pub resolved_at_ms: Option<u64>,
    pub resume_note: Option<String>,
}

pub struct HitlHandoffManager {
    next_id: u64,
    requests: BTreeMap<String, HandoffRequest>,
}

impl Default for HitlHandoffManager {
    fn default() -> Self {
        Self::new()
    }
}

impl HitlHandoffManager {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            requests: BTreeMap::new(),
        }
    }

    pub fn request_handoff(
        &mut self,
        context_id: &str,
        tab_index: usize,
        url: &str,
        reason: HandoffReason,
        instructions: &str,
    ) -> HandoffRequest {
        let id = format!("hof-{}", self.next_id);
        self.next_id += 1;
        let req = HandoffRequest {
            id: id.clone(),
            context_id: context_id.to_string(),
            tab_index,
            url: url.to_string(),
            reason,
            instructions: instructions.to_string(),
            state: HandoffState::Pending,
            created_at_ms: now_ms(),
            resolved_at_ms: None,
            resume_note: None,
        };
        self.requests.insert(id, req.clone());
        req
    }

    pub fn mark_visible_tab_opened(&mut self, id: &str) -> Result<HandoffRequest, String> {
        let req = self
            .requests
            .get_mut(id)
            .ok_or_else(|| format!("handoff `{id}` not found"))?;
        if matches!(req.state, HandoffState::Pending) {
            req.state = HandoffState::ActiveVisible;
        }
        Ok(req.clone())
    }

    pub fn complete_handoff(
        &mut self,
        id: &str,
        resume_note: Option<&str>,
    ) -> Result<HandoffRequest, String> {
        let req = self
            .requests
            .get_mut(id)
            .ok_or_else(|| format!("handoff `{id}` not found"))?;
        if matches!(req.state, HandoffState::Completed | HandoffState::Cancelled) {
            return Err(format!("handoff `{id}` is already finalized"));
        }
        req.state = HandoffState::Completed;
        req.resolved_at_ms = Some(now_ms());
        req.resume_note = resume_note.map(|s| s.to_string());
        Ok(req.clone())
    }

    pub fn cancel_handoff(&mut self, id: &str, reason: Option<&str>) -> Result<HandoffRequest, String> {
        let req = self
            .requests
            .get_mut(id)
            .ok_or_else(|| format!("handoff `{id}` not found"))?;
        if matches!(req.state, HandoffState::Completed | HandoffState::Cancelled) {
            return Err(format!("handoff `{id}` is already finalized"));
        }
        req.state = HandoffState::Cancelled;
        req.resolved_at_ms = Some(now_ms());
        req.resume_note = reason.map(|s| s.to_string());
        Ok(req.clone())
    }

    pub fn is_context_paused(&self, context_id: &str) -> bool {
        self.requests.values().any(|r| {
            r.context_id == context_id
                && matches!(r.state, HandoffState::Pending | HandoffState::ActiveVisible)
        })
    }

    pub fn pending_for_context(&self, context_id: &str) -> Vec<HandoffRequest> {
        self.requests
            .values()
            .filter(|r| {
                r.context_id == context_id
                    && matches!(r.state, HandoffState::Pending | HandoffState::ActiveVisible)
            })
            .cloned()
            .collect()
    }

    pub fn list_all(&self) -> Vec<HandoffRequest> {
        self.requests.values().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handoff_lifecycle_pauses_and_resumes_context() {
        let mut mgr = HitlHandoffManager::new();
        assert!(!mgr.is_context_paused("default"));
        let req = mgr.request_handoff(
            "default",
            0,
            "https://example.com/login",
            HandoffReason::CaptchaChallenge,
            "Complete human verification in visible tab",
        );
        assert!(mgr.is_context_paused("default"));
        assert!(!mgr.is_context_paused("other"));
        let opened = mgr.mark_visible_tab_opened(&req.id).unwrap();
        assert_eq!(opened.state, HandoffState::ActiveVisible);
        let done = mgr.complete_handoff(&req.id, Some("signed in")).unwrap();
        assert_eq!(done.state, HandoffState::Completed);
        assert!(!mgr.is_context_paused("default"));
    }
}
