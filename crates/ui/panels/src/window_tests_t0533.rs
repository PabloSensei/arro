//! T-0533: the lists of the tool windows. A file in Recent Files keeps a gap after its name, the
//! groups of Endpoints and Beans open and fold by their arrows, and the last crumb of the status
//! bar path is cut with an ellipsis in a narrow window.
//!
//! `cargo test -p panels window_tests_t0533`

use std::fs;
use std::path::Path;

use keymap::workspace as keys;
use lang_api::BeanModel;
use ui_kit::VisualTestContext;
use ui_kit::gpui;
use ui_kit::gpui::{Pixels, Size, TestAppContext, WindowHandle, px, size};
use ui_kit::metrics::SPACE_M;
use workspace::{BEANS_TOOL, Workspace};

use crate::beans::ActiveBeans;
use crate::endpoints::ActiveEndpoints;
use crate::window_tests::{
    bounds_of, click, draw, editor_of, open_palette, open_path, open_sample_window, press,
    sample_project, wait_for_signal,
};
use crate::window_tests_commit_tree::selector;
use crate::window_tests_endpoints::open as open_endpoints;
use crate::window_tests_file_structure_signatures::palette;
use crate::window_tests_spring_beans::{bean, open as open_beans};
use crate::window_tests_ui::{open_test_window, wait_for_outline};

