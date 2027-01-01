//! A tool call's output in a view of its own, over the whole window: the
//! button beside an output well's Copy opens it. A command shows whole
//! above its output, which is read whole first where the card had only its
//! start, and drawn a line to a list row, so a long one costs what shows
//! of it. It opens on the lines the well was showing, at the end if the
//! well was at its end, and stays at the end of a running call's output as
//! that grows.
//!
//! Its text selects and copies as the transcript's does, lines never drawn
//! included. `find` opens a bar that searches its lines, ↵ and ⇧↵ stepping
//! through the matches. Esc closes the bar, then the view, as do its close
//! button and a press beside it, and focus goes back to where it was. The
//! chat under it takes no keys meanwhile.

use crate::chat::viewer::ImageHost as _;
use std::ops::Range;
use std::rc::Rc;

use chasm_editor::{Editor, EditorEvent};
use chasm_model::{ItemBody, ItemId, ItemStatus, ScopeId, SpoolPos, ToolKind};
use chasm_ui::bounce::leave_end;
use chasm_ui::fade::Hover;
use chasm_ui::selectable::{
    self, FoundRanges, Key, Pos, Scroller, Select, SelectableText, TextSelection,
};
use chasm_ui::tip::Beside as _;
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable, FollowMode, KeyBinding,
    ListAlignment, ListOffset, ListState, MouseButton, ScrollHandle, SharedString, Subscription,
    Window, actions, anchored, deferred, div, list, prelude::*, px,
};

use super::ChatView;
use super::diff::Edit;
use super::find::{self, FindInChat, FindNext, FindPrevious};
use super::model::RowKey;
use super::output::{CopyOf, Output};
use super::patch::Patch;
use super::rows::{self, ToolState, Well};
use crate::icons::{Icon, icon};
use crate::style;
use crate::style::Typed as _;

actions!(
    chat,
    [
        /// Closes the output view's find bar, or the view.
        CloseOutput,
        /// Shows the start of the viewed output.
        OutputTop,
        /// Shows the end of the viewed output.
        OutputBottom,
        /// Moves the viewed output up most of a screen.
        OutputPageUp,
        /// Moves the viewed output down most of a screen.
        OutputPageDown,
        /// Moves the viewed output up a few lines.
        OutputLineUp,
        /// Moves the viewed output down a few lines.
        OutputLineDown,
    ]
);

/// The view's key context.
const CONTEXT: &str = "ChatOutput";
/// Its output's, which the keys that move it are bound in: a field of the
/// view keeps its own.
const TEXT_CONTEXT: &str = "ChatOutputText";
/// Its find bar's.
const FIND_CONTEXT: &str = "ChatOutputFind";

/// Binds the view's keys, its find bar's over the editor's own: call
/// after [`chasm_editor::init`].
pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", CloseOutput, Some(CONTEXT))]);
    super::pasted_view::bind_keys(cx);
    chasm_ui::find_bar::bind_keys(cx, FIND_CONTEXT, FindNext, FindPrevious, CloseOutput);
    cx.bind_keys(scroll_keys(TEXT_CONTEXT));
}

/// The keys that move the lines of a view that [`scrolls`], in `context`.
pub(super) fn scroll_keys(context: &'static str) -> [KeyBinding; 8] {
    let text = Some(context);
    [
        KeyBinding::new("home", OutputTop, text),
        KeyBinding::new(chasm_editor::secondary!("up"), OutputTop, text),
        KeyBinding::new("end", OutputBottom, text),
        KeyBinding::new(chasm_editor::secondary!("down"), OutputBottom, text),
        KeyBinding::new("pageup", OutputPageUp, text),
        KeyBinding::new("pagedown", OutputPageDown, text),
        KeyBinding::new("up", OutputLineUp, text),
        KeyBinding::new("down", OutputLineDown, text),
    ]
}

/// The room the view leaves at the window's sides and below it, and above
/// it, clear of the title bar's controls.
const MARGIN: gpui::Rems = style::r(28.);
const MARGIN_TOP: gpui::Rems = style::r(44.);
/// The most lines of a command shown before it scrolls.
const COMMAND_LINES: f32 = 6.;
/// How many lines an arrow key moves the output.
const KEY_LINES: f32 = 3.;
/// The lines kept above a match scrolled to.
const FOUND_ABOVE: usize = 3;
/// The width of a digit of a line's number, as the changes panel's.
const DIGIT: f32 = 7.25;

/// Where the view shows its output first.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Start {
    /// At its end, staying there as it grows.
    End,
    /// With this line at the top.
    Line(usize),
}

/// The find bar of the view: what it looks for and where that is.
struct Find {
    editor: Entity<Editor>,
    query: String,
    /// Each match's line and range in it, in reading order.
    hits: Vec<(usize, Range<usize>)>,
    current: Option<usize>,
    _edits: Subscription,
}

impl Find {
    /// The count to show, and whether it says nothing matches.
    fn count(&self) -> Option<(String, bool)> {
        chasm_ui::find_bar::format_count(&self.query, self.current, self.hits.len())
    }
}

