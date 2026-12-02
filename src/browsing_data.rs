//! Browsing data and privacy management (PLAN-019).
//!
//! Three scopes, each with the boundary the engine can actually prove:
//!
//! - **Cookies for the current site.** Enumerated per host; only cookies whose
//!   host is the current host and whose domain is not shared with a parent
//!   domain are deleted, and shared cookies are reported instead of removed.
//!   Cookies are keyed by host and path, not by port, so the confirmation says so.
//! - **Site storage for the current origin.** Cleared for one exact origin
//!   (`scheme://host:port`) through the engine's Storage domain, so another port
//!   or another host keeps its data.
//! - **The disk cache of the current profile.** Profile-wide by nature; separate
//!   from the two above and from history, permissions and session files.
//!
//! Values, storage contents and credentials are never copied out: only counts
//! and per-category outcomes leave this module.

use serde::{Deserialize, Serialize};

/// The origin the panel is acting on, as the committed page reports it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteScope {
    pub scheme: String,
    pub host: String,
    /// Effective port; `None` only when the scheme has a default port.
    pub port: Option<u16>,
}

impl SiteScope {
    /// Parsed from a committed page address; only http(s) with a host qualifies.
    pub fn parse(address: &str) -> Option<Self> {
        let url = reqwest::Url::parse(address).ok()?;
        // Credentials in the address would name a different thing than the
        // site the engine keys data by.
        if !matches!(url.scheme(), "http" | "https")
            || !url.has_host()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port() == Some(0)
        {
            return None;
        }
        Some(Self {
            scheme: url.scheme().to_owned(),
            host: url.host_str()?.to_owned(),
            port: url.port(),
        })
    }

    /// `scheme://host[:port]`, the exact boundary storage is cleared for.
    pub fn origin(&self) -> String {
        match self.port {
            Some(port) => format!("{}://{}:{port}", self.scheme, self.host),
            None => format!("{}://{}", self.scheme, self.host),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataKind {
    Cookies,
    SiteStorage,
    DiskCache,
}

impl DataKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cookies => "Cookies",
            Self::SiteStorage => "站点存储",
            Self::DiskCache => "网页缓存",
        }
    }

    /// The command argument the shell sends for a category.
    pub fn from_command(value: &str) -> Option<Self> {
        match value {
            "cookies" => Some(Self::Cookies),
            "storage" => Some(Self::SiteStorage),
            "cache" => Some(Self::DiskCache),
            _ => None,
        }
    }

    pub fn command(self) -> &'static str {
        match self {
            Self::Cookies => "cookies",
            Self::SiteStorage => "storage",
            Self::DiskCache => "cache",
        }
    }

    /// What the confirmation says the operation touches.
    pub fn scope_note(self) -> &'static str {
        match self {
            Self::Cookies => "仅本站（按主机与路径，不按端口区分）；共享域 Cookie 会保留",
            Self::SiteStorage => "仅本站来源（含端口）的本地存储与 IndexedDB",
            Self::DiskCache => "本用户配置的整个网页缓存，不是单个站点",
        }
    }
}

/// How one category ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Cleared,
    PartiallyCleared,
    NotAvailable,
    Failed,
}

impl Outcome {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cleared => "已清除",
            Self::PartiallyCleared => "部分清除",
            Self::NotAvailable => "不可用",
            Self::Failed => "失败",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategoryResult {
    pub kind: DataKind,
    pub outcome: Outcome,
    /// Cookies or storage entries the operation acted on; 0 when unknown.
    pub removed: u32,
    /// Kept on purpose (shared-domain cookies), with the reason the UI shows.
    pub kept: u32,
    pub reason: String,
}

/// What an operation acts on: one site, or the whole profile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClearScope {
    Site(SiteScope),
    /// The disk cache of the current WebView2 profile; no site applies.
    Profile,
}

