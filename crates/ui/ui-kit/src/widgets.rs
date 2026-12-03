//! Buttons, icons, islands, tooltips and the frame of tool windows.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::Theme;
use crate::metrics::*;

/// A themed icon from `assets/icons`, picking the `_dark` variant when it exists.
pub fn icon(name: &str, theme: &Theme) -> Img {
    icon_sized(name, ICON, theme)
}

pub fn icon_sized(name: &str, size: f32, theme: &Theme) -> Img {
    let path = crate::icon_file(theme.icon_set(), name, theme.dark, size);
    #[cfg(any(test, feature = "test-support"))]
    let selector = path.to_string();
    let image = img(crate::icon_raster::icon_source(path, size))
        .size(px(size))
        .flex_none();
    #[cfg(any(test, feature = "test-support"))]
    let image = image.debug_selector(move || selector.clone());
    image
}

/// The group of a checkbox row: an empty box brightens its border while the pointer is on the
/// row, so the label brightens it too.
const CHECKBOX_ROW: &str = "checkbox-row";

/// The border of an empty checkbox: the secondary text colour, which keeps the box in sight on
/// the dialogs and the tool windows of every theme. The tests of `checkbox_tests` check it.
pub fn checkbox_border(theme: &Theme) -> Hsla {
    theme.text_secondary
}

/// The border of an empty checkbox under the pointer: the text colour, the brightest one.
pub fn checkbox_border_hover(theme: &Theme) -> Hsla {
    theme.text
}

/// A checkbox: an accent square with a check mark when `on`, and an empty square with the
/// border of [`checkbox_border`] when off.
pub fn checkbox(on: bool, theme: &Theme) -> Div {
    checkbox_box(on, theme, false).children(on.then(|| icon_sized("general/check", 10., theme)))
}

/// The square of a checkbox without its mark. An empty square brightens its border under the
/// pointer, and the square of a checkbox row does so while the pointer is on the row.
fn checkbox_box(on: bool, theme: &Theme, in_row: bool) -> Div {
    let (background, border) = if on {
        (theme.accent, theme.accent)
    } else {
        (theme.popup_bg, checkbox_border(theme))
    };
    let hover = checkbox_border_hover(theme);
    let square = div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(14.))
        .rounded(px(3.))
        .border_1()
        .border_color(border)
        .bg(background);
    match (on, in_row) {
        (true, _) => square,
        (false, true) => square.group_hover(CHECKBOX_ROW, move |style| style.border_color(hover)),
        (false, false) => square.hover(move |style| style.border_color(hover)),
    }
}

/// A checkbox with its label: the whole row takes the click, as a setting of IDEA does,
/// so the caller puts its handler on the row.
pub fn checkbox_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let label = label.into();
    checkbox_row_labelled(id, label.clone(), label, on, theme)
}

/// [`checkbox_row`] with a label of its own, such as one that marks the words of a search. The
/// test probe of the row names the plain `text` of the label.
pub fn checkbox_row_labelled(
    id: impl Into<ElementId>,
    label: impl IntoElement,
    text: impl Into<SharedString>,
    on: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let (hover, pressed) = (theme.hover, theme.pressed);
    let text = text.into();
    let id = id.into();
    #[cfg(any(test, feature = "test-support"))]
    let name = id.to_string();
    #[cfg(any(test, feature = "test-support"))]
    let box_name = format!("{name}-box");
    let mark = on.then(|| icon_sized("general/check", 10., theme));
    #[cfg(any(test, feature = "test-support"))]
    let mark = mark.map(|mark| {
        let mark_name = format!("{name}-mark");
        mark.debug_selector(move || mark_name.clone())
    });
    let box_ = checkbox_box(on, theme, true).children(mark);
    #[cfg(any(test, feature = "test-support"))]
    let box_ = box_.debug_selector(move || box_name.clone());
    let row = div()
        .id(id)
        .group(CHECKBOX_ROW)
        .flex()
        .items_center()
        .gap(px(SPACE_S))
        .min_h(px(ROW_HEIGHT))
        .px(px(SPACE_S))
        .rounded(px(ROW_RADIUS))
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .child(box_)
        .child(div().min_w_0().text_color(theme.text).child(label));
    #[cfg(any(test, feature = "test-support"))]
    let row = row.child(crate::bounds_probe(name, Some(text)));
    #[cfg(not(any(test, feature = "test-support")))]
    let _ = text;
    row
}

