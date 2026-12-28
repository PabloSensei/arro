//! The chat of an ACP session: the transcript, the question the agent waits on as buttons,
//! and the message box with `@` mentions.

use agent_core::{PermissionReply, PromptPart, ToolStatus};
use editor_view::{DocBlock, DocInline};
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;

use crate::agents::AgentsPanel;
use crate::composer::{Composer, Selection};
use crate::outline::OpenEditors;
use crate::transcript::Item;

impl AgentsPanel {
    /// The selection of the active editor, for `@selection`.
    fn editor_selection(&self, cx: &App) -> Option<Selection> {
        let workspace = self.workspace.upgrade()?;
        let path = workspace.read(cx).active_path()?.to_path_buf();
        let (first, last, text) = OpenEditors::selection(&path, cx)?;
        Some((path, (first as u32, last as u32), text))
    }

    fn candidates(&self, cx: &App) -> Vec<String> {
        let files = self.files.read(cx).clone();
        self.composer.candidates(&self.root, files.as_slice())
    }

    /// Sends the message box. A message typed while the agent works waits in the queue.
    pub(crate) fn send(&mut self, cx: &mut Context<Self>) {
        let text = self.composer.text.trim().to_string();
        if text.is_empty() {
            return;
        }
        let selection = self
            .composer
            .kept_selection()
            .or_else(|| self.editor_selection(cx));
        let parts = Composer::parts(&text, &self.root, selection);
        if self.deliver(&parts, cx) {
            self.composer.remember(&text);
            self.composer.take();
        }
    }

    /// Sends a message that is complete already, such as the problem of Fix with AI. The
    /// draft in the message box and its selection stay for the user.
    pub(crate) fn send_finished(&mut self, message: &str, cx: &mut Context<Self>) {
        let text = message.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.deliver(&Composer::parts(&text, &self.root, None), cx);
    }

    /// Gives the parts to the session of the chat; false when it did not take them.
    fn deliver(&mut self, parts: &[PromptPart], cx: &mut Context<Self>) -> bool {
        let Some(entry) = self.active_entry_mut() else {
            return false;
        };
        if entry.is_restored() {
            self.error = Some("This session has ended. Start a New Session to continue.".into());
            cx.notify();
            return false;
        }
        match entry.session.prompt_parts(parts) {
            Ok(()) => {
                entry.sent += 1;
                cx.notify();
                true
            }
            Err(error) => {
                self.error = Some(format!("The message is not sent: {error}").into());
                cx.notify();
                false
            }
        }
    }

    pub(crate) fn answer(&mut self, reply: PermissionReply, cx: &mut Context<Self>) {
        let Some(entry) = self.active_entry_mut() else {
            return;
        };
        if entry.is_restored() {
            return;
        }
        let Some(id) = entry.transcript.pending_permission().map(str::to_string) else {
            return;
        };
        let answered = match entry.session.respond(&id, reply) {
            Ok(()) => {
                entry.transcript.answer(&id, reply);
                true
            }
            Err(error) => {
                self.error = Some(format!("The answer is not sent: {error}").into());
                false
            }
        };
        if answered {
            self.save_sessions(cx);
        }
        cx.notify();
    }

    pub(crate) fn stop(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.active_entry_mut() else {
            return;
        };
        if entry.is_restored() {
            return;
        }
        let mut stopped = false;
        match entry.session.cancel() {
            // The question of a stopped turn will never be answered: the buttons go away,
            // so that their answer cannot reach a later question of the session.
            Ok(()) => {
                entry.transcript.clear_pending();
                stopped = true;
            }
            Err(error) => self.error = Some(format!("The turn is not stopped: {error}").into()),
        }
        if stopped {
            self.save_sessions(cx);
        }
        cx.notify();
    }