impl ClearScope {
    /// The site, when the operation has one.
    pub fn site(&self) -> Option<&SiteScope> {
        match self {
            Self::Site(site) => Some(site),
            Self::Profile => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClearRequest {
    pub id: i32,
    pub scope: ClearScope,
    pub kinds: Vec<DataKind>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClearReport {
    pub id: i32,
    pub scope: ClearScope,
    pub results: Vec<CategoryResult>,
}

/// Whether a cookie set for `domain` belongs to `host` alone.
///
/// A host-only cookie (domain equal to the host) is the site's own. A cookie
/// on a parent domain (`example.com` while the page is `www.example.com`) is
/// shared with sibling hosts and is never removed here.
pub fn cookie_is_host_only(host: &str, domain: &str) -> bool {
    let host = host.trim_start_matches('.').to_ascii_lowercase();
    let domain = domain.trim_start_matches('.').to_ascii_lowercase();
    host == domain
}

/// The kinds a site-scoped clear can carry; the disk cache is profile-wide and
/// is offered as its own operation.
pub fn site_kinds() -> &'static [DataKind] {
    &[DataKind::Cookies, DataKind::SiteStorage]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn p019_v05_scope_parses_only_http_pages_with_a_host() {
        let site = SiteScope::parse("https://example.com:8443/a/b?x=1").unwrap();
        assert_eq!((site.scheme.as_str(), site.host.as_str(), site.port), ("https", "example.com", Some(8443)));
        assert_eq!(site.origin(), "https://example.com:8443");
        assert_eq!(SiteScope::parse("https://example.com/a").unwrap().origin(), "https://example.com");
        assert_eq!(SiteScope::parse("http://127.0.0.1:9/").unwrap().origin(), "http://127.0.0.1:9");
        assert!(SiteScope::parse("app://auto.gallery/").is_none(), "local app pages have no site data");
        assert!(SiteScope::parse("about:blank").is_none());
        assert!(SiteScope::parse("file:///C:/x").is_none());
        assert!(SiteScope::parse("https://user:pass@example.com/").is_none(), "credentials are no site");
        assert!(SiteScope::parse("https://example.com:0/").is_none(), "port 0 is no site");
        // `reqwest::Url` itself reads `https:///a` as host `a`; that is the
        // parser's answer and the panel shows it, not a guess.
        assert_eq!(SiteScope::parse("https:///a").map(|site| site.host), Some("a".to_owned()));
    }

    #[test]
    fn p019_v05_ports_and_hosts_are_distinct_origins() {
        let a = SiteScope::parse("https://example.com:8000/").unwrap();
        let b = SiteScope::parse("https://example.com:8001/").unwrap();
        assert_ne!(a.origin(), b.origin(), "a different port is a different storage origin");
        let c = SiteScope::parse("https://other.example/").unwrap();
        assert_ne!(a.origin(), c.origin());
    }

    #[test]
    fn p019_v05_only_host_only_cookies_are_the_sites_own() {
        assert!(cookie_is_host_only("example.com", "example.com"));
        assert!(cookie_is_host_only("example.com", ".example.com"), "a leading dot still names the same host");
        assert!(cookie_is_host_only("www.example.com", "www.example.com"));
        assert!(
            !cookie_is_host_only("www.example.com", "example.com"),
            "a parent-domain cookie is shared with sibling hosts"
        );
        assert!(!cookie_is_host_only("a.example.com", "example.com"));
        assert!(!cookie_is_host_only("example.com", "www.example.com"));
        assert!(!cookie_is_host_only("127.0.0.1", "localhost"));
    }

    #[test]
    fn p019_v05_site_operations_never_include_the_profile_cache() {
        assert_eq!(site_kinds(), [DataKind::Cookies, DataKind::SiteStorage]);
        assert!(!site_kinds().contains(&DataKind::DiskCache), "the cache is profile-wide");
        assert!(DataKind::DiskCache.scope_note().contains("整个"));
        assert!(DataKind::Cookies.scope_note().contains("不按端口"));
    }
}