/// The field of a dropdown: the chosen value and a chevron. The caller keeps the list
/// open or closed and draws [`select_menu`] under it, so the page owns the keys.
pub fn select_field(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    open: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let (hover, pressed) = (theme.hover, theme.pressed);
    let label = label.into();
    let id = id.into();
    #[cfg(any(test, feature = "test-support"))]
    let name = id.to_string();
    let field = div()
        .id(id)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(SPACE_S))
        .min_w(px(180.))
        .h(px(CONTROL_HEIGHT))
        .px(px(SPACE_M))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(if open {
            theme.accent
        } else {
            theme.control_border
        })
        .bg(theme.popup_bg)
        .cursor_pointer()
        .occlude()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .child(div().min_w_0().truncate().child(label.clone()))
        .child(icon_sized("general/chevronDown", TEXT_SMALL, theme));
    #[cfg(any(test, feature = "test-support"))]
    let field = field.child(crate::bounds_probe(name, Some(label)));
    field
}

/// The popup of a dropdown, under its field.
pub fn select_menu(theme: &Theme) -> Div {
    popup_frame(theme)
        .flex()
        .flex_col()
        .p(px(SPACE_XS))
        .min_w(px(180.))
}

/// One value of the list of a dropdown. `chosen` marks the value in force, `marked` the
/// one the pointer or the keys are on.
/// One value of the list of a dropdown. `chosen` marks the value in force, `marked` the
/// one the pointer or the keys are on.
pub fn select_option(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    chosen: bool,
    marked: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let label = label.into();
    option_row(id, chosen, marked, theme, move || {
        div().min_w_0().truncate().child(label.clone())
    })
}

/// [`select_option`] with a second line of grey detail, such as the folder of a JDK under
/// its version.
pub fn select_option_detailed(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    chosen: bool,
    marked: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let label = label.into();
    let detail = detail.into();
    let muted = theme.text_secondary;
    option_row(id, chosen, marked, theme, move || {
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(div().truncate().child(label.clone()))
            .child(
                div()
                    .truncate()
                    .text_size(px(TEXT_SMALL))
                    .text_color(muted)
                    .child(detail.clone()),
            )
    })
}

/// The row of a value of a dropdown: the mark of the chosen value and the label the caller
/// draws, on the highlighted or the hovered background.
fn option_row(
    id: impl Into<ElementId>,
    chosen: bool,
    marked: bool,
    theme: &Theme,
    label: impl FnOnce() -> Div,
) -> Stateful<Div> {
    let hover = theme.selection_hover;
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(SPACE_S))
        .min_h(px(ROW_HEIGHT))
        .px(px(SPACE_S))
        .rounded(px(ROW_RADIUS))
        .text_color(theme.text)
        .cursor_pointer()
        .when(marked, |this| this.bg(theme.selection))
        .when(!marked, |this| this.hover(move |style| style.bg(hover)))
        .child(
            div()
                .size(px(TEXT_SMALL))
                .flex_none()
                .children(chosen.then(|| icon_sized("general/check", TEXT_SMALL, theme))),
        )
        .child(label())
}

/// The icon button that stands inside a field at its right edge, such as the folder of a
/// path field. It is smaller than the button of a toolbar, so the border of the field keeps
/// its inset.
pub fn field_button(
    id: impl Into<ElementId>,
    name: &str,
    label: impl Into<SharedString>,
    shortcut: Option<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    let (hover, pressed) = (theme.hover, theme.pressed);
    let label = label.into();
    let id = id.into();
    #[cfg(any(test, feature = "test-support"))]
    let probe = id.to_string();
    let button = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(FIELD_BUTTON))
        .rounded(px(ROW_RADIUS))
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .tooltip(move |_, cx| tooltip(label.clone(), shortcut.clone(), cx))
        .tooltip_show_delay(TOOLTIP_CREATE_DELAY)
        .child(icon_sized(name, FIELD_BUTTON_ICON, theme));
    #[cfg(any(test, feature = "test-support"))]
    let button = button.child(crate::bounds_probe(probe, None));
    button
}

/// The header of a block that folds away, such as the advanced settings of a form: a
/// chevron that names the state and the title. The caller draws the block itself and
/// toggles it on a click.
pub fn collapsible_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    open: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let (hover, pressed) = (theme.hover, theme.pressed);
    let label = label.into();
    let id = id.into();
    #[cfg(any(test, feature = "test-support"))]
    let probe = id.to_string();
    let row = div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(SPACE_XS))
        .h(px(CONTROL_HEIGHT))
        .rounded(px(ROW_RADIUS))
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .child(icon_sized(
            if open {
                "general/chevronDown"
            } else {
                "general/chevronRight"
            },
            TEXT_SMALL,
            theme,
        ))
        .child(div().min_w_0().child(label.clone()));
    #[cfg(any(test, feature = "test-support"))]
    let row = row.child(crate::bounds_probe(probe, Some(label)));
    row
}

