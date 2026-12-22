use ace_av::age_package::WidgetViewItem;
use auto_scape::auto_shell::{format_tab_display_title, AutoShellRuntime, MAX_TAB_TITLE_UNITS};
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use std::fs;
use std::path::Path;
use tempfile::TempDir;

fn collect_texts(items: &[WidgetViewItem], out: &mut Vec<String>) {
    for item in items {
        match item {
            WidgetViewItem::Element(el) => {
                if let Some(l) = el.label.as_deref() {
                    out.push(l.to_string());
                }
                for (k, v) in &el.properties {
                    if k == "text" || k == "label" {
                        out.push(v.clone());
                    }
                }
                collect_texts(&el.children, out);
            }
            WidgetViewItem::Text(t) => out.push(t.clone()),
            _ => {}
        }
    }
}

#[test]
fn plan049_tab_title_truncation_with_ellipsis_and_tooltip_hint() {
    let long_url = "https://very-long-subdomain.example.com/a/b/c/d/e/f/g/index.html";
    let formatted = format_tab_display_title(long_url, false, false);
    let (visible, hint) = formatted
        .split_once('\u{EE03}')
        .expect("truncated title must carry EE03 tooltip hint");
    assert!(visible.ends_with("..."), "expected trailing '...', got: {visible}");
    let visible_units: usize = visible
        .chars()
        .map(|ch| if ch.is_ascii() { 1 } else { 2 })
        .sum();
    assert!(
        visible_units <= MAX_TAB_TITLE_UNITS,
        "visible width {visible_units} exceeds {MAX_TAB_TITLE_UNITS}: {visible}"
    );
    assert_eq!(hint, long_url, "tooltip hint must preserve full original title/URL");

    // Short titles stay untouched with no tooltip bloat.
    assert_eq!(format_tab_display_title("Gallery", false, false), "Gallery");

    // Narrow mode keeps legacy 6-char + `…` contract.
    assert_eq!(format_tab_display_title("Counter", false, true), "Counte…");
}

#[test]
fn plan049_favorites_bar_new_tab_only_default_and_toggle() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());

    // Default: shown on Gallery / New Tab.
    assert!(host.favorites_bar_new_tab_only());
    assert!(host.favorites_bar_visible());
    assert!(host.effective_favorites_bar_visible());

    // Opening a new tab stays visible on about:blank.
    host.new_tab();
    assert!(host.active_tab_is_new_tab());
    assert!(host.effective_favorites_bar_visible());

    // Navigating to an app page hides the favorites bar automatically.
    host.navigate("app://auto.demo.counter/").expect("navigate counter");
    host.step();
    assert!(!host.active_tab_is_new_tab());
    assert!(!host.effective_favorites_bar_visible());
    assert!(host.favorites_bar_visible(), "master toggle stays true");

    // Disabling new-tab-only restores always-visible bar.
    host.set_favorites_bar_new_tab_only(false);
    assert!(host.effective_favorites_bar_visible());

    // ToggleFavoritesBar still toggles master visibility flag.
    host.toggle_favorites_bar();
    assert!(!host.favorites_bar_visible());
    assert!(!host.effective_favorites_bar_visible());
}

#[test]
fn plan049_new_tab_pending_url_and_dynamic_loading_view() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());

    let prev_active = host.active_index();
    let url = "https://example.org/docs/getting-started-with-autoscape-browser";
    host.new_tab_with_url("app://auto.demo.counter/")
        .expect("open counter in new tab");
    assert_ne!(host.active_index(), prev_active, "must switch to newly opened tab immediately");

    let tab = host.active_tab();
    assert!(tab.pending.is_some(), "target should be pending immediately after open");
    assert_eq!(tab.display_address(), Some("app://auto.demo.counter/"));
    assert_ne!(tab.title(), "新标签页");
    assert_ne!(tab.title(), "Gallery");

    let mut rt = AutoShellRuntime::from_host(&host, false).expect("init auto shell");
    let frame = rt.frame().unwrap();
    let mut texts = Vec::new();
    collect_texts(frame.view(), &mut texts);
    assert!(
        texts.iter().any(|t| t.contains("正在加载页面")),
        "expected dynamic loading view while pending from blank tab, got: {texts:?}"
    );
    assert!(
        !texts.iter().any(|t| t == "本地应用目录"),
        "Gallery content must NOT leak through while loading: {texts:?}"
    );

    // Stopping clears loading view.
    let _ = host.stop();
    rt.sync_from_host(&host, false).unwrap();
    let frame2 = rt.frame().unwrap();
    let mut texts2 = Vec::new();
    collect_texts(frame2.view(), &mut texts2);
    assert!(!texts2.iter().any(|t| t.contains("正在加载页面")));

    // Long URL sanity check on title truncation helper with pending flag.
    let pending_title = format_tab_display_title(url, true, false);
    assert!(pending_title.contains("...\u{EE03}"));
}

#[test]
fn plan049_brand_icon_asset_and_region1_logo_button() {
    let ico_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/autoscape.ico");
    let bytes = fs::read(&ico_path).expect("assets/autoscape.ico exists");
    assert!(bytes.len() > 22, "ico too small");
    assert_eq!(&bytes[..4], &[0, 0, 1, 0], "valid Windows ICO header");
    let count = u16::from_le_bytes([bytes[4], bytes[5]]);
    assert!(count >= 3, "expected 16/32/48 multi-res ICO entries, got {count}");

    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());
    let rt = AutoShellRuntime::from_host(&host, false).expect("init auto shell");
    let frame = rt.frame().unwrap();
    let root = match &frame.view()[0] {
        WidgetViewItem::Element(el) => el,
        _ => panic!("expected root element"),
    };
    let tab_strip = match &root.children[0] {
        WidgetViewItem::Element(el) => el,
        _ => panic!("expected tab strip row"),
    };
    let has_brand_btn = tab_strip.children.iter().any(|item| match item {
        WidgetViewItem::Element(el) if el.tag == "button" => {
            el.label.as_deref().is_some_and(|l| l.contains("compass") || l.contains("AutoScape"))
        }
        _ => false,
    });
    assert!(has_brand_btn, "Region 1 should include AutoScape brand logo button");
}
