use super::*;

impl ChatView {
    /// What an open tool card shows below its header: its input where it
    /// tells more than the header, then its output, each in a well that
    /// scrolls past [`WELL_MAX`].
    #[allow(clippy::too_many_arguments)]
    pub(in crate::chat::rows) fn tool_details(
        &mut self,
        key: &RowKey,
        name: &str,
        edit: &Edit,
        patch: Option<&Patch>,
        state: ToolState,
        pending: bool,
        live: Option<&str>,
        ix: usize,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (input, result) = (edit.input, edit.result);
        let mut out = Vec::new();
        let bare = || {
            div()
                .border_t_1()
                .border_color(style::border())
                .bg(style::well())
        };
        let well = || {
            bare()
                .pt(style::space::S8)
                .pb(style::space::S9)
                .pl(style::space::S10)
                .pr(style::space::S12)
        };
        // The header's name and argument are paragraphs 0 and 1; the
        // input's paragraphs follow, then the output's. Find searches them
        // as numbered here (`Self::tool_paragraphs`).
        let body = self.card_body(edit, name, patch, state, live);
        let input_well = match body.input {
            Some(InputWell::Patch(text)) => {
                let select = self.select_at(ix, 2);
                Some(well().child(pre(text, select).text_color(style::soft())))
            }
            Some(InputWell::Diff { rows }) => {
                let built = self.diff_rows(edit, Some(&self.select_at(ix, 2)), cx);
                debug_assert_eq!(built.len(), rows, "diff rows differ from find's count");
                Some(crate::chat::diff::well(built))
            }
            Some(InputWell::Command(command)) => {
                let select = self.select_at(ix, 2);
                Some(
                    well()
                        .flex()
                        // As tall as its text, not the well, which scrolls
                        // down it.
                        .items_start()
                        .gap(style::space::S6)
                        .when(!permission_denied(self.harness(), result), |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .ty(style::ty::CAPTION.code())
                                    .text_color(style::faint())
                                    .child("$"),
                            )
                        })
                        .child(
                            pre(command, select)
                                .flex_1()
                                .min_w_0()
                                .text_color(style::soft()),
                        ),
                )
            }
            Some(InputWell::Questions(questions)) => {
                let list = questions_list(&questions, &self.select_at(ix, 2));
                Some(well().child(list))
            }
            Some(InputWell::Fields(fields)) => {
                let list = fields_list(&fields, &self.select_at(ix, 2));
                Some(well().child(list))
            }
            Some(InputWell::Json(json)) => {
                let select = self.select_at(ix, 2);
                Some(well().child(pre(json, select).text_color(style::muted())))
            }
            None => None,
        };
        let next = body.output_at;
        if let Some(input_well) = input_well {
            let capped = self.capped(key, Well::Input, input_well, false, cx);
            // A list of the arguments copies as the JSON the tool got.
            if input.as_object().is_some_and(|fields| !fields.is_empty()) {
                let (id, json) = (edit.id.clone(), input_json(input));
                let input_group = group_name("tool-input", key);
                let copy = self.copy_button(
                    "copy-input",
                    &input_group,
                    CopyOf::Input(edit.id.clone()),
                    move |this, cx| this.copied(CopyOf::Input(id.clone()), json.clone(), cx),
                    cx,
                );
                out.push(
                    div()
                        .relative()
                        .group(input_group.clone())
                        .child(Hover::probe(input_group))
                        .child(capped)
                        .child(
                            copy.absolute()
                                .top(style::space::S10)
                                .right(style::space::S10),
                        )
                        .into_any_element(),
                );
            } else {
                out.push(capped);
            }
        }
        // A preview cut short is the start of the output; a whole one opens
        // at its end, as a terminal would show it.
        // A successful edit's diff is its result.
        let output = body.output.is_some();
        let full = result.and_then(|r| r.full.as_ref()).filter(|_| output);
        let read = full.and_then(|pos| self.outputs.get(edit.id, pos));
        let loading = matches!(read, Some(crate::chat::output::Output::Loading));
        let failed = matches!(read, Some(crate::chat::output::Output::Failed));
        let OutputText { text, partial } = body.output.unwrap_or(OutputText {
            text: String::new(),
            partial: false,
        });
        let note = |text: &'static str, color| {
            well()
                .ty(style::ty::CAPTION)
                .text_color(color)
                .child(text)
                .into_any_element()
        };
        match state {
            _ if !output => {}
            _ if !text.is_empty() => {
                let color = if state.tint_output_as_error(edit.tool) {
                    style::fail()
                } else {
                    style::muted()
                };
                let pre = pre(text, self.select_at(ix, next));
                let output = well().child(pre.text_color(color));
                let output = self.capped(key, Well::Output, output, !partial, cx);
                // Copies all of it, read first where the well shows a part.
                let (id, full) = (edit.id.clone(), full.cloned());
                let preview = result
                    .map(|r| r.preview.as_str())
                    .or(live)
                    .unwrap_or_default()
                    .to_owned();
                let output_group = group_name("tool-output", key);
                let copy = self.copy_button(
                    "copy-output",
                    &output_group,
                    CopyOf::Output(edit.id.clone()),
                    move |this, cx| this.copy_output(id.clone(), full.clone(), &preview, cx),
                    cx,
                );
                let larger = self.larger_button(key, edit.id, &output_group, cx);
                out.push(
                    div()
                        .relative()
                        .debug_selector(|| "tool-output".to_owned())
                        .group(output_group.clone())
                        .child(Hover::probe(output_group))
                        .child(output)
                        // Inset as far as the header's text is from the card's edge, on
                        // both sides of the corner.
                        .child(
                            div()
                                .absolute()
                                .top(style::space::S10)
                                .right(style::space::S10)
                                .flex()
                                .gap(style::space::S4)
                                .child(larger)
                                .child(copy),
                        )
                        .into_any_element(),
                );
            }
            ToolState::Interrupted => out.push(note(
                "No result: the run ended or was stopped first. The tool may have finished outside Chasm's view.",
                style::wait(),
            )),
            _ if patch.is_some() => {}
            // A call yet to run has no output to wait for.
            ToolState::Running if pending => {}
            ToolState::Running => out.push(note("No output yet.", style::faint())),
            ToolState::Done | ToolState::Failed => {
                out.push(note("No output.", style::faint()))
            }
        }
        if let Some(pos) = full.filter(|_| partial) {
            let ask = |label: &'static str| {
                let (id, pos) = (edit.id.clone(), pos.clone());
                div()
                    .id("load-output")
                    .px(style::r(7.))
                    .rounded(style::radius::R5)
                    .text_color(style::muted())
                    .cursor_pointer()
                    .tinted_to(style::text())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.load_output(id.clone(), pos.clone(), cx)
                    }))
                    .child(label)
            };
            let row = bare()
                .flex()
                .items_center()
                .gap(style::space::S5)
                .px(style::space::S10)
                .py(style::space::S5)
                .ty(style::ty::CAPTION)
                .text_color(style::faint());
            out.push(
                match (loading, failed) {
                    (true, _) => row.child("Loading the full output…"),
                    (_, true) => row
                        .child("Couldn't load the full output")
                        .child(ask("Try again")),
                    _ => row
                        .child("Later output not shown")
                        .child(ask("Show full output")),
                }
                .into_any_element(),
            );
        }
        out
    }

    /// The text an open tool card draws as selectable paragraphs, each
    /// numbered as its key in the row's first body, as [`Self::tool`] and
    /// [`Self::tool_details`] number them, with the well it is in; of an
    /// edit drawn as a diff, the diff's aren't. And whether the output is
    /// the start of one not read whole.
    pub(in crate::chat) fn tool_paragraphs(
        &mut self,
        name: &str,
        edit: &Edit,
        state: ToolState,
        live: Option<&str>,
        under_run: bool,
    ) -> (Vec<(usize, Option<Well>, String)>, bool) {
        let patch = match edit.tool {
            ToolKind::Other => Patch::parse(name, edit.input),
            _ => None,
        };
        let open = opens(edit.tool, state, edit.result);
        let header = self.card_header(edit, name, patch.as_ref(), state, under_run, open);
        let body = self.card_body(edit, name, patch.as_ref(), state, live);
        let partial = body.output.as_ref().is_some_and(|o| o.partial);
        (card_paragraphs(header, body).collect(), partial)
    }

    /// What a tool card's output well shows: the whole output once read,
    /// else its preview, or what a running call printed so far.
    pub(in crate::chat) fn output_text(
        &self,
        edit: &Edit,
        live: Option<&str>,
        patch: Option<&Patch>,
    ) -> OutputText {
        let result = edit.result;
        let full = result.and_then(|r| r.full.as_ref());
        let whole = match full.and_then(|pos| self.outputs.get(edit.id, pos)) {
            Some(crate::chat::output::Output::Loaded(text)) => Some(text),
            _ => None,
        };
        let shown = whole
            .or_else(|| result.map(|r| r.preview.as_str()))
            .or(live)
            .unwrap_or_default();
        let partial = full.is_some() && whole.is_none();
        let echo = !partial && patch.is_some_and(|p| p.echoes_paths(shown));
        OutputText {
            text: if echo {
                String::new()
            } else {
                shown.trim_end_matches('\n').to_owned()
            },
            partial,
        }
    }

    /// An edit's rows, highlighted in the well's code colours, their code
    /// paragraphs of `select`'s body from its key on.
    pub(in crate::chat) fn diff_rows(
        &mut self,
        edit: &Edit,
        select: Option<&Select>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let view = cx.entity_id();
        let colors = style::well_syntax_colors();
        let path = edit.input.get("file_path").and_then(|p| p.as_str());
        let open = self.line_opener(path.unwrap_or(""), cx);
        self.diffs.rows(edit, Some(&colors), view, select, open, cx)
    }
}

/// What a tool card's output well shows.
pub(in crate::chat) struct OutputText {
    pub text: String,
    /// It is the start of an output whose rest isn't read.
    pub partial: bool,
}