/// The icon button of a tool window header: `icon_button` without the occlusion. An occluding
/// button would take the hover of its window away, and the header would hide under the pointer
/// that reached one of its buttons.
pub fn header_icon_button(
    id: impl Into<ElementId>,
    name: &str,
    label: impl Into<SharedString>,
    shortcut: Option<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    icon_button_with_occlusion(id, name, label, shortcut, false, theme)
}

/// Toolbar-style square button with hover and pressed states, its name and its key.
pub fn icon_button(
    id: impl Into<ElementId>,
    name: &str,
    label: impl Into<SharedString>,
    shortcut: Option<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    icon_button_with_occlusion(id, name, label, shortcut, true, theme)
}

/// The icon button of a panel header keeps the hover of its panel: an occluding hitbox
/// would take the group hover away from the panel, and the tools would hide under the
/// pointer that found them.
fn icon_button_with_occlusion(
    id: impl Into<ElementId>,
    name: &str,
    label: impl Into<SharedString>,
    shortcut: Option<SharedString>,
    occlude: bool,
    theme: &Theme,
) -> Stateful<Div> {
    button_frame_with_occlusion(id, label, shortcut, occlude, theme).child(icon(name, theme))
}

/// The same button with the larger icons of the main toolbar.
pub fn toolbar_button(
    id: impl Into<ElementId>,
    name: &str,
    label: impl Into<SharedString>,
    shortcut: Option<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    button_frame(id, label, shortcut, theme).child(icon_sized(name, ICON, theme))
}

/// The frame under an icon button. The name is required: a button without a tooltip is
/// not a button the user can know.
pub fn button_frame(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    shortcut: Option<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    button_frame_with_occlusion(id, label, shortcut, true, theme)
}

fn button_frame_with_occlusion(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    shortcut: Option<SharedString>,
    occlude: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let (hover, pressed) = (theme.hover, theme.pressed);
    let label = label.into();
    let id = id.into();
    #[cfg(any(test, feature = "test-support"))]
    let name = id.to_string();
    let button = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(ICON_BUTTON))
        .rounded(px(CONTROL_RADIUS))
        .when(occlude, |this| this.occlude())
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .tooltip(move |_, cx| tooltip(label.clone(), shortcut.clone(), cx))
        .tooltip_show_delay(TOOLTIP_CREATE_DELAY);
    #[cfg(any(test, feature = "test-support"))]
    let button = button.child(crate::bounds_probe(name, None));
    button
}

/// Text button with an optional leading icon and a trailing chevron.
pub fn toolbar_dropdown(
    id: impl Into<ElementId>,
    leading: Option<AnyElement>,
    label: impl Into<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    toolbar_dropdown_with(id, leading, label, None, theme)
}

/// The same dropdown with a cap on its width. A longer label is cut with an ellipsis and
/// the tooltip keeps the whole one: a row of such widgets shrinks before anything near
/// them leaves the window.
pub fn toolbar_dropdown_fitted(
    id: impl Into<ElementId>,
    leading: Option<AnyElement>,
    label: impl Into<SharedString>,
    max_width: f32,
    theme: &Theme,
) -> Stateful<Div> {
    toolbar_dropdown_with(id, leading, label, Some(max_width), theme)
}

fn toolbar_dropdown_with(
    id: impl Into<ElementId>,
    leading: Option<AnyElement>,
    label: impl Into<SharedString>,
    max_width: Option<f32>,
    theme: &Theme,
) -> Stateful<Div> {
    let (hover, pressed) = (theme.hover, theme.pressed);
    let label = label.into();
    let id = id.into();
    #[cfg(any(test, feature = "test-support"))]
    let name = id.to_string();
    let dropdown = div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(SPACE_XS))
        .h(px(CONTROL_HEIGHT))
        .px(px(SPACE_S))
        .rounded(px(CONTROL_RADIUS))
        .text_size(px(UI_SIZE))
        .occlude()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .children(leading);
    let dropdown = match max_width {
        Some(max_width) => {
            let full = label.clone();
            dropdown
                .min_w_0()
                .max_w(px(max_width))
                .flex_shrink(1.)
                .child(div().min_w_0().truncate().child(label.clone()))
                .tooltip(move |_, cx| tooltip(full.clone(), None, cx))
                .tooltip_show_delay(TOOLTIP_CREATE_DELAY)
        }
        None => dropdown.child(label.clone()),
    };
    let dropdown = dropdown.child(icon_sized("general/chevronDown", TEXT_SMALL, theme));
    #[cfg(any(test, feature = "test-support"))]
    let dropdown = dropdown.child(crate::bounds_probe(name, Some(label)));
    dropdown
}