    /// Keys of the message box; false leaves the key to the window.
    pub(crate) fn compose_key(
        &mut self,
        keystroke: &Keystroke,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.active_entry().is_some_and(|entry| entry.is_restored()) {
            return false;
        }
        let modifiers = keystroke.modifiers;
        let candidates = self.candidates(cx);
        let control = modifiers.control || modifiers.platform;
        match keystroke.key.as_str() {
            "enter" if modifiers.shift => self.composer.insert("\n"),
            "enter" | "tab" if !candidates.is_empty() => {
                let chosen = self.composer.chosen.min(candidates.len() - 1);
                self.composer.complete(&candidates[chosen]);
            }
            "enter" => self.send(cx),
            "up" if !candidates.is_empty() => self.composer.move_choice(-1, candidates.len()),
            "down" if !candidates.is_empty() => self.composer.move_choice(1, candidates.len()),
            "up" if !control && !modifiers.alt => {
                self.composer.history_previous();
            }
            "down" if !control && !modifiers.alt => {
                self.composer.history_next();
            }
            "escape"
                if self
                    .active_entry()
                    .is_some_and(|entry| entry.transcript.running) =>
            {
                self.stop(cx)
            }
            "backspace" => self.composer.backspace(),
            "v" if control => {
                let text = cx.read_from_clipboard().and_then(|item| item.text());
                match text {
                    Some(text) => self.composer.insert(&text.replace("\r\n", "\n")),
                    None => return false,
                }
            }
            _ if control || modifiers.alt => return false,
            _ => match &keystroke.key_char {
                Some(text) if !text.is_empty() => self.composer.insert(text),
                _ => return false,
            },
        }
        cx.notify();
        true
    }

