use auto_scape::adp::{execute_adp_request, AdpRequest};
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::mcp_server::McpSession;
use auto_scape::web_clipper::{
    build_highlight_replay_script, build_selection_popover_bridge_script,
    normalize_clip_url_for_match, HighlightReplayItem, WebClipperStore,
};
use serde_json::json;
use tempfile::TempDir;

#[test]
fn plan074_url_normalization_text_quote_highlights_and_replay_lookup() {
    assert_eq!(
        normalize_clip_url_for_match("  HTTPS://Docs.Example.COM/guide/intro/#sec-2  "),
        "https://docs.example.com/guide/intro"
    );
    assert_eq!(
        normalize_clip_url_for_match("https://Example.com/"),
        "https://example.com/"
    );
    assert_eq!(
        normalize_clip_url_for_match("https://example.com/post/?id=7#top"),
        "https://example.com/post?id=7"
    );

    let cfg = TempDir::new().unwrap();
    let mut store = WebClipperStore::open(cfg.path());
    let (c1, h1) = store
        .add_or_append_selection_highlight(
            "https://Docs.Example.com/guide/intro/#top",
            "Intro Guide",
            "Important design invariant",
            "Keep this",
            "green",
            "Before ",
            " after",
        )
        .unwrap();
    assert_eq!(h1.color, "green");
    assert_eq!(h1.locator.kind, "text_quote");
    assert!(h1.locator.value.len() <= 1024);

    // Second highlight on equivalent URL appends to the SAME clip.
    let (c2, h2) = store
        .add_or_append_selection_highlight(
            "https://docs.example.com/guide/intro",
            "Intro Guide",
            "Second key quote",
            "Also important",
            "blue",
            "lead ",
            " tail",
        )
        .unwrap();
    assert_eq!(c1.clip_id, c2.clip_id);
    assert_ne!(h1.highlight_id, h2.highlight_id);

    // Persistence + prefix/suffix roundtrip across store reopen.
    let reopened = WebClipperStore::open(cfg.path());
    let items = reopened.highlights_for_url("https://docs.example.com/guide/intro/#section-9");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].prefix, "Before");
    assert_eq!(items[0].suffix, "after");
    assert_eq!(items[0].color, "green");
    assert_eq!(items[1].color, "blue");
}

#[test]
fn plan074_selection_popover_and_replay_js_scripts_structure_and_isolation() {
    let nonce = "abc-nonce-123";
    let bridge = build_selection_popover_bridge_script(nonce);
    assert!(bridge.contains("__autoscapeSelBridgeInstalled"));
    assert!(bridge.contains("attachShadow"));
    assert!(bridge.contains("abc-nonce-123"));
    assert!(bridge.contains("__autoscapeSelection"));
    assert!(bridge.contains("createTreeWalker"));
    assert!(bridge.contains("__autoscapeReplayHighlights"));
    for token in [
        "data-color=\"yellow\"",
        "data-color=\"green\"",
        "data-color=\"blue\"",
        "data-color=\"pink\"",
        "剪藏选区",
        "翻译",
        "问 AI",
        "delete_highlight",
    ] {
        assert!(bridge.contains(token), "missing token `{token}`");
    }

    let items = vec![HighlightReplayItem {
        clip_id: "clip-1".into(),
        highlight_id: "clip-1-hl-1".into(),
        quote: "quote with \"double\" & <tags>".into(),
        note: "line1\nline2".into(),
        color: "yellow".into(),
        prefix: "pre".into(),
        suffix: "suf".into(),
    }];
    let replay_js = build_highlight_replay_script(&items);
    assert!(replay_js.contains("window.__autoscapeReplayHighlights(["));
    assert!(replay_js.contains("clip-1-hl-1"));
    assert!(replay_js.contains("\\\"double\\\""));
    assert!(replay_js.contains("\\nline2"));
}