/// Minimize, maximize and close: the areas Windows answers for itself.
pub fn window_button(
    id: &'static str,
    name: &str,
    label: impl Into<SharedString>,
    area: WindowControlArea,
    danger: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let path = crate::icon_file(theme.icon_set(), name, theme.dark, ICON);
    let label = label.into();
    let hover = if danger {
        theme.close_hover
    } else {
        theme.hover
    };
    let pressed = if danger {
        theme.close_hover.opacity(0.8)
    } else {
        theme.pressed
    };
    let over = theme.over_accent;
    let button = div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .group(id)
        .flex()
        .items_center()
        .justify_center()
        .w(px(WINDOW_BUTTON_WIDTH))
        .h(px(TOOLBAR_HEIGHT))
        .window_control_area(area)
        .occlude()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .tooltip(move |_, cx| tooltip(label.clone(), None, cx))
        .tooltip_show_delay(TOOLTIP_CREATE_DELAY)
        .child(
            svg()
                .path(path)
                .size(px(ICON))
                .text_color(theme.text)
                .when(danger, |this| {
                    this.group_hover(id, move |style| style.text_color(over))
                }),
        );
    #[cfg(any(test, feature = "test-support"))]
    let button = button.child(crate::bounds_probe(id, None));
    button
}

/// A button of the tool window stripes.
pub fn stripe_button(
    id: impl Into<ElementId>,
    icon_name: &str,
    label: SharedString,
    shortcut: Option<SharedString>,
    selected: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let (hover, pressed) = (theme.hover, theme.pressed);
    let id = id.into();
    #[cfg(any(test, feature = "test-support"))]
    let name = id.to_string();
    let button = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(STRIPE_BUTTON))
        .flex_none()
        .rounded(px(CONTROL_RADIUS))
        .occlude()
        .when(selected, |this| this.bg(pressed))
        .when(!selected, |this| this.hover(move |style| style.bg(hover)))
        .active(move |style| style.bg(pressed))
        .tooltip(move |_, cx| tooltip(label.clone(), shortcut.clone(), cx))
        .tooltip_show_delay(TOOLTIP_CREATE_DELAY)
        .child(icon_sized(icon_name, STRIPE_ICON, theme));
    #[cfg(any(test, feature = "test-support"))]
    let button = button.child(crate::bounds_probe(name, None));
    button
}

/// Rounded panel: the unit of the Islands layout.
pub fn island(theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(px(ISLAND_RADIUS))
        .border_1()
        .border_color(theme.border)
        .bg(theme.island_bg)
}

/// Buttons a tool window shows only under the pointer. `on_hide` hides the panel.
/// Hide has the key of the whole tool window, as the window binds it.
pub fn panel_tools(
    group: &'static str,
    on_hide: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    theme: &Theme,
) -> Div {
    div()
        .flex()
        .items_center()
        .invisible()
        .group_hover(group, |style| style.visible())
        .debug_selector(move || format!("{group}-tools"))
        .child(
            icon_button_with_occlusion(
                SharedString::from(format!("{group}-hide")),
                "general/hide",
                "Hide",
                Some("Shift+Escape".into()),
                false,
                theme,
            )
            .debug_selector(move || format!("{group}-hide"))
            .on_click(on_hide),
        )
}