    fn tool_row(&self, item: &Item, index: usize, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let Item::Tool {
            id,
            title,
            input,
            status,
            output,
        } = item
        else {
            return div();
        };
        let (mark, color) = match status {
            ToolStatus::Pending => ("…", theme.text_secondary),
            ToolStatus::Running => ("●", theme.accent),
            ToolStatus::Done => ("✓", theme.accent),
            ToolStatus::Failed => ("✕", theme.close_hover),
        };
        let open = self.expanded.contains(id);
        let key = id.clone();
        let has_output = output.as_deref().is_some_and(|text| !text.is_empty());
        let copy_text = if has_output {
            output.clone().unwrap_or_default()
        } else {
            input.clone()
        };
        let note = if has_output {
            "The tool output is on the clipboard"
        } else {
            "The tool input is on the clipboard"
        };
        let copy = text_button(("chat-tool-copy", index), "Copy", theme)
            .flex_none()
            .debug_selector(move || format!("chat-tool-copy-{index}"))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.copy_to_clipboard(copy_text.clone(), note, cx)
            }));
        let header = div()
            .id(("chat-tool", index))
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .h(px(ROW_HEIGHT))
            .px(px(SPACE_S))
            .rounded(px(CONTROL_RADIUS))
            .hover({
                let hover = theme.hover;
                move |style| style.bg(hover)
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.expanded.remove(&key) {
                    this.expanded.insert(key.clone());
                }
                cx.notify();
            }))
            .child(div().text_color(color).child(mark))
            .child(div().flex_none().child(title.clone()))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_color(theme.text_secondary)
                    .child(input.clone()),
            )
            .child(copy);
        let details = open.then(|| {
            let shown = output.clone().unwrap_or_default();
            div()
                .ml(px(20.))
                .p(px(SPACE_S))
                .rounded(px(CONTROL_RADIUS))
                .bg(theme.editor_bg)
                .font_family(MONO_FONT)
                .text_color(theme.text_secondary)
                .child(format!("{input}\n{shown}"))
        });
        div().flex().flex_col().child(header).children(details)
    }

    fn permission_card(&self, item: &Item, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let Item::Permission {
            tool,
            description,
            answer,
            ..
        } = item
        else {
            return div();
        };
        let card = div()
            .flex()
            .flex_col()
            .gap(px(SPACE_S))
            .p(px(8.))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(theme.warning_mark)
            .child(format!("{tool} asks for permission"))
            .child(
                div()
                    .text_color(theme.text_secondary)
                    .child(description.clone()),
            );
        if let Some(answer) = answer {
            let answer = match answer {
                PermissionReply::Deny => "Denied",
                PermissionReply::AllowAlways => "Allowed always",
                _ => "Allowed once",
            };
            return card.child(div().text_color(theme.text_secondary).child(answer));
        }
        if self.active_entry().is_some_and(|entry| entry.is_restored()) {
            return card.child(div().text_color(theme.text_secondary).child("Not answered"));
        }
        let choice = |id: &'static str, label: &'static str, reply, cx: &mut Context<Self>| {
            text_button(id, label, theme)
                .on_click(cx.listener(move |this, _, _, cx| this.answer(reply, cx)))
        };
        card.child(
            div()
                .flex()
                .gap(px(SPACE_S))
                .child(choice(
                    "allow-once",
                    "Allow once",
                    PermissionReply::AllowOnce,
                    cx,
                ))
                .child(choice(
                    "allow-always",
                    "Allow always",
                    PermissionReply::AllowAlways,
                    cx,
                ))
                .child(choice("deny", "Deny", PermissionReply::Deny, cx)),
        )
    }

    /// Copies `text` to the clipboard and shows the short notification of the window.
    fn copy_to_clipboard(&mut self, text: String, note: &'static str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.workspace
            .update(cx, |workspace, cx| {
                workspace.notify_user("Copied", note, cx)
            })
            .ok();
    }

    /// A link of an agent reply: a web address opens in the browser, a file goes the way
    /// Go to Declaration goes, as the links of the documentation and its preview do.
    fn open_link(&mut self, url: String, window: &mut Window, cx: &mut App) {
        if url.is_empty() {
            return;
        }
        if url.starts_with("http://") || url.starts_with("https://") {
            let custom = cx
                .try_global::<editor_view::ExternalLinks>()
                .and_then(|links| links.0.clone());
            match custom {
                Some(open) => open(&url),
                None => {
                    ::platform::open_url(&url);
                }
            }
            return;
        }
        let (uri, line) = editor_view::split_line_fragment(&url);
        let Some(path) = editor_view::uri_path(&uri) else {
            return;
        };
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            crate::navigation::go_to(
                workspace,
                path,
                Some(editor_view::Spot::Line {
                    line: line as usize,
                    column: 0,
                }),
                true,
                window,
                cx,
            )
        });
    }

    /// An agent reply: its markdown blocks, with the button that copies the source text.
    fn agent_message(
        &self,
        text: &str,
        index: usize,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let blocks = crate::markdown::parse(text);
        let mut ids = MarkdownIds::default();
        let body = self.markdown_blocks(&blocks, index, &mut ids, theme, cx);
        let copy_text = text.to_string();
        let copy = text_button(("chat-copy", index), "Copy", theme)
            .debug_selector(move || format!("chat-copy-{index}"))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.copy_to_clipboard(copy_text.clone(), "The reply is on the clipboard", cx)
            }));
        div()
            .flex()
            .flex_col()
            .gap(px(SPACE_XS))
            .w_full()
            .min_w_0()
            .px(px(SPACE_S))
            .child(div().flex().justify_end().child(copy))
            .child(body)
    }

    fn markdown_blocks(
        &self,
        blocks: &[DocBlock],
        message: usize,
        ids: &mut MarkdownIds,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut column = div().flex().flex_col().gap(px(SPACE_S)).w_full().min_w_0();
        for block in blocks {
            column = column.child(self.markdown_block(block, message, ids, theme, cx));
        }
        column
    }

    fn markdown_block(
        &self,
        block: &DocBlock,
        message: usize,
        ids: &mut MarkdownIds,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        match block {
            DocBlock::Paragraph(inlines) => div().w_full().min_w_0().child(
                self.markdown_inlines(inlines, message, ids, theme, UI_SIZE, theme.text, false, cx),
            ),
            DocBlock::Heading { level, text } => {
                let heading = ids.heading;
                ids.heading += 1;
                let size = match *level {
                    1 => 20.,
                    2 => 17.,
                    _ => 15.,
                };
                div()
                    .w_full()
                    .min_w_0()
                    .debug_selector(move || format!("chat-{message}-heading-{heading}"))
                    .child(
                        self.markdown_inlines(
                            text, message, ids, theme, size, theme.text, true, cx,
                        ),
                    )
            }
            DocBlock::List {
                ordered,
                start,
                items,
                nested,
            } => {
                let list = ids.list;
                ids.list += 1;
                let mut column = div()
                    .flex()
                    .flex_col()
                    .gap(px(SPACE_XS))
                    .w_full()
                    .min_w_0()
                    .debug_selector(move || format!("chat-{message}-list-{list}"));
                for (item_index, item) in items.iter().enumerate() {
                    let bullet = if *ordered {
                        format!("{}.", *start as usize + item_index)
                    } else {
                        "•".to_string()
                    };
                    let mut content = div()
                        .flex()
                        .flex_col()
                        .gap(px(SPACE_XS))
                        .flex_1()
                        .min_w_0()
                        .child(self.markdown_inlines(
                            item, message, ids, theme, UI_SIZE, theme.text, false, cx,
                        ));
                    if let Some(blocks) = nested.get(item_index) {
                        for inner in blocks {
                            content =
                                content.child(self.markdown_block(inner, message, ids, theme, cx));
                        }
                    }
                    column = column.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_start()
                            .gap(px(SPACE_S))
                            .w_full()
                            .min_w_0()
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(theme.text_secondary)
                                    .child(bullet),
                            )
                            .child(content),
                    );
                }
                column
            }
            DocBlock::Code { language, text, .. } => {
                let code = ids.code;
                ids.code += 1;
                let mut header = div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(SPACE_S))
                    .w_full();
                if let Some(language) = language
                    .as_deref()
                    .map(str::trim)
                    .filter(|language| !language.is_empty())
                {
                    header = header.child(
                        div()
                            .font_family(MONO_FONT)
                            .text_size(px(TEXT_SMALL))
                            .text_color(theme.text_secondary)
                            .debug_selector(move || format!("chat-{message}-code-lang-{code}"))
                            .child(language.to_string()),
                    );
                }
                let copy_text = text.clone();
                let copy = text_button(format!("chat-code-copy-{message}-{code}"), "Copy", theme)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.copy_to_clipboard(
                            copy_text.clone(),
                            "The code block is on the clipboard",
                            cx,
                        )
                    }));
                header = header.child(copy);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(SPACE_XS))
                    .w_full()
                    .min_w_0()
                    .rounded(px(CONTROL_RADIUS))
                    .bg(theme.editor_bg)
                    .p(px(SPACE_M))
                    .debug_selector(move || format!("chat-{message}-code-{code}"))
                    .child(header)
                    .child(
                        div()
                            .font_family(MONO_FONT)
                            .text_size(px(UI_SIZE))
                            .text_color(theme.code)
                            .child(text.clone()),
                    )
            }
            other => div()
                .w_full()
                .min_w_0()
                .child(editor_view::display_documentation(
                    std::slice::from_ref(other),
                    None,
                )),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn markdown_inlines(
        &self,
        inlines: &[DocInline],
        message: usize,
        ids: &mut MarkdownIds,
        theme: &Theme,
        size: f32,
        color: Hsla,
        bold: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let base = InlineStyle {
            bold,
            italic: false,
            code: false,
            link: None,
        };
        let mut runs = Vec::new();
        for inline in inlines {
            flatten_inline(inline, &base, &mut runs);
        }
        let mut lines: Vec<Vec<AnyElement>> = vec![Vec::new()];
        for run in runs {
            for (line_index, line_text) in run.text.split('\n').enumerate() {
                if line_index > 0 {
                    lines.push(Vec::new());
                }
                for word in word_pieces(line_text) {
                    let word_id = ids.word;
                    ids.word += 1;
                    let mut cell = div()
                        .id(ElementId::Name(
                            format!("chat-{message}-word-{word_id}").into(),
                        ))
                        .flex_none()
                        .whitespace_nowrap()
                        .text_size(px(size))
                        .text_color(if run.style.code {
                            theme.code
                        } else if run.style.link.is_some() {
                            theme.link
                        } else {
                            color
                        })
                        .child(word);
                    if run.style.bold {
                        cell = cell.font_weight(FontWeight::SEMIBOLD);
                    }
                    if run.style.italic {
                        cell = cell.italic();
                    }
                    if run.style.code {
                        cell = cell.font_family(MONO_FONT).bg(theme.selection_muted);
                    }
                    if let Some(url) = &run.style.link {
                        let url = url.clone();
                        cell = cell.underline().cursor_pointer().on_click(cx.listener(
                            move |this, _, window, cx| this.open_link(url.clone(), window, cx),
                        ));
                    }
                    lines
                        .last_mut()
                        .expect("a line is open")
                        .push(cell.into_any_element());
                }
            }
        }
        let mut column = div().flex().flex_col().w_full().min_w_0();
        for line in lines {
            if line.is_empty() {
                continue;
            }
            column = column.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_start()
                    .w_full()
                    .children(line),
            );
        }
        column
    }

    fn chat_item(&self, item: &Item, index: usize, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let bubble = |text: &str, color: Hsla| {
            div()
                .p(px(8.))
                .rounded(px(CONTROL_RADIUS))
                .bg(color)
                .child(text.to_string())
        };
        match item {
            Item::User(text) => {
                let copy_text = text.clone();
                let copy = text_button(("chat-copy-user", index), "Copy", theme)
                    .debug_selector(move || format!("chat-copy-user-{index}"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.copy_to_clipboard(
                            copy_text.clone(),
                            "The message is on the clipboard",
                            cx,
                        )
                    }));
                div()
                    .flex()
                    .flex_col()
                    .gap(px(SPACE_XS))
                    .child(div().flex().justify_end().child(copy))
                    .child(bubble(text, theme.selection_inactive))
            }
            Item::Agent(text) => self.agent_message(text, index, theme, cx),
            Item::Tool { .. } => self.tool_row(item, index, theme, cx),
            Item::Permission { .. } => self.permission_card(item, theme, cx),
            Item::Notice(text) => div()
                .px(px(SPACE_S))
                .text_color(theme.text_secondary)
                .child(text.clone()),
            Item::Error(text) => div()
                .px(px(SPACE_S))
                .text_color(theme.close_hover)
                .child(text.clone()),
        }
    }

    fn composer_view(&self, focused: bool, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let candidates = self.candidates(cx);
        let mut list = div().flex().flex_col();
        for (index, name) in candidates.iter().enumerate() {
            let chosen = index == self.composer.chosen.min(candidates.len() - 1);
            let name = name.clone();
            let row = div()
                .id(("mention", index))
                .px(px(8.))
                .h(px(ROW_HEIGHT))
                .flex()
                .items_center()
                .rounded(px(CONTROL_RADIUS))
                .when(chosen, |this| this.bg(theme.selection))
                .on_click(cx.listener({
                    let name = name.clone();
                    move |this, _, _, cx| {
                        this.composer.complete(&name);
                        cx.notify();
                    }
                }))
                .child(format!("@{name}"));
            list = list.child(row);
        }
        let shown = if self.composer.text.is_empty() {
            div()
                .text_color(theme.text_disabled)
                .child("Ask the agent, @ to mention a file or the selection")
        } else {
            let caret = if focused { "▏" } else { "" };
            div().child(format!("{}{caret}", self.composer.text))
        };
        div()
            .debug_selector(|| "chat-composer".to_owned())
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(4.))
            .m(px(8.))
            .p(px(8.))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(if focused {
                theme.accent
            } else {
                theme.control_border
            })
            .child(list)
            .child(shown)
    }

    pub(crate) fn chat_view(
        &self,
        focused: bool,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(entry) = self.active_entry() else {
            return div();
        };
        let items: Vec<Item> = entry.transcript.items.clone();
        let mut list = div().flex().flex_col().gap(px(SPACE_M)).p(px(SPACE_M));
        for (index, item) in items.iter().enumerate() {
            list = list.child(self.chat_item(item, index, theme, cx));
        }
        let list = scrollable("chat", &self.chat_scroll, list, theme, window, cx);
        let restored = entry.is_restored();
        let running = entry.transcript.running;
        let queued = entry.queued();
        let mut status = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .px(px(SPACE_M))
            .text_color(theme.text_secondary);
        if restored {
            status = status.child(
                div()
                    .debug_selector(|| "chat-ended".to_owned())
                    .child("This session has ended. Start a New Session to continue."),
            );
        } else if running {
            status = status.child("The agent is working").child(
                text_button("chat-stop", "Stop", theme)
                    .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
            );
        }
        if queued > 0 {
            status = status.child(format!("{queued} queued"));
        }
        let view = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(list)
            .child(status);
        if restored {
            view
        } else {
            view.child(self.composer_view(focused, theme, cx))
        }
    }
}