/// The call whose output is shown, and how.
pub(super) struct OutputView {
    scope: ScopeId,
    item: ItemId,
    /// The output its lines are of.
    text: String,
    /// Its lines, each a paragraph of `selection`.
    lines: Rc<[SharedString]>,
    list: ListState,
    selection: Entity<TextSelection>,
    /// Where to show the output once it has lines.
    start: Option<Start>,
    find: Option<Find>,
    command_scroll: ScrollHandle,
    focus: FocusHandle,
    /// What had focus when it opened.
    restore: Option<FocusHandle>,
    /// Closes the view when focus goes to something else in the window.
    _blur: Subscription,
    /// Closes it when the window comes back with focus taken from it.
    _back: Subscription,
}

impl OutputView {
    pub(super) fn refresh_found_colors(&self, cx: &mut App) {
        style::refresh_found_colors(&self.selection, cx);
    }
}

/// What the view shows of its call now.
struct Shown {
    tool: ToolKind,
    /// The call's name as its card's header has it.
    title: String,
    /// What it works on, on a line; nothing for a command, shown whole.
    arg: String,
    /// A command as its card shows it, and as it was run.
    command: Option<(String, String)>,
    state: ToolState,
    /// Its input still streams in.
    pending: bool,
    text: String,
    /// `text` is the start of an output not read whole, at `full`.
    partial: bool,
    full: Option<SpoolPos>,
    /// The card's own copy of the output: a finished call's preview, or
    /// what a running one printed last.
    preview: String,
    /// `text` is the end of what a running call printed, its start cut.
    live_cut: bool,
    exit_code: Option<i32>,
    at_ms: i64,
    /// Since when the command it left in the background has run, while it
    /// does.
    left_running: Option<i64>,
    ended_ms: Option<i64>,
}

/// The lines of `text`, without the carriage returns that end them.
pub(super) fn lines_of(text: &str) -> Vec<SharedString> {
    if text.is_empty() {
        return Vec::new();
    }
    text.split('\n')
        .map(|line| SharedString::new(line.strip_suffix('\r').unwrap_or(line)))
        .collect()
}

/// A finished call's status: how it ended if not well, how many lines it
/// printed where all of them are known, and how long it took.
fn status(
    state: ToolState,
    exit_code: Option<i32>,
    lines: Option<usize>,
    took: Option<String>,
) -> String {
    let outcome = match state {
        ToolState::Running | ToolState::Done => None,
        ToolState::Interrupted => Some("Interrupted".to_owned()),
        ToolState::Failed => Some(match exit_code {
            Some(code) if code != 0 => format!("Exit {code}"),
            _ => "Failed".to_owned(),
        }),
    };
    let lines = lines.map(|n| match n {
        0 => "No output".to_owned(),
        1 => "1 line".to_owned(),
        n => format!("{n} lines"),
    });
    [outcome, lines, took]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(rows::DOT)
}

/// The matches of `query` in `lines`, each with its line.
fn search(lines: &[SharedString], query: &str) -> Vec<(usize, Range<usize>)> {
    (lines.iter().enumerate())
        .flat_map(|(n, line)| {
            find::matches(line, query)
                .into_iter()
                .map(move |range| (n, range))
        })
        .collect()
}

impl ChatView {
    /// Something of the chat's is shown over the whole window, and has the
    /// keys and the wheel: nothing under it takes either.
    pub(super) fn overlaid(&self) -> bool {
        self.viewer.is_some() || self.output_view.is_some() || self.pasted_view.is_some()
    }

    /// The output view is open and has the keys: its text or its find
    /// field, which have them before the frame that first draws them
    /// too, or anything else in it.
    pub(super) fn output_focused(&self, window: &Window, cx: &App) -> bool {
        (self.output_view.as_ref()).is_some_and(|view| {
            view.selection.focus_handle(cx).is_focused(window)
                || (view.find.as_ref())
                    .is_some_and(|find| find.editor.focus_handle(cx).is_focused(window))
                || view.focus.contains_focused(window, cx)
        })
    }

