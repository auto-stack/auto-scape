//! Host-owned website decisions, isolated by the selected WebView2 profile.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionKind {
    Camera,
    Microphone,
    Location,
    Notifications,
    Clipboard,
    Autoplay,
    Popups,
    PersistentStorage,
}

impl PermissionKind {
    pub fn number(self) -> i32 {
        match self {
            Self::Camera => 0,
            Self::Microphone => 1,
            Self::Location => 2,
            Self::Notifications => 3,
            Self::Clipboard => 4,
            Self::Autoplay => 5,
            Self::Popups => 6,
            Self::PersistentStorage => 7,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Camera => "摄像头",
            Self::Microphone => "麦克风",
            Self::Location => "定位",
            Self::Notifications => "通知",
            Self::Clipboard => "剪贴板",
            Self::Autoplay => "自动播放",
            Self::Popups => "弹窗",
            Self::PersistentStorage => "持久存储",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SavedDecision {
    Allow,
    Deny,
}

impl SavedDecision {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Allow => "允许",
            Self::Deny => "拒绝",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionKey {
    pub(crate) origin: String,
    pub(crate) kind: PermissionKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SiteRule {
    pub(crate) key: PermissionKey,
    pub(crate) decision: SavedDecision,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionAnswer {
    Once,
    AllowSite,
    DenySite,
}

impl PermissionAnswer {
    pub(crate) fn from_command(value: &str) -> Option<Self> {
        match value {
            "once" => Some(Self::Once),
            "allow" => Some(Self::AllowSite),
            "deny" => Some(Self::DenySite),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionPrompt {
    pub(crate) id: i32,
    pub(crate) tab_id: usize,
    pub(crate) key: PermissionKey,
}

#[cfg(windows)]
pub(crate) fn secure_origin(input: &str) -> Option<String> {
    let url = reqwest::Url::parse(input).ok()?;
    if url.scheme() != "https"
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port() == Some(0)
    {
        return None;
    }
    Some(url.origin().ascii_serialization())
}

#[cfg(windows)]
mod storage {
    use super::{secure_origin, PermissionKey, SavedDecision, SiteRule};
    use crate::session_store::SessionLock;
    use serde::{Deserialize, Serialize};
    use std::{fs, io, path::Path};

    const RULES_FILE: &str = "autoscape-site-permissions.json";

    #[derive(Serialize, Deserialize)]
    struct RuleFile {
        version: u32,
        rules: Vec<SiteRule>,
    }

    pub(crate) fn load(profile: &Path) -> io::Result<Vec<SiteRule>> {
        let bytes = match fs::read(profile.join(RULES_FILE)) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(err),
        };
        let data: RuleFile = serde_json::from_slice(&bytes)?;
        if data.version != 1
            || data
                .rules
                .iter()
                .any(|rule| secure_origin(&rule.key.origin).as_deref() != Some(&rule.key.origin))
            || data
                .rules
                .windows(2)
                .any(|rules| !ordered_before(&rules[0].key, &rules[1].key))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid website permissions file",
            ));
        }
        Ok(data.rules)
    }

    fn ordered_before(left: &PermissionKey, right: &PermissionKey) -> bool {
        (&left.origin, left.kind) < (&right.origin, right.kind)
    }

    pub(crate) fn save(
        profile: &Path,
        key: &PermissionKey,
        decision: Option<SavedDecision>,
    ) -> io::Result<()> {
        let _lock = SessionLock::try_acquire_named(profile, "autoscape-site-permissions.lock")?
            .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "website permissions busy"))?;
        let mut rules = load(profile)?;
        let index = rules.partition_point(|rule| ordered_before(&rule.key, key));
        if rules.get(index).is_some_and(|rule| rule.key == *key) {
            rules.remove(index);
        }
        if let Some(decision) = decision {
            rules.insert(
                index,
                SiteRule {
                    key: key.clone(),
                    decision,
                },
            );
        }
        let bytes = serde_json::to_vec_pretty(&RuleFile { version: 1, rules })?;
        auto_host_runtime::state_file::atomic_write(&profile.join(RULES_FILE), &bytes)
    }
}

#[cfg(windows)]
pub(crate) use storage::{load, save};
