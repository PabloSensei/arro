//! The dialog that asks for the password of a source of the Database window. The password is
//! drawn as dots. A source that connects with it keeps it for the session, and the Remember
//! box puts it into the store of the system as well.

use database::SourceId;
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::Workspace;

use crate::database_panel::DatabasePanel;

const WIDTH: f32 = 360.;

/// The dialog over the window: the password of one source.
pub(crate) struct PasswordDialog {
    panel: WeakEntity<DatabasePanel>,
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    source: SourceId,
    name: SharedString,
    /// The text typed so far; it is drawn as dots and never as text.
    typed: String,
    remember: bool,
    /// Whether the store of the system can keep the password.
    remember_allowed: bool,
    /// The focus the window had when the dialog opened: the tree that asked for the password.
    return_focus: Option<FocusHandle>,
}

impl PasswordDialog {
    /// Shows the dialog over the window for the source `source`, which the panel connects once
    /// the dialog gives its password.
    pub(crate) fn show(
        panel: WeakEntity<DatabasePanel>,
        source: SourceId,
        name: String,
        remember_allowed: bool,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let weak = cx.weak_entity();
        let return_focus = window.focused(cx);
        let view = cx.new(|cx| Self {
            panel,
            workspace: weak,
            focus: cx.focus_handle(),
            source,
            name: name.into(),
            typed: String::new(),
            remember: false,
            remember_allowed,
            return_focus,
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    /// Closes the dialog, and gives the focus back to the tree it was asked from: the workspace
    /// would give it to the editor.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.dismiss(window, cx))
            .ok();
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus, cx);
        }
    }

    /// OK: the panel connects the source with the typed password.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let password = std::mem::take(&mut self.typed);
        let remember = self.remember && self.remember_allowed;
        let source = self.source.clone();
        self.panel
            .update(cx, |panel, cx| {
                panel.password_answered(source, password, remember, cx)
            })
            .ok();
        self.close(window, cx);
    }

    /// Cancel and the close cross: what waited for the connection is dropped.
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let source = self.source.clone();
        self.panel
            .update(cx, |panel, cx| panel.password_cancelled(&source, cx))
            .ok();
        self.close(window, cx);
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "enter" => self.submit(window, cx),
            "escape" => self.cancel(window, cx),
            "backspace" => {
                self.typed.pop();
                cx.notify();
            }
            _ => {
                let modifiers = event.keystroke.modifiers;
                if modifiers.control || modifiers.platform {
                    return;
                }
                if let Some(text) = &event.keystroke.key_char {
                    self.typed.push_str(text);
                    cx.notify();
                }
            }
        }
    }
}

impl Render for PasswordDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let viewport = window.viewport_size();
        let width = px(WIDTH);
        let left = (viewport.width - width) / 2.;
        let top = viewport.height * 0.3;

        let dots = "•".repeat(self.typed.chars().count());
        let field = div()
            .id("database-password-field")
            .debug_selector(|| "database-password-field".to_owned())
            .flex()
            .items_center()
            .w_full()
            .h(px(CONTROL_HEIGHT))
            .px(px(SPACE_S))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(theme.accent)
            .text_color(theme.text)
            .child(dots.clone());
        // The tests read the dots the field draws, and never a clear text.
        #[cfg(test)]
        let field = field.child(bounds_probe("database-password-text", Some(dots.into())));
        let remember = if self.remember_allowed {
            checkbox_row(
                "database-password-remember",
                "Remember this password",
                self.remember,
                &theme,
            )
            .debug_selector(|| "database-password-remember".to_owned())
            .on_click(cx.listener(|this, _, _, cx| {
                this.remember = !this.remember;
                cx.notify();
            }))
            .into_any_element()
        } else {
            div()
                .text_color(theme.text_secondary)
                .child("The store of the system is not available: the password is kept for this session.")
                .into_any_element()
        };

        let mut buttons = DialogButtons::new();
        let cancel = dialog_button(
            "database-password-cancel",
            "database-password-cancel".to_owned(),
            "Cancel",
            false,
            true,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx)));
        let ok = dialog_button(
            "database-password-ok",
            "database-password-ok".to_owned(),
            "OK",
            true,
            true,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)));
        buttons = buttons.other(cancel).primary(ok);

        let shell = surface(&theme)
            .id("database-password")
            .debug_selector(|| "database-password".to_owned())
            .key_context("DatabasePassword")
            .track_focus(&self.focus)
            .text_size(px(UI_SIZE))
            .text_color(theme.text)
            .on_key_down(
                cx.listener(|this, event: &KeyDownEvent, window, cx| this.key(event, window, cx)),
            );
        let contents = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(px(DIALOG_PADDING))
            .gap(px(DIALOG_GAP))
            .child(field)
            .child(remember)
            .child(buttons.into_row());
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.cancel(window, cx));
        dialog_window(
            DialogSpec {
                key: "database-password",
                title: format!("Password for {}", self.name).into(),
                extra: None,
                place: DialogPlace {
                    left: f32::from(left),
                    top: f32::from(top),
                    width: f32::from(width),
                    height: None,
                },
                min: (300., 170.),
            },
            shell,
            window,
            cx,
            close,
            contents,
        )
    }
}