    /// Shows the output of call `item`, whose card is at `key`, over the
    /// window: on the lines its well shows, at the end if the well is at
    /// its end or the call still runs.
    pub(super) fn open_output(
        &mut self,
        key: &RowKey,
        item: ItemId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (RowKey::Item(scope, _)
        | RowKey::Run(scope, _)
        | RowKey::Explored(scope, _)
        | RowKey::Live(scope, _)) = key
        else {
            return;
        };
        self.dismiss_viewer(window, cx);
        self.dismiss_output(window, cx);
        self.dismiss_pasted(window, cx);
        let line = style::ty::CAPTION.code().line.to_pixels(window.rem_size());
        let start = match self.wells.get(&(key.clone(), Well::Output)) {
            Some(well) => {
                let (at, max) = (-well.offset().y, well.max_offset().y);
                if max > px(0.) && at >= max - px(1.) {
                    Start::End
                } else {
                    // As near as wrapped lines above it let the well tell.
                    Start::Line((at / line).floor().max(0.) as usize)
                }
            }
            None => Start::Line(0),
        };
        let restore = window.focused(cx);
        let focus = cx.focus_handle();
        let list = ListState::new(0, ListAlignment::Top, px(400.));
        let selection = cx.new(TextSelection::new);
        selection.update(cx, |s, _| {
            s.set_scroller(Some(Scroller::List(list.clone())));
            let (found, current) = chasm_ui::find_bar::found_colors();
            s.set_found_colors(found, current);
        });
        // The keys that copy and select all work from the start.
        window.focus(&selection.focus_handle(cx), cx);
        // Whatever took focus is in front now, and keeps it.
        let blur = cx.on_focus_out(&focus, window, |this, _, window, cx| {
            // Another application coming to the front takes nothing here;
            // what moved focus meanwhile is settled on the way back.
            if !window.is_window_active() {
                return;
            }
            this.yield_output(window, cx);
            // Told before the frame is over, when a notification asks for
            // no other.
            cx.defer_in(window, |_, _, cx| cx.notify());
        });
        // Focus taken while the window was in the background would leave
        // the view on screen with the keys going to what is under it.
        let back = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active()
                && this.output_view.is_some()
                && !this.output_focused(window, cx)
            {
                this.yield_output(window, cx);
            }
        });
        self.output_view = Some(OutputView {
            scope: scope.clone(),
            item,
            text: String::new(),
            lines: Rc::from([]),
            list,
            selection,
            start: Some(start),
            find: None,
            command_scroll: ScrollHandle::new(),
            focus,
            restore,
            _blur: blur,
            _back: back,
        });
        cx.notify();
    }

    /// Closes the output view and gives focus back to where it was.
    pub(super) fn dismiss_output(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.output_view.take() {
            if let Some(restore) = view.restore {
                window.focus(&restore, cx);
            }
            cx.notify();
        }
    }

    /// Closes the view, leaving focus where something else put it.
    fn yield_output(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = &mut self.output_view {
            view.restore = None;
        }
        self.dismiss_output(window, cx);
    }

    /// Esc closes the find bar if it is open, else the view.
    fn close_output(&mut self, _: &CloseOutput, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = &mut self.output_view else {
            return;
        };
        if view.find.take().is_none() {
            return self.dismiss_output(window, cx);
        }
        window.focus(&view.selection.focus_handle(cx), cx);
        self.publish_output_found(false, cx);
        cx.notify();
    }

    /// What the view's call shows now; `None` once the call is gone.
    fn output_shown(&self, cx: &App) -> Option<Shown> {
        let view = self.output_view.as_ref()?;
        let row = (self.view(self.hub.read(cx), &view.scope)?.get(&view.item))?.clone();
        let item = &row.item;
        let ItemBody::ToolCall {
            tool,
            name,
            input,
            result,
            live_tail,
            ended_ms,
        } = &item.body
        else {
            return None;
        };
        let dirs = self.dirs();
        // A call still running when its subagent ended was cut off with it.
        let cut = !matches!(view.scope, ScopeId::Main {}) && self.agent_ended();
        let state = match rows::tool_state(item.status, result.as_ref()) {
            ToolState::Running if cut => ToolState::Interrupted,
            state => state,
        };
        let patch = Patch::of(&item.body);
        let edit = Edit {
            id: &item.id,
            rev: row.rev,
            cumulative: None,
            tool: *tool,
            input,
            result: result.as_ref(),
        };
        let live = live_tail.as_deref().filter(|_| state == ToolState::Running);
        let rows::OutputText { text, partial } = self.output_text(&edit, live, patch.as_ref());
        let command = (*tool == ToolKind::Bash)
            .then(|| input.get("command").and_then(|c| c.as_str()))
            .flatten()
            .filter(|c| !c.trim().is_empty())
            .map(|run| {
                let shown = crate::paths::tilde_in(&rows::shown_command(run, &dirs));
                (shown, run.to_owned())
            });
        Some(Shown {
            tool: *tool,
            title: match &patch {
                Some(patch) => patch.summary(state),
                None => rows::tool_call_title(*tool, name),
            },
            arg: match (&patch, &command) {
                (None, None) => rows::tool_arg(*tool, input, &dirs),
                _ => String::new(),
            },
            command,
            state,
            pending: state == ToolState::Running && item.status == ItemStatus::Streaming,
            text,
            partial,
            full: result.as_ref().and_then(|r| r.full.clone()),
            preview: (result.as_ref().map(|r| r.preview.as_str()))
                .or(live)
                .unwrap_or_default()
                .to_owned(),
            // A tail cut to its limit starts on a character's boundary,
            // at most three bytes short of it.
            live_cut: result.is_none()
                && live.is_some_and(|tail| tail.len() + 4 > chasm_model::TAIL_MAX),
            exit_code: result.as_ref().and_then(|r| r.exit_code),
            at_ms: item.at_ms,
            left_running: self.left_running_since(item, cx),
            ended_ms: *ended_ms,
        })
    }

    /// Brings the view's lines up to what its call shows now, reading the
    /// whole output where the call's row has only its start.
    fn sync_output(&mut self, shown: &Shown, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = &mut self.output_view else {
            return;
        };
        if let Some(full) = shown.full.as_ref().filter(|_| shown.partial)
            && self.outputs.get(&view.item, full).is_none()
        {
            // Asking chasmd takes the hub, which a frame being drawn may hold.
            let (item, full) = (view.item.clone(), full.clone());
            cx.defer_in(window, move |this, _, cx| {
                if this.output_view.as_ref().is_some_and(|v| v.item == item) {
                    this.load_output(item, full, cx);
                }
            });
        }
        if view.text != shown.text {
            let lines = lines_of(&shown.text);
            let (old, new) = (view.lines.len(), lines.len());
            // More of a running call's output leaves the lines before its
            // last as they were; anything else is another text.
            let grew = old > 0 && shown.text.starts_with(&view.text);
            if grew {
                view.list.splice(old - 1..old, new + 1 - old);
            } else {
                let following = view.list.is_following_tail();
                let top = view.list.logical_scroll_top();
                let line = style::ty::CAPTION.code().line.to_pixels(window.rem_size());
                view.list.reset_with_uniform_height(new, line);
                if following {
                    view.list.set_follow_mode(FollowMode::Tail);
                } else if view.start.is_none() {
                    view.list.scroll_to(top);
                }
            }
            view.selection.update(cx, |s, cx| {
                // Its ends are places in the lines that were.
                if !grew {
                    s.clear(cx);
                }
                s.set_paragraphs(0, lines.iter().cloned());
            });
            view.text = shown.text.clone();
            view.lines = lines.into();
            if let Some(find) = &mut view.find {
                find.hits = search(&view.lines, &find.query);
                find.current = (find.current)
                    .filter(|_| !find.hits.is_empty())
                    .map(|at| at.min(find.hits.len() - 1));
            }
            self.publish_output_found(false, cx);
        }
        let Some(view) = &mut self.output_view else {
            return;
        };
        if !view.lines.is_empty()
            && let Some(start) = view.start.take()
        {
            match start {
                // A running call's output is followed wherever its well was.
                _ if shown.state == ToolState::Running => {
                    view.list.set_follow_mode(FollowMode::Tail)
                }
                Start::End => view.list.set_follow_mode(FollowMode::Tail),
                Start::Line(n) => view.list.scroll_to(ListOffset {
                    item_ix: n.min(view.lines.len() - 1),
                    offset_in_item: px(0.),
                }),
            }
        }
    }

    /// Opens the view's find bar, or selects its query if open.
    fn open_output_find(&mut self, _: &FindInChat, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = &mut self.output_view else {
            return;
        };
        let find = view.find.get_or_insert_with(|| {
            let editor = cx.new(|cx| chasm_ui::theme::editor("", |_| find::query_style(), cx));
            let edits = cx.subscribe(&editor, |this: &mut ChatView, _, event, cx| {
                if matches!(event, EditorEvent::Edited) {
                    this.output_find_edited(cx);
                }
            });
            Find {
                editor,
                query: String::new(),
                hits: Vec::new(),
                current: None,
                _edits: edits,
            }
        });
        let editor = find.editor.clone();
        let len = editor.read(cx).text().len();
        editor.update(cx, |e, cx| e.select_range(0..len, cx));
        window.focus(&editor.focus_handle(cx), cx);
        cx.notify();
    }

    /// Searches for the query as typed, going to its first match from the
    /// line at the top of the view on.
    fn output_find_edited(&mut self, cx: &mut Context<Self>) {
        let Some(view) = &mut self.output_view else {
            return;
        };
        let Some(find) = &mut view.find else { return };
        let query = find.editor.read(cx).text().to_owned();
        if query == find.query {
            return;
        }
        find.hits = search(&view.lines, &query);
        find.query = query;
        let top = view.list.logical_scroll_top().item_ix;
        find.current = (!find.hits.is_empty())
            .then(|| (find.hits.iter().position(|(line, _)| *line >= top)).unwrap_or(0));
        self.publish_output_found(true, cx);
    }

    /// Moves to the next match down the output, or up, wrapping.
    fn step_output_find(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(find) = self.output_view.as_mut().and_then(|v| v.find.as_mut()) else {
            return;
        };
        let n = find.hits.len();
        if n == 0 {
            return;
        }
        find.current = Some(match (find.current, down) {
            (None, _) => 0,
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
        });
        self.publish_output_found(true, cx);
    }

    /// Tints the matches in the view's lines, and scrolls to the one the
    /// search is at if `reveal` and it isn't in view.
    fn publish_output_found(&mut self, reveal: bool, cx: &mut Context<Self>) {
        let Some(view) = &self.output_view else {
            return;
        };
        let (hits, current) = match &view.find {
            Some(find) => (find.hits.as_slice(), find.current),
            None => (&[][..], None),
        };
        let mut found: Vec<(Key, Vec<Range<usize>>)> = Vec::new();
        for (line, range) in hits {
            match found.last_mut() {
                Some(((_, last), ranges)) if last == line => ranges.push(range.clone()),
                _ => found.push(((0, *line), vec![range.clone()])),
            }
        }
        let found: Vec<(Key, FoundRanges)> = (found.into_iter())
            .map(|(key, ranges)| (key, ranges.into()))
            .collect();
        let at = current.and_then(|i| hits.get(i)).map(|(line, range)| Pos {
            key: (0, *line),
            offset: range.start,
        });
        view.selection
            .update(cx, |s, cx| s.set_found(found.into(), at, false, cx));
        if let Some(at) = at.filter(|_| reveal) {
            let line = at.key.1;
            let viewport = view.list.viewport_bounds();
            let shown = view.list.bounds_for_item(line).is_some_and(|row| {
                row.top() >= viewport.top() && row.bottom() <= viewport.bottom()
            });
            if !shown {
                view.list.scroll_to(ListOffset {
                    item_ix: line.saturating_sub(FOUND_ABOVE),
                    offset_in_item: px(0.),
                });
            }
        }
        cx.notify();
    }

    /// The open output view, over the window, brought up to date with its
    /// call first; a call that is gone closes it.
    pub(super) fn render_output(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.output_view.as_ref()?;
        let Some(shown) = self.output_shown(cx) else {
            self.yield_output(window, cx);
            return None;
        };
        self.sync_output(&shown, window, cx);
        let item = self.output_view.as_ref()?.item.clone();
        let running = shown.state == ToolState::Running;

        // Its status glyph, as the card's.
        let outcome = shown.state.outcome();
        let slot =
            (running || outcome.is_some()).then(|| self.glyph_slot(&item, running, outcome, cx));
        let view = self.output_view.as_ref()?;
        let state = match (shown.full.as_ref()).and_then(|full| self.outputs.get(&item, full)) {
            _ if !shown.partial => None,
            Some(Output::Failed) => Some(false),
            _ => Some(true),
        };
        let took = (shown.ended_ms).map(|end| rows::whole_secs(end - shown.at_ms));
        let lines = (!shown.partial).then_some(view.lines.len());
        let status = match shown.state {
            ToolState::Running if shown.pending => div()
                .text_color(style::faint())
                .child("Preparing")
                .into_any_element(),
            ToolState::Running => {
                rows::running_for(format!("output-time-{item}"), self.as_of, shown.at_ms)
                    .into_any_element()
            }
            ToolState::Done if let Some(since) = shown.left_running => {
                rows::running_for(format!("output-time-{item}"), self.as_of, since)
                    .into_any_element()
            }
            state => div()
                .text_color(style::faint())
                .child(status(state, shown.exit_code, lines, took))
                .into_any_element(),
        };

        let button = head_button;
        let copy_output = {
            let (id, full, preview) = (item.clone(), shown.full.clone(), shown.preview.clone());
            self.copy_control(
                "output-copy",
                "Copy output",
                CopyOf::Output(item.clone()),
                move |this, cx| this.copy_output(id.clone(), full.clone(), &preview, cx),
                cx,
            )
            .bg(gpui::transparent_black())
        };
        let copy_command = shown.command.as_ref().map(|(_, run)| {
            let (id, run) = (item.clone(), run.clone());
            self.copy_control(
                "output-copy-command",
                "Copy",
                CopyOf::Command(item.clone()),
                move |this, cx| this.copied(CopyOf::Command(id.clone()), run.clone(), cx),
                cx,
            )
        });
        let view = self.output_view.as_ref()?;
        let head = head()
            .children(slot)
            .child(rows::tool_name_box().child(SharedString::from(shown.title.clone())))
            .child(rows::summary_of(shown.arg.clone()))
            .child(
                div()
                    .flex_none()
                    .debug_selector(|| "output-status".to_owned())
                    .child(status)
                    .beside(style::ty::CAPTION, style::ty::LABEL),
            )
            .child(copy_output)
            .child(head_rule())
            .child(
                button("output-find", "Find in the output")
                    .child(icon(Icon::Search, style::icon::I12).text_color(style::muted()))
                    .tooltip_beside(|_, cx| {
                        crate::tooltip::command("Find in the output", crate::prefix::Cmd::Find, cx)
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.open_output_find(&FindInChat, window, cx)
                    })),
            )
            .child(
                button("output-close", "Close")
                    .child(icon(Icon::X, style::icon::I11).text_color(style::muted()))
                    .tooltip_beside(|_, cx| crate::tooltip::keyed("Close", Some("esc"), cx))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.dismiss_output(window, cx)
                    }))
                    .children(crate::control::maybe_target(|| "output-close")),
            );

        let code = style::ty::CAPTION.code();
        let command = shown.command.as_ref().map(|(command, _)| {
            div()
                .flex_none()
                .flex()
                .items_start()
                .gap(style::space::S6)
                .pt(style::space::S8)
                .pb(style::space::S9)
                .pl(style::space::S12)
                .pr(style::space::S8)
                .bg(style::well())
                .border_b_1()
                .border_color(style::border())
                .child(
                    div()
                        .flex_none()
                        .ty(code)
                        .text_color(style::faint())
                        .child("$"),
                )
                .child(
                    div()
                        .id("output-command")
                        .debug_selector(|| "output-command".to_owned())
                        .flex_1()
                        .min_w_0()
                        .max_h(gpui::Rems(code.line.0 * COMMAND_LINES))
                        .overflow_y_scroll()
                        .track_scroll(&view.command_scroll)
                        .ty(code)
                        .text_color(style::soft())
                        .child(SelectableText::new("output-command-text", command.clone())),
                )
                .children(copy_command)
        });

        // A whole output's lines are numbered. A read's carry the file's
        // own numbers, and a running call's are only its latest.
        let numbered = !running && shown.tool != ToolKind::Read;
        let color = if shown.state.tint_output_as_error(shown.tool) {
            style::fail()
        } else {
            style::soft()
        };
        // The text's area holds the view's focus, lines or none.
        let body = if view.lines.is_empty() {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .ty(style::ty::LABEL)
                .text_color(style::faint())
                .child(if running {
                    "No output yet."
                } else {
                    "No output."
                })
                .into_any_element()
        } else {
            list(
                view.list.clone(),
                cx.processor(move |this, ix: usize, _, _| match &this.output_view {
                    Some(view) => line(&view.lines, &view.selection, ix, numbered, color),
                    None => div().into_any_element(),
                }),
            )
            .size_full()
            .py(style::space::S8)
            .into_any_element()
        };
        let list = view.list.clone();
        let body = selectable::area(&view.selection, cx)
            .size_full()
            .on_scroll(move |event, window, _| leave_end(&list, event, window))
            .child(body);
        let find_bar = view.find.as_ref().map(|find| {
            let focused = find.editor.focus_handle(cx).contains_focused(window, cx);
            let bar = chasm_ui::find_bar::compose(chasm_ui::find_bar::FindBar {
                id: "output-find-bar",
                context: FIND_CONTEXT,
                focused,
                editor: find.editor.clone().into_any_element(),
                count: find.count().map(|(label, none)| (label.into(), none)),
                count_selector: Some("output-find-count"),
                toggles: Vec::new(),
                previous_id: "output-find-previous",
                previous_tooltip: Box::new(|_, cx| {
                    crate::tooltip::command("Previous match", crate::prefix::Cmd::FindPrev, cx)
                }),
                on_previous: Box::new(
                    cx.listener(|this, _: &ClickEvent, _, cx| this.step_output_find(false, cx)),
                ),
                next_id: "output-find-next",
                next_tooltip: Box::new(|_, cx| {
                    crate::tooltip::command("Next match", crate::prefix::Cmd::FindNext, cx)
                }),
                on_next: Box::new(
                    cx.listener(|this, _: &ClickEvent, _, cx| this.step_output_find(true, cx)),
                ),
                close_id: "output-find-close",
                on_close: Box::new(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.close_output(&CloseOutput, window, cx)
                })),
            });
            div()
                .absolute()
                .top(style::space::S8)
                .right(style::space::S12)
                .child(bar)
        });
        let output = div().id("output-text").key_context(TEXT_CONTEXT);
        let output = scrolls(output, |chat| Some(&chat.output_view.as_ref()?.list), cx)
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(style::well())
            .child(body)
            .child(chasm_ui::scroll_edges::scroll_edges(
                "chat-output-view-edges",
                &view.list,
            ))
            .children(find_bar);

        // What the lines above aren't all of.
        let note = |text: &'static str| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(style::space::S5)
                .px(style::space::S12)
                .py(style::space::S5)
                .bg(style::well())
                .border_t_1()
                .border_color(style::border())
                .ty(style::ty::CAPTION)
                .text_color(style::faint())
                .debug_selector(|| "output-note".to_owned())
                .child(text)
        };
        let foot = match state {
            Some(true) => Some(note("Loading the full output…")),
            Some(false) => {
                let (id, full) = (item.clone(), shown.full.clone());
                Some(
                    note("Couldn't load the full output").child(
                        div()
                            .id("output-retry")
                            .px(style::r(7.))
                            .rounded(style::radius::R5)
                            .text_color(style::muted())
                            .cursor_pointer()
                            .hover(|s| s.bg(style::hover()).text_color(style::text()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(full) = full.clone() {
                                    this.load_output(id.clone(), full, cx)
                                }
                            }))
                            .child("Try again"),
                    ),
                )
            }
            None if shown.live_cut => Some(note(
                "Showing the latest output. All of it shows once this finishes.",
            )),
            None => None,
        };

        let panel = panel()
            .child(head)
            .children(command)
            .child(output)
            .children(foot);

        let overlay = div()
            .id("tool-output-view")
            .debug_selector(|| "tool-output-view".to_owned())
            .key_context(CONTEXT)
            .track_focus(&view.focus)
            .role(gpui::Role::Dialog)
            .aria_label(SharedString::from(format!("{} output", shown.title)))
            .on_action(cx.listener(Self::close_output))
            .on_action(cx.listener(Self::open_output_find))
            .on_action(cx.listener(|this, _: &FindNext, _, cx| this.step_output_find(true, cx)))
            .on_action(
                cx.listener(|this, _: &FindPrevious, _, cx| this.step_output_find(false, cx)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.dismiss_output(window, cx)),
            )
            .child(panel);
        Some(over_window(overlay, "tool-output-view".into(), window))
    }
}