/// The header of every tool window, one height and one row: the title and the tabs of the
/// window on the left, its actions on the right, then the Options button, which opens the
/// menu of the window, and the Hide button. The actions, the Options button and Hide show
/// only under the pointer over the window. `name` is the window alone: the ids and the debug
/// selectors of its buttons are its own, while the tools of a group share the names of the
/// group.
pub fn tool_header(
    head: impl IntoElement,
    actions: impl IntoElement,
    group: &'static str,
    name: &'static str,
    on_options: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_hide: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    theme: &Theme,
) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .flex_none()
        .h(px(CONTROL_HEIGHT))
        .pl(px(SPACE_M))
        .pr(px(SPACE_S))
        .text_size(px(UI_SIZE))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(SPACE_XS))
                .min_w_0()
                .child(head),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(SPACE_XS))
                .flex_none()
                // The actions and the Options button show only under the pointer over the
                // window, as Hide does. A hidden element is not painted, so its buttons are not
                // on screen until the pointer reaches the window.
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(SPACE_XS))
                        .invisible()
                        .group_hover(group, |style| style.visible())
                        .child(actions)
                        .child(
                            div()
                                .debug_selector(move || format!("{name}-options"))
                                .child(
                                    icon_button_with_occlusion(
                                        SharedString::from(format!("{name}-options")),
                                        "general/moreVertical",
                                        "Options",
                                        None,
                                        false,
                                        theme,
                                    )
                                    .on_click(on_options),
                                ),
                        ),
                )
                .child(
                    div()
                        .debug_selector(move || format!("{name}-hide"))
                        .child(panel_tools(group, on_hide, theme)),
                ),
        )
}

/// The header of a tool window whose title is its only text.
pub fn panel_header(
    title: impl Into<SharedString>,
    group: &'static str,
    name: &'static str,
    on_options: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_hide: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    theme: &Theme,
) -> Div {
    tool_header(
        div().font_weight(FontWeight::MEDIUM).child(title.into()),
        div(),
        group,
        name,
        on_options,
        on_hide,
        theme,
    )
}

pub fn popup_shadow(theme: &Theme) -> Vec<BoxShadow> {
    let alpha = if theme.dark { 0.45 } else { 0.18 };
    vec![BoxShadow {
        color: hsla(0., 0., 0., alpha),
        offset: point(px(0.), px(8.)),
        blur_radius: px(24.),
        spread_radius: px(0.),
        inset: false,
    }]
}

/// The one frame of a floating surface: the popup background, a hairline border,
/// the popup radius and the themed shadow.
pub fn popup_frame(theme: &Theme) -> Div {
    div()
        .bg(theme.popup_bg)
        .border_1()
        .border_color(theme.border)
        .rounded(px(8.))
        .shadow(popup_shadow(theme))
}

/// How long a tooltip waits before it shows over a button.
pub const TOOLTIP_DELAY: Duration = Duration::from_millis(500);
/// After a tooltip closes, the next one on a neighbouring button shows at once
/// for this long.
pub const TOOLTIP_WARM: Duration = Duration::from_millis(1000);
/// The gap between a tooltip and the control under it.
pub const TOOLTIP_GAP: f32 = SPACE_S;

/// The rule of tooltip delays: half a second from rest, none while the pointer
/// walks the buttons that just showed a tooltip.
#[derive(Clone, Copy, Debug, Default)]
pub struct TooltipTiming {
    shown: Option<Instant>,
    hidden: Option<Instant>,
}

impl TooltipTiming {
    pub const fn new() -> Self {
        Self {
            shown: None,
            hidden: None,
        }
    }

    fn recent(at: Option<Instant>, now: Instant) -> bool {
        at.is_some_and(|at| now.saturating_duration_since(at) <= TOOLTIP_WARM)
    }

    /// The delay of the tooltip that starts hovering at `now`.
    pub fn delay(&self, now: Instant) -> Duration {
        if Self::recent(self.shown, now) || Self::recent(self.hidden, now) {
            Duration::ZERO
        } else {
            TOOLTIP_DELAY
        }
    }

    /// A tooltip became visible at `now`.
    pub fn shown(&mut self, now: Instant) {
        self.shown = Some(now);
    }

    /// A tooltip closed at `now`.
    pub fn hidden(&mut self, now: Instant) {
        self.hidden = Some(now);
        self.shown = None;
    }
}

static TOOLTIP_TIMING: Mutex<TooltipTiming> = Mutex::new(TooltipTiming::new());

/// The delay GPUI waits before it asks for a tooltip. It is zero: the entity of the
/// tooltip is created when the pointer enters the element, and that is where the real
/// wait is decided. A view drawn once keeps its frame, so a delay read at draw time would
/// be the delay of the previous hover.
pub const TOOLTIP_CREATE_DELAY: Duration = Duration::ZERO;

/// The delay of the next tooltip, as GPUI needs it: none. Kept for call sites that still
/// pass a delay explicitly; the wait itself is in [`Tooltip`].
pub const fn tooltip_show_delay() -> Duration {
    TOOLTIP_CREATE_DELAY
}

