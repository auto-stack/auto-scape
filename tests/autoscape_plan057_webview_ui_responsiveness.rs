//! PLAN-057：WebView2 控制器 bounds/visible/zoom 脏标记缓存去重纯逻辑测试（V-04/V-05）。

#![cfg(windows)]

use auto_scape::webview_probe::WebViewApplyCache;
use std::time::Instant;

fn assert_within_10s(started: Instant, label: &str) {
    let secs = started.elapsed().as_secs_f64();
    eprintln!("{label} elapsed: {secs:.3}s");
    assert!(secs <= 10.0, "{label} exceeded 10s budget: {secs:.3}s");
}

#[test]
fn p057_v04_apply_cache_bounds_and_visible_dirty_semantics() {
    let started = Instant::now();
    let mut cache = WebViewApplyCache::default();
    let r0 = [0, 100, 1280, 800];
    let r1 = [0, 100, 1920, 1080];

    assert!(cache.should_apply_bounds(1, 1, r0));
    assert!(cache.should_apply_visible(1, 1, true));
    assert!(!cache.should_apply_bounds(1, 1, r0));
    assert!(!cache.should_apply_visible(1, 1, true));

    assert!(!cache.should_apply_bounds(1, 1, r0));
    assert!(cache.should_apply_visible(1, 1, false));
    assert!(cache.should_apply_bounds(1, 1, r1));
    assert!(!cache.should_apply_visible(1, 1, false));

    assert!(cache.should_apply_bounds(2, 1, r0));
    assert!(cache.should_apply_visible(2, 1, true));

    assert!(cache.should_apply_bounds(1, 2, r1));
    assert!(cache.should_apply_visible(1, 2, false));
    assert!(!cache.should_apply_bounds(1, 2, r1));
    assert!(!cache.should_apply_visible(1, 2, false));

    cache.remove(1);
    assert!(cache.should_apply_bounds(1, 2, r1));
    assert!(!cache.should_apply_bounds(2, 1, r0));

    cache.clear();
    assert!(cache.should_apply_bounds(2, 1, r0));
    assert!(cache.should_apply_visible(2, 1, true));
    assert_within_10s(started, "p057_v04_apply_cache_bounds_and_visible_dirty_semantics");
}

#[test]
fn p057_v05_apply_cache_zoom_dedup_semantics() {
    let started = Instant::now();
    let mut cache = WebViewApplyCache::default();
    let z1 = 1.0f64.to_bits();
    let z2 = 1.25f64.to_bits();

    assert!(cache.should_apply_zoom(1, 1, z1));
    assert!(!cache.should_apply_zoom(1, 1, z1));
    assert!(cache.should_apply_zoom(2, 1, z1));
    assert!(!cache.should_apply_zoom(2, 1, z1));

    assert!(cache.should_apply_zoom(1, 1, z2));
    assert!(!cache.should_apply_zoom(1, 1, z2));
    assert!(!cache.should_apply_zoom(2, 1, z1));
    assert!(cache.should_apply_zoom(1, 1, (1.25f64 + f64::EPSILON).to_bits()));

    assert!(cache.should_apply_zoom(1, 2, z2));
    assert!(!cache.should_apply_zoom(1, 2, z2));
    cache.remove(1);
    assert!(cache.should_apply_zoom(1, 2, z2));
    assert_within_10s(started, "p057_v05_apply_cache_zoom_dedup_semantics");
}