/// The labels of the rows of the Endpoints window, group rows included.
fn endpoint_labels(cx: &mut TestAppContext) -> Vec<String> {
    cx.update(|cx| {
        cx.try_global::<ActiveEndpoints>()
            .map(|panel| {
                panel
                    .0
                    .read(cx)
                    .rows()
                    .iter()
                    .map(|row| row.label.clone())
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// The place of the row with `label` in the Endpoints window.
fn endpoint_row(cx: &mut TestAppContext, label: &str) -> usize {
    cx.update(|cx| {
        cx.global::<ActiveEndpoints>()
            .0
            .read(cx)
            .rows()
            .iter()
            .position(|row| row.label == label)
            .unwrap_or_else(|| panic!("the window has no row {label}"))
    })
}

/// The number of handlers the Endpoints header counts.
fn handlers(cx: &mut TestAppContext) -> usize {
    cx.update(|cx| cx.global::<ActiveEndpoints>().0.read(cx).handlers())
}

/// The labels of the rows of the Beans window, group rows included.
fn bean_labels(cx: &mut TestAppContext) -> Vec<String> {
    cx.update(|cx| {
        cx.try_global::<ActiveBeans>()
            .map(|panel| {
                panel
                    .0
                    .read(cx)
                    .rows()
                    .iter()
                    .map(|row| row.label.clone())
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// The place of the row with `label` in the Beans window.
fn bean_row(cx: &mut TestAppContext, label: &str) -> usize {
    cx.update(|cx| {
        cx.global::<ActiveBeans>()
            .0
            .read(cx)
            .rows()
            .iter()
            .position(|row| row.label == label)
            .unwrap_or_else(|| panic!("the window has no row {label}"))
    })
}

/// Resizes the window, and draws the frame that follows.
fn resize(cx: &mut TestAppContext, window: WindowHandle<Workspace>, to: Size<Pixels>) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.resize(to);
        window.bounds_changed(cx);
    });
    cx.run_until_parked();
    draw(cx, window);
}

/// Recent Files draws the path of a file after its name with a gap. The path here fills the
/// row, so without the gap it would stand against the name.
#[ui_kit::gpui::test]
fn the_path_of_a_recent_file_keeps_a_gap_after_its_name(cx: &mut TestAppContext) {
    let (root, window) = open_sample_window(cx, "t0533-recent-gap");
    let mut deep = root.clone();
    for depth in 1..=10 {
        deep = deep.join(format!("folder{depth:02}"));
    }
    fs::create_dir_all(&deep).unwrap();
    let file = deep.join("Deep.txt");
    fs::write(&file, "deep\n").unwrap();
    open_path(cx, window, &file);
    open_palette(cx, window, keys::RECENT_FILES);
    draw(cx, window);
    let rows = palette(cx, window).read_with(cx, |palette, _| palette.rows_text());
    let index = rows
        .iter()
        .position(|(title, _)| title == "Deep.txt")
        .unwrap_or_else(|| panic!("Recent Files lists the file: {rows:?}"));
    let name = bounds_of(cx, window, selector(format!("palette-title-{index}")));
    let path = bounds_of(cx, window, selector(format!("palette-detail-{index}")));
    let gap = f32::from(path.left() - name.right());
    assert!(
        gap >= SPACE_M - 0.01,
        "the path starts {gap} px after the name, and the gap is {SPACE_M} px: {name:?} {path:?}"
    );
    press(cx, window, "escape");
}

/// A class of Endpoints opens and folds by its arrow: its handlers leave the tree, and the header
/// keeps counting them. The module above it folds the same way.
#[ui_kit::gpui::test]
fn a_group_of_endpoints_folds_by_its_arrow(cx: &mut TestAppContext) {
    let (window, _root) = open_endpoints(cx, "t0533-endpoints-fold");
    let owners = selector(format!(
        "endpoints-row-{}-chevron",
        endpoint_row(cx, "Owners")
    ));
    draw(cx, window);
    click(cx, window, owners);
    draw(cx, window);
    let labels = endpoint_labels(cx);
    assert!(labels.contains(&"Owners".to_owned()), "{labels:?}");
    assert!(labels.contains(&"Vets".to_owned()), "{labels:?}");
    assert!(
        !labels.contains(&"GET /owners/{ownerId}".to_owned()),
        "{labels:?}"
    );
    assert!(!labels.contains(&"POST /owners".to_owned()), "{labels:?}");
    assert!(labels.contains(&"GET /vets.html".to_owned()), "{labels:?}");
    assert_eq!(handlers(cx), 3, "the folded handlers still count");

    click(cx, window, owners);
    draw(cx, window);
    let labels = endpoint_labels(cx);
    assert!(
        labels.contains(&"GET /owners/{ownerId}".to_owned()),
        "{labels:?}"
    );
    assert!(labels.contains(&"POST /owners".to_owned()), "{labels:?}");

    let module = selector(format!(
        "endpoints-row-{}-chevron",
        endpoint_row(cx, "demo")
    ));
    click(cx, window, module);
    draw(cx, window);
    assert_eq!(endpoint_labels(cx), vec!["demo".to_owned()]);
    click(cx, window, module);
    draw(cx, window);
    assert!(endpoint_labels(cx).contains(&"Vets".to_owned()));
}

/// A stereotype of Beans opens and folds by its arrow, and the module above it folds all of its
/// rows. The header keeps counting every bean.
#[ui_kit::gpui::test]
fn a_group_of_beans_folds_by_its_arrow(cx: &mut TestAppContext) {
    let file = Path::new("Owners.txt");
    let model = BeanModel {
        beans: vec![
            bean("owners", "Owners", "@Component", file, 0, 6, Vec::new()),
            bean("repo", "Repo", "@Component", file, 0, 6, Vec::new()),
            bean("clock", "Clock", "@Bean", file, 3, 19, Vec::new()),
        ],
        injections: Vec::new(),
        warnings: Vec::new(),
    };
    let (window, _root) = open_beans(
        cx,
        "t0533-beans-fold",
        &[("Owners.txt", "class Owners {}\n")],
        model,
    );
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(BEANS_TOOL, window, cx)
        })
        .unwrap();
    wait_for_signal(cx, "the beans of the window", |cx| {
        bean_labels(cx).len() > 3
    });
    draw(cx, window);
    let stereotype = selector(format!("beans-row-{}-chevron", bean_row(cx, "@Component")));
    click(cx, window, stereotype);
    draw(cx, window);
    let labels = bean_labels(cx);
    assert!(labels.contains(&"@Component".to_owned()), "{labels:?}");
    assert!(labels.contains(&"clock".to_owned()), "{labels:?}");
    assert!(!labels.contains(&"owners".to_owned()), "{labels:?}");
    assert!(!labels.contains(&"repo".to_owned()), "{labels:?}");

    click(cx, window, stereotype);
    draw(cx, window);
    assert!(bean_labels(cx).contains(&"owners".to_owned()));

    let module = selector(format!("beans-row-{}-chevron", bean_row(cx, "demo")));
    click(cx, window, module);
    draw(cx, window);
    assert_eq!(bean_labels(cx), vec!["demo".to_owned()]);
    let count = cx.update(|cx| cx.global::<ActiveBeans>().0.read(cx).beans().len());
    assert_eq!(count, 3, "the folded beans still count");
    click(cx, window, module);
    draw(cx, window);
    assert!(bean_labels(cx).contains(&"clock".to_owned()));
}

/// In a narrow window the status bar cuts the end of its path with an ellipsis. The last crumb
/// shrinks, and the crumb before it keeps its width.
#[ui_kit::gpui::test]
fn the_last_crumb_of_a_narrow_status_path_is_cut(cx: &mut TestAppContext) {
    let root = sample_project("t0533-status-cut");
    let owner = root.join("src").join("Owner.txt");
    fs::write(&owner, "class Owner\n    method getOwner\n        body\n").unwrap();
    let window = open_test_window(cx, root.clone());
    open_path(cx, window, &owner);
    wait_for_outline(cx, window, &owner);
    let view = editor_of(cx, window, &owner);
    view.update(cx, |view, cx| view.restore_caret(2, 0, cx));
    draw(cx, window);

    let wide_last = bounds_of(cx, window, "st-crumb-1");
    let wide_first = bounds_of(cx, window, "st-crumb-0");
    let wide_path = bounds_of(cx, window, "st-path");
    // The window narrows by the room that is left after the last crumb and by half of the crumb,
    // so the path overflows by half of the crumb.
    let room = wide_path.right() - wide_last.right();
    let cut = wide_last.size.width / 2.;
    let viewport = window
        .update(cx, |_, window, _| window.viewport_size())
        .unwrap();
    resize(
        cx,
        window,
        size(viewport.width - (room + cut), viewport.height),
    );

    let last = bounds_of(cx, window, "st-crumb-1");
    let first = bounds_of(cx, window, "st-crumb-0");
    let path = bounds_of(cx, window, "st-path");
    assert!(
        last.size.width < wide_last.size.width,
        "the last crumb shrinks: {last:?} {wide_last:?}"
    );
    assert!(
        last.size.width > px(0.),
        "the last crumb keeps some of its text: {last:?}"
    );
    assert!(
        last.right() <= path.right() + px(1.),
        "the last crumb stays in the path: {last:?} {path:?}"
    );
    let kept = f32::from(first.size.width) - f32::from(wide_first.size.width);
    assert!(
        kept.abs() <= 0.5,
        "the crumb before keeps its width: {first:?} {wide_first:?}"
    );
}