/// The delay of a tooltip whose element is entered now.
fn tooltip_wait() -> Duration {
    let now = Instant::now();
    TOOLTIP_TIMING
        .lock()
        .map_or(TOOLTIP_DELAY, |timing| timing.delay(now))
}

/// Where a tooltip of `size` stands for a control at `anchor`: under the control
/// with a small gap, above it when the bottom of the window is too close, and
/// always inside the window.
pub fn tooltip_position(
    anchor: Bounds<Pixels>,
    size: Size<Pixels>,
    viewport: Size<Pixels>,
) -> Point<Pixels> {
    let margin = px(SPACE_M);
    let max_x = (viewport.width - size.width - margin).max(margin);
    let x = anchor.left().clamp(margin, max_x);
    let below = anchor.bottom() + px(TOOLTIP_GAP);
    let y = if below + size.height + margin <= viewport.height {
        below
    } else {
        (anchor.top() - px(TOOLTIP_GAP) - size.height).max(margin)
    };
    point(x, y)
}

/// A tooltip with an optional shortcut. It is created when the pointer enters its
/// element and shows itself after the delay of that moment, so a cached frame cannot
/// keep the delay of a past render.
pub struct Tooltip {
    text: SharedString,
    shortcut: Option<SharedString>,
    ready: bool,
    shown_at: Option<Instant>,
}

impl Drop for Tooltip {
    fn drop(&mut self) {
        // A tooltip that never became visible does not open the warm window.
        if self.shown_at.is_none() {
            return;
        }
        if let Ok(mut timing) = TOOLTIP_TIMING.lock() {
            timing.hidden(Instant::now());
        }
    }
}

pub fn tooltip(
    text: impl Into<SharedString>,
    shortcut: Option<SharedString>,
    cx: &mut App,
) -> AnyView {
    let text = text.into();
    let wait = tooltip_wait();
    cx.new(move |cx| {
        if !wait.is_zero() {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                this.update(cx, |tooltip: &mut Tooltip, cx| {
                    tooltip.ready = true;
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        Tooltip {
            text,
            shortcut,
            ready: wait.is_zero(),
            shown_at: None,
        }
    })
    .into()
}

// The tooltips a test build rendered, oldest first.
#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static SHOWN_TOOLTIPS: std::cell::RefCell<Vec<(SharedString, Option<SharedString>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The name and the key of every tooltip rendered since the last clear, for tests.
#[cfg(any(test, feature = "test-support"))]
pub fn shown_tooltips() -> Vec<(String, Option<String>)> {
    SHOWN_TOOLTIPS.with(|list| {
        list.borrow()
            .iter()
            .map(|(text, shortcut)| (text.to_string(), shortcut.as_ref().map(ToString::to_string)))
            .collect()
    })
}

/// Forgets the tooltips a test build rendered.
#[cfg(any(test, feature = "test-support"))]
pub fn clear_shown_tooltips() {
    SHOWN_TOOLTIPS.with(|list| list.borrow_mut().clear());
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.ready && self.shown_at.is_none() {
            let now = Instant::now();
            self.shown_at = Some(now);
            if let Ok(mut timing) = TOOLTIP_TIMING.lock() {
                timing.shown(now);
            }
        }
        #[cfg(any(test, feature = "test-support"))]
        if self.ready {
            SHOWN_TOOLTIPS.with(|list| {
                let mut list = list.borrow_mut();
                let shown = (self.text.clone(), self.shortcut.clone());
                if list.last() != Some(&shown) {
                    list.push(shown);
                }
            });
        }
        let theme = *cx.global::<Theme>();
        // The gap is on both sides, so the content keeps it whether GPUI puts the
        // tooltip under the pointer or above it near the bottom edge. While the wait
        // runs the frame stays empty, which keeps the tooltip where the pointer is.
        div()
            .when(self.ready, |this| {
                this.pt(px(TOOLTIP_GAP))
                    .pb(px(TOOLTIP_GAP))
                    .pl(px(SPACE_S))
                    .font_family(UI_FONT)
            })
            .children(self.ready.then(|| {
                popup_frame(&theme)
                    .flex()
                    .items_center()
                    .gap(px(SPACE_M))
                    .px(px(SPACE_M))
                    .py(px(SPACE_S))
                    .text_size(px(UI_SIZE))
                    .text_color(theme.text)
                    .child(self.text.clone())
                    .children(
                        self.shortcut
                            .clone()
                            .map(|shortcut| div().text_color(theme.text_muted).child(shortcut)),
                    )
            }))
    }
}