/// The numbering of the blocks of one reply, for their debug selectors.
#[derive(Default)]
struct MarkdownIds {
    heading: usize,
    list: usize,
    code: usize,
    word: usize,
}

#[derive(Clone, Default)]
struct InlineStyle {
    bold: bool,
    italic: bool,
    code: bool,
    link: Option<String>,
}

struct InlineRun {
    text: String,
    style: InlineStyle,
}

/// Flattens nested inline markup into runs with the style of each.
fn flatten_inline(inline: &DocInline, style: &InlineStyle, out: &mut Vec<InlineRun>) {
    match inline {
        DocInline::Text(text) => out.push(InlineRun {
            text: text.clone(),
            style: style.clone(),
        }),
        DocInline::Code(text) => out.push(InlineRun {
            text: text.clone(),
            style: InlineStyle {
                code: true,
                ..style.clone()
            },
        }),
        DocInline::Strong(children) => {
            let bold = InlineStyle {
                bold: true,
                ..style.clone()
            };
            for child in children {
                flatten_inline(child, &bold, out);
            }
        }
        DocInline::Emphasis(children) => {
            let italic = InlineStyle {
                italic: true,
                ..style.clone()
            };
            for child in children {
                flatten_inline(child, &italic, out);
            }
        }
        DocInline::Link { text, url } => {
            let link = InlineStyle {
                link: Some(url.clone()),
                ..style.clone()
            };
            for child in text {
                flatten_inline(child, &link, out);
            }
        }
        DocInline::Image(image) => out.push(InlineRun {
            text: if image.alt.is_empty() {
                image.url.clone()
            } else {
                image.alt.clone()
            },
            style: style.clone(),
        }),
    }
}

/// Splits a run into words with their spaces, so that a wrapping row breaks between
/// words rather than between the runs of the markdown.
fn word_pieces(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut word = String::new();
    for character in text.chars() {
        if character.is_whitespace() {
            if word.is_empty() {
                match out.last_mut() {
                    Some(last) if !last.ends_with(' ') => last.push(' '),
                    Some(_) => {}
                    None => out.push(" ".to_owned()),
                }
            } else {
                word.push(' ');
                out.push(std::mem::take(&mut word));
            }
        } else {
            word.push(character);
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

/// A small bordered button with a label.
pub(crate) fn text_button(
    id: impl Into<ElementId>,
    label: &'static str,
    theme: &Theme,
) -> Stateful<Div> {
    let (hover, pressed) = (theme.hover, theme.pressed);
    div()
        .id(id)
        .flex()
        .items_center()
        .h(px(24.))
        .px(px(SPACE_M))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(theme.control_border)
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .child(label)
}