/// `el` with the actions of [`scroll_keys`], which move the open view's
/// `list`.
pub(super) fn scrolls<E: InteractiveElement>(
    el: E,
    list: fn(&ChatView) -> Option<&ListState>,
    cx: &mut Context<ChatView>,
) -> E {
    let go = move |chat: &ChatView, cx: &mut Context<ChatView>, by: &dyn Fn(&ListState)| {
        if let Some(list) = list(chat) {
            by(list);
            cx.notify();
        }
    };
    el.on_action(cx.listener(move |chat, _: &OutputTop, _, cx| go(chat, cx, &|l| to_end(l, false))))
        .on_action(
            cx.listener(move |chat, _: &OutputBottom, _, cx| go(chat, cx, &|l| to_end(l, true))),
        )
        .on_action(
            cx.listener(move |chat, _: &OutputPageUp, _, cx| go(chat, cx, &|l| page(l, -0.9))),
        )
        .on_action(
            cx.listener(move |chat, _: &OutputPageDown, _, cx| go(chat, cx, &|l| page(l, 0.9))),
        )
        .on_action(cx.listener(move |chat, _: &OutputLineUp, window, cx| {
            go(chat, cx, &|l| step(l, -KEY_LINES, window))
        }))
        .on_action(cx.listener(move |chat, _: &OutputLineDown, window, cx| {
            go(chat, cx, &|l| step(l, KEY_LINES, window))
        }))
}

