use ace_av::age_package::{WidgetElement, WidgetViewItem};
use auto_scape::auto_shell::AutoShellRuntime;
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_ui_runtime::ui::style::{Style, Variant};
use tempfile::TempDir;

fn element_style(el: &WidgetElement) -> &str {
    el.properties
        .iter()
        .find(|(k, _)| k == "style" || k == "class")
        .map(|(_, v)| v.as_str())
        .unwrap_or("")
}

fn find_button_by_onclick<'a>(el: &'a WidgetElement, msg_substr: &str) -> Option<&'a WidgetElement> {
    el.children.iter().find_map(|item| match item {
        WidgetViewItem::Element(child)
            if child.tag == "button"
                && child
                    .events
                    .iter()
                    .any(|e| e.key.eq_ignore_ascii_case("onclick") && e.message.contains(msg_substr)) =>
        {
            Some(child)
        }
        _ => None,
    })
}

#[test]
fn plan055_whole_tab_pill_hover_and_no_nested_inner_box() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());
    host.new_tab();
    assert_eq!(host.tabs().len(), 2, "expected one inactive and one active tab");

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

    let tab_rows: Vec<&WidgetElement> = tab_strip
        .children
        .iter()
        .filter_map(|item| match item {
            WidgetViewItem::Element(el)
                if el.tag == "row"
                    && find_button_by_onclick(el, "SelectTab").is_some()
                    && find_button_by_onclick(el, "CloseTab").is_some() =>
            {
                Some(el)
            }
            _ => None,
        })
        .collect();

    assert_eq!(
        tab_rows.len(),
        2,
        "expected exactly 2 tab rows (one active, one inactive), got {}",
        tab_rows.len()
    );

    let mut active_count = 0usize;
    let mut inactive_count = 0usize;

    for row in tab_rows {
        let row_style = element_style(row);
        assert!(
            row_style.contains("hover:bg-"),
            "outer tab row must carry hover:bg-*, got: {row_style}"
        );
        let (parsed_row, unmapped_row) = Style::parse_reported(row_style);
        assert!(
            unmapped_row.is_empty(),
            "outer tab row has unmapped tokens {unmapped_row:?} in: {row_style}"
        );
        assert!(
            parsed_row.has_variant(Variant::Hover),
            "outer tab row must parse Variant::Hover, got: {row_style}"
        );

        if row_style.contains("bg-transparent") {
            inactive_count += 1;
        } else {
            active_count += 1;
        }

        let title_btn = find_button_by_onclick(row, "SelectTab").expect("SelectTab button");
        let title_style = element_style(title_btn);
        assert!(
            title_style.contains("bg-transparent"),
            "title button must stay bg-transparent, got: {title_style}"
        );
        assert!(
            !title_style.contains("hover:bg-"),
            "title button must not carry hover:bg-* (would draw nested box), got: {title_style}"
        );
        assert!(
            !title_style.contains("rounded"),
            "title button must not carry rounded (would draw nested box), got: {title_style}"
        );
        let (_, unmapped_title) = Style::parse_reported(title_style);
        assert!(
            unmapped_title.is_empty(),
            "title button has unmapped tokens {unmapped_title:?} in: {title_style}"
        );

        let close_btn = find_button_by_onclick(row, "CloseTab").expect("CloseTab button");
        let close_style = element_style(close_btn);
        assert!(
            close_style.contains("rounded-full"),
            "close button must keep rounded-full hover affordance, got: {close_style}"
        );
        let (_, unmapped_close) = Style::parse_reported(close_style);
        assert!(
            unmapped_close.is_empty(),
            "close button has unmapped tokens {unmapped_close:?} in: {close_style}"
        );
    }

    assert_eq!(active_count, 1, "expected 1 active tab row");
    assert_eq!(inactive_count, 1, "expected 1 inactive tab row");
}