#[test]
fn plan074_host_selection_popover_actions_clip_translate_ask_ai_delete_and_replay() {
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());
    host.navigate_to_webview_for_test("https://article.example.com/post/")
        .unwrap();
    host.commit_webview_for_test("https://article.example.com/post/", "Sample Post");
    let tid = host.active_tab().id;

    // Highlight action persists text_quote highlight and updates replay count.
    let hl_id = host
        .handle_selection_popover_action(
            tid,
            "highlight",
            "AutoScape makes web clipping effortless.",
            "",
            "pink",
            "Core takeaway",
            "Indeed, ",
            " Read more.",
            "https://article.example.com/post/#intro",
            "Sample Post",
            "",
            "",
        )
        .unwrap();
    assert_eq!(host.last_replayed_highlights_count(), 1);
    let hits = host
        .clipper()
        .highlights_for_url("https://article.example.com/post");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].highlight_id, hl_id);
    assert_eq!(hits[0].color, "pink");
    let clip_id = hits[0].clip_id.clone();

    // clip_selection creates a purified Selection-mode AutoDown clip.
    let sel_clip_id = host
        .handle_selection_popover_action(
            tid,
            "clip_selection",
            "Highlighted rich paragraph.",
            "<p>Highlighted <strong>rich</strong> paragraph.</p>",
            "",
            "Saved via popover",
            "",
            "",
            "https://article.example.com/post",
            "Sample Post",
            "",
            "",
        )
        .unwrap();
    let sel_clip = host.clipper().get_clip(&sel_clip_id).unwrap();
    assert!(sel_clip.autodown_body.contains("**rich**"));
    assert!(sel_clip.autodown_body.contains("Saved via popover"));

    // translate & ask_ai actions run cleanly.
    let tr = host
        .handle_selection_popover_action(
            tid,
            "translate",
            "Knowledge organization is valuable.",
            "",
            "",
            "",
            "",
            "",
            "https://article.example.com/post",
            "Sample Post",
            "",
            "",
        )
        .unwrap();
    assert!(!tr.trim().is_empty());

    let ai = host
        .handle_selection_popover_action(
            tid,
            "ask_ai",
            "AutoDown formats structured notes with media.",
            "",
            "",
            "",
            "",
            "",
            "https://article.example.com/post",
            "Sample Post",
            "",
            "",
        )
        .unwrap();
    assert!(ai.contains("AutoLens"));
    assert!(host.copilot_open());

    // delete_highlight removes the highlight and drops replay count to 0.
    let del = host
        .handle_selection_popover_action(
            tid,
            "delete_highlight",
            "",
            "",
            "",
            "",
            "",
            "",
            "https://article.example.com/post",
            "Sample Post",
            &clip_id,
            &hl_id,
        )
        .unwrap();
    assert_eq!(del, "deleted");
    assert_eq!(
        host.replay_highlights_for_tab(tid, "https://article.example.com/post/"),
        0
    );
}

#[test]
fn plan074_adp_highlights_for_url_and_mcp_53_tools_preserved() {
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let mut host = AutoscapeHost::with_roots(fixture.clone(), cfg.path().to_path_buf());
    host.clipper_mut()
        .add_or_append_selection_highlight(
            "https://notes.example.com/doc/",
            "Doc",
            "Persistent quote",
            "Remember",
            "yellow",
            "A ",
            " B",
        )
        .unwrap();

    let resp = execute_adp_request(
        &mut host,
        &AdpRequest {
            method: "adp.highlights.for_url".into(),
            tab_id: None,
            params: json!({ "url": "https://NOTES.example.com/doc/#frag" }),
        },
    );
    assert!(resp.ok, "adp.highlights.for_url failed: {}", resp.err);
    assert_eq!(resp.data["normalized_url"], "https://notes.example.com/doc");
    assert_eq!(resp.data["count"], 1);
    assert_eq!(resp.data["highlights"][0]["quote"], "Persistent quote");

    // Exact 53-tool MCP contract preserved.
    let pool = HeadlessContextPool::new(
        fixture,
        cfg.path().to_path_buf(),
        true,
        HeadlessViewport::default(),
        ResourceBlockPolicy::default(),
    );
    let mut sess = McpSession::new(pool);
    let tools = sess
        .handle_mcp_message(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))
        .unwrap();
    let list = tools["result"]["tools"].as_array().unwrap();
    assert_eq!(list.len(), 53);
}