/// Line `ix` of `lines` in `color`, numbered from one if `numbered`. Each is
/// a paragraph of `selection`.
pub(super) fn line(
    lines: &[SharedString],
    selection: &Entity<TextSelection>,
    ix: usize,
    numbered: bool,
    color: gpui::Rgba,
) -> AnyElement {
    let Some(text) = lines.get(ix) else {
        return div().into_any_element();
    };
    let ty = style::ty::CAPTION.code();
    let select = Select {
        state: selection.clone(),
        key: (0, ix),
        color: chasm_ui::theme::Palette::current().selection,
        registry: None,
    };
    let digits = lines.len().to_string().len().max(3);
    div()
        .flex()
        .items_start()
        .pl(style::space::S12)
        .pr(style::space::S16)
        .min_h(ty.line)
        .ty(ty)
        .when(numbered, |row| {
            row.child(
                div()
                    .flex_none()
                    .w(style::r(DIGIT * digits as f32))
                    .mr(style::space::S12)
                    .flex()
                    .justify_end()
                    .text_color(style::faint())
                    .child(SharedString::from((ix + 1).to_string())),
            )
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(color)
                .child(rows::plain(text.clone()).selectable(Some(select))),
        )
        .into_any_element()
}

/// Moves the lines of `list` `screens` of it down, or up if negative.
fn page(list: &ListState, screens: f32) {
    let height = list.viewport_bounds().size.height;
    list.scroll_by(height * screens);
}

/// Moves the lines of `list`, in the code caption role, `lines` down, or
/// up if negative.
fn step(list: &ListState, lines: f32, window: &Window) {
    let line = style::ty::CAPTION.code().line.to_pixels(window.rem_size());
    list.scroll_by(line * lines);
}

/// Shows the start of `list`, or its end.
fn to_end(list: &ListState, bottom: bool) {
    if bottom {
        list.set_follow_mode(FollowMode::Tail);
    } else {
        list.scroll_to(ListOffset::default());
    }
}

/// A view of the chat's over the whole window, as the output view is:
/// `overlay`, which holds its [`panel`], on a scrim that leaves room at the
/// window's edges, fading in. A press on the scrim reaches `overlay`.
pub(super) fn over_window(
    overlay: gpui::Stateful<gpui::Div>,
    appears: SharedString,
    window: &Window,
) -> AnyElement {
    // Inside the window's own frame, where it draws one.
    let content = crate::titlebar::content_bounds(window);
    let overlay = overlay
        .occlude()
        .child(chasm_ui::float::mark())
        .w(content.size.width)
        .h(content.size.height)
        .px(MARGIN)
        .pt(MARGIN_TOP)
        .pb(MARGIN)
        .bg(style::lightbox_scrim())
        .map(|d| crate::titlebar::rounded(d, crate::titlebar::content_corners(window)))
        .child(Hover::appearance(appears.clone()));
    // Over the whole window, whichever pane the chat is in.
    deferred(
        anchored()
            .position(content.origin)
            .child(Hover::appearing(overlay, &appears)),
    )
    .with_priority(3)
    .into_any_element()
}

/// The panel of a view [`over_window`], which a press on doesn't close.
pub(super) fn panel() -> gpui::Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .rounded(style::radius::R8)
        .border_1()
        .border_color(style::border())
        .bg(style::well())
        .shadow(style::modal_shadow())
        .overflow_hidden()
        // A press on the view is not one beside it.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// The header bar of a view's [`panel`].
pub(super) fn head() -> gpui::Div {
    div()
        .flex_none()
        .h(style::height::H32)
        .flex()
        .items_center()
        .gap(style::space::S8)
        .pl(style::space::S12)
        .pr(style::space::S6)
        .bg(style::panel())
        .border_b_1()
        .border_color(style::border())
}

/// A rule between groups of a [`head`]'s buttons.
pub(super) fn head_rule() -> gpui::Div {
    div()
        .flex_none()
        .w(px(1.))
        .h(style::height::H16)
        .bg(style::border())
}

/// A glyph button of a [`head`], named `label` for assistive tech.
pub(super) fn head_button(id: &'static str, label: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .role(gpui::Role::Button)
        .aria_label(label)
        .flex_none()
        .size(style::height::H24)
        .flex()
        .items_center()
        .justify_center()
        .rounded(style::radius::R5)
        .cursor_pointer()
        .hover(|s| s.bg(style::hover()))
}

#[cfg(test)]
mod tests {

    use chasm_model::{RunSeq, SpoolFile, ToolOutcome, ToolResult};
    use chasm_protocol::{FetchBody, TimelineRow};
    use gpui::{Entity, TestAppContext, VisualTestContext};

    use super::super::find::tests::frames;
    use super::super::tests::{live, mount_split, reply, serve_live, serve_timeline};
    use super::*;

    /// A command at `pos` that printed `output`, of which its row has only
    /// the start if `cut`.
    fn command(pos: u64, output: &str, cut: bool) -> TimelineRow {
        let mut row = reply(pos, "", ItemStatus::Complete);
        row.item.body = ItemBody::ToolCall {
            tool: ToolKind::Bash,
            name: "Bash".into(),
            input: serde_json::json!({ "command": "make \\\n  test" }),
            result: Some(ToolResult {
                outcome: ToolOutcome::Success,
                preview: output.into(),
                full: cut.then_some(whole()),
                patch: Vec::new(),
                exit_code: Some(0),
                images: Vec::new(),
            }),
            ended_ms: Some(2000),
            live_tail: None,
        };
        row
    }

    /// Where the whole output of a [`command`] cut short is.
    fn whole() -> SpoolPos {
        SpoolPos {
            run: RunSeq(1),
            file: SpoolFile::Out,
            offset: 0,
            len: 1 << 20,
        }
    }

    /// `n` lines, "line 1" on.
    fn numbered(n: usize) -> String {
        (1..=n).map(|n| format!("line {n}\n")).collect()
    }

    /// The first chat showing `rows`, the card of the lone call `call`
    /// among them open.
    fn chat_with(
        rows: Vec<TimelineRow>,
        call: &ItemId,
        cx: &mut TestAppContext,
    ) -> (Entity<ChatView>, VisualTestContext) {
        let (chats, mut window_cx) = mount_split(cx);
        let cx = &mut window_cx;
        serve_live(cx, (1..=3).map(|n| (n, live(1, ""))).collect(), 0);
        serve_timeline(cx, 1, rows);
        for n in 2..=3 {
            serve_timeline(cx, n, Vec::new());
        }
        let chat = chats[0].clone();
        cx.update(|window, _| window.activate_window());
        chat.update(cx, |chat, cx| {
            chat.toggle(RowKey::Run(ScopeId::Main {}, call.clone()), cx)
        });
        frames(cx);
        (chat, window_cx)
    }

    /// Clicks `selector`, shown once the pointer is on `over`.
    fn click(over: &'static str, selector: &'static str, cx: &mut VisualTestContext) {
        let on = cx.debug_bounds(over).expect(over).center();
        cx.simulate_mouse_move(on, None, gpui::Modifiers::none());
        frames(cx);
        let at = cx.debug_bounds(selector).expect(selector).center();
        cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
        cx.simulate_click(at, gpui::Modifiers::none());
        frames(cx);
    }

    /// Answers the read of `id`'s whole output with `text`.
    fn answer(chat: &Entity<ChatView>, id: &ItemId, text: &str, cx: &mut VisualTestContext) {
        chat.update(cx, |chat, cx| {
            let req = chat.outputs.awaited(id).expect("the output asked for");
            let body = Ok(FetchBody::ItemContent {
                text: text.into(),
                offset: 0,
                total: text.len() as u64,
            });
            chat.output_fetched(&crate::sync::Fetched { req, body }, cx);
        });
        frames(cx);
    }

    fn lines(chat: &Entity<ChatView>, cx: &mut VisualTestContext) -> Vec<String> {
        chat.read_with(cx, |chat, _| {
            let view = chat.output_view.as_ref().expect("the output view");
            view.lines.iter().map(|line| line.to_string()).collect()
        })
    }

    fn open(chat: &Entity<ChatView>, cx: &mut VisualTestContext) -> bool {
        chat.read_with(cx, |chat, _| chat.output_view.is_some())
    }

    fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
        cx.update(|_, cx| {
            cx.read_clipboard(gpui::ClipboardKind::Standard)
                .and_then(|c| c.text())
        })
    }

    /// The view's Copy copies the whole output, its command's the command
    /// as run, and a selection copies lines never drawn too.
    #[gpui::test]
    fn the_view_copies_the_output_the_command_and_a_selection(cx: &mut TestAppContext) {
        let call = command(1, "line 1\n", true);
        let id = call.item.id.clone();
        let (chat, mut cx) = chat_with(vec![call], &id, cx);
        let cx = &mut cx;
        click("tool-output", "open-output", cx);
        // What the card has shows while the rest is read.
        assert_eq!(lines(&chat, cx), ["line 1"]);
        assert!(chat.read_with(cx, |chat, _| {
            matches!(chat.outputs.get(&id, &whole()), Some(Output::Loading))
        }));
        let whole = numbered(300);
        answer(&chat, &id, &whole, cx);

        click("tool-output-view", "output-copy", cx);
        assert_eq!(clipboard(cx).as_deref(), Some(whole.trim_end()));
        assert_eq!(
            chat.read_with(cx, |chat, _| chat
                .copying(&CopyOf::Output(id.clone()))
                .cloned()),
            Some(super::super::output::Copying::Copied)
        );
        click("tool-output-view", "output-copy-command", cx);
        assert_eq!(clipboard(cx).as_deref(), Some("make \\\n  test"));

        cx.update(|_, cx| chasm_ui::selectable::init(cx));
        cx.simulate_keystrokes("secondary-a secondary-c");
        assert_eq!(clipboard(cx).as_deref(), Some(whole.trim_end()));
        // From the middle of a line to one far below the last drawn.
        chat.update(cx, |chat, cx| {
            let view = chat.output_view.as_ref().unwrap();
            let at = |line, offset| Pos {
                key: (0, line),
                offset,
            };
            view.selection
                .update(cx, |s, cx| s.select(at(1, 5), at(249, 4), cx));
        });
        cx.simulate_keystrokes("secondary-c");
        let copied = clipboard(cx).unwrap();
        assert!(copied.starts_with("2\nline 3\n"));
        assert!(copied.ends_with("line 249\nline"));
        assert_eq!(copied.lines().count(), 249);

        click("tool-output-view", "output-close", cx);
        assert!(!open(&chat, cx));
    }
}
