//! What the window does with profiles: it shows one profile's rows at a
//! time, switches between them, and shows another profile's agent or
//! shell by switching to that profile first.

use std::rc::Rc;

use chasm_model::{ActionId, WindowId};
use chasm_protocol::layout::LayoutAction;
use chasm_protocol::{ActResult, Action, ProjectId, WorktreeRef};
use chasm_ui::swipe::{Side, Sides};
use gpui::{App, AppContext as _, Context, Entity, FocusHandle, Subscription, Window};

use super::opening::{ChatAhead, Spot};
use super::{Notice, Shell};
use crate::actions::draft::describe;
use crate::prefix::Held;
use crate::sidebar::traversal;
use crate::sidebar::{self, SidebarModel};
use crate::style;
use crate::switcher::{self, IndicatorState, Switcher, SwitcherEvent};
use crate::sync::Acked;
use crate::workspace::{self, AgentIntent, Selection};

/// A switch in flight. Its origin may itself still be on the way.
pub(super) struct Switch {
    pub id: ActionId,
    pub from: Option<String>,
    pub to: String,
}

/// The profile switcher, open over the window.
pub(super) struct OpenSwitcher {
    pub view: Entity<Switcher>,
    /// What had the keys before it opened.
    restore: Option<FocusHandle>,
    /// The start it asks the profile of the place of, instead of the
    /// profile to show.
    asking: Option<Unplaced>,
    _events: Subscription,
}

/// A start chasmd rejected as its place, a directory outside every
/// profile's roots, has no profile.
pub(super) struct Unplaced {
    path: String,
    retry: Retry,
    /// The profile chosen for it, once chosen.
    chosen: Option<String>,
}

impl Unplaced {
    pub fn new(path: String, retry: Retry) -> Self {
        Self {
            path,
            retry,
            chosen: None,
        }
    }
}

/// What starts again once the place has a profile.
pub(super) enum Retry {
    Act(Box<Action>, AgentIntent),
    Layout(Box<LayoutAction>, AgentIntent),
    /// Selects the worktree of a project just opened.
    Select(WorktreeRef),
}

/// An agent, shell or worktree of another profile, shown once the
/// window shows that profile.
pub(super) struct PendingJump {
    profile: String,
    target: Jump,
}

enum Jump {
    Show(Selection),
    /// An archived session, shown read-only.
    Archive(chasm_model::SessionMention),
    /// The worktree, and that tab of it if one is given.
    Worktree(WorktreeRef, Option<WindowId>),
    /// The review comments of the worktree's pull request.
    Review(WorktreeRef),
    /// The pending Back or Forward visit, going `forward` or not.
    Navigate {
        forward: bool,
    },
}

impl Shell {
    /// The rows the sidebar lists: the profile shown's alone, once there
    /// are profiles to tell apart.
    pub(super) fn scoped(&self, previous: Option<&SidebarModel>) -> Rc<SidebarModel> {
        match &self.profile {
            Some(profile) if self.all.multi() => Rc::new(self.all.scoped_with(profile, previous)),
            _ => Rc::clone(&self.all),
        }
    }

    /// Whether `project` is the profile shown's to show, or isn't known.
    pub(super) fn in_scope(&self, project: &ProjectId) -> bool {
        self.model.scope.is_none()
            || self.model.projects.iter().any(|p| &p.id == project)
            || !self.all.projects.iter().any(|p| &p.id == project)
    }

    /// What the sidebar's profile indicator shows, if it shows.
    pub(super) fn profile_indicator(&self, cx: &App) -> Option<IndicatorState> {
        let indicator = match self.ghost() {
            Some(ghost) => IndicatorState::of(&ghost.model, ghost.view.profile.as_deref(), false),
            None => IndicatorState::of(&self.all, self.profile.as_deref(), self.switcher.is_some()),
        };
        Some(IndicatorState {
            machine: self.on_machine(cx),
            ..indicator?
        })
    }

    /// The machine whose rows it shows, as "on two-a", if there are
    /// several.
    fn on_machine(&self, cx: &App) -> Option<String> {
        crate::hosts::HostRegistry::try_global(cx)
            .and_then(|r| r.read(cx).host_suffix(self.host.id()))
    }

    /// The sides a swipe can switch to; `None` while none may.
    pub(super) fn swipe_sides(&self, cx: &App) -> Option<Sides> {
        let still = self.launch_holds()
            || self.sidebar_covered()
            || self.switch_pending()
            || cx.has_active_drag();
        (self.all.multi() && !still).then(|| Sides {
            previous: self.profile_beside(Side::Previous).is_some(),
            next: self.profile_beside(Side::Next).is_some(),
        })
    }

    /// The profile at that side of the one shown, in the config's order.
    pub(super) fn profile_beside(&self, side: Side) -> Option<&str> {
        let profiles = &self.all.profiles;
        let shown = self.profile.as_ref()?;
        let at = profiles.iter().position(|p| &p.id == shown)?;
        let at = match side {
            Side::Previous => at.checked_sub(1)?,
            Side::Next => at + 1,
        };
        profiles.get(at).map(|p| p.id.as_str())
    }

    /// The profile the window shows, or is on its way to.
    fn target_profile(&self) -> Option<&str> {
        match &self.switching {
            Some(switch) => Some(&switch.to),
            None => self.profile.as_deref(),
        }
    }

    pub(super) fn last_profile(&self) -> Option<&str> {
        let active = self.target_profile()?;
        let profiles = &self.all.profiles;
        let index = profiles.iter().position(|p| p.id == active)?;
        if !self.all.multi() {
            return None;
        }
        // Repeated presses reverse the latest request even before its
        // Workspace arrives. Only confirmed visits survive a rejection.
        let previous = match &self.switching {
            Some(switch) => switch.from.as_deref(),
            None => self.previous_profile.as_deref(),
        };
        previous
            .filter(|&id| id != active && self.all.profile(id).is_some())
            .or_else(|| Some(&profiles[(index + 1) % profiles.len()].id))
    }

    pub(super) fn choose_profile(&mut self, profile: &str, cx: &mut Context<Self>) {
        self.pending_jump = None;
        self.cancel_navigation();
        self.switch_profile(profile, cx);
        self.focus_selected = true;
    }

    /// Whether a switch is on its way: the profile shown takes no new
    /// selection meanwhile, which chasmd would apply to the next one's.
    pub(super) fn switch_pending(&self) -> bool {
        self.target_profile() != self.profile.as_deref()
    }

    /// Opens the profile switcher over the indicator, or closes it. Not over
    /// a sheet, the chooser, the popup or a rename, which have the keys.
    pub(super) fn toggle_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.switcher.take() {
            if let Some(asking) = open.asking {
                self.notice = Some(Notice::Failed(nothing_started(&asking.path)));
            }
            self.restore_after_switcher(open.restore);
            cx.notify();
            return;
        }
        if self.keys_taken() {
            return;
        }
        let Some(active) = self
            .target_profile()
            .map(str::to_owned)
            .filter(|_| self.all.multi())
        else {
            return self.hint("There is only one profile.", cx);
        };
        self.cancel_prefix(window, cx);
        self.menu = None;
        self.close_processes(cx);
        self.close_github(cx);
        self.refocus = None;
        self.open_switcher(active, None, window, cx);
    }

    fn open_switcher(
        &mut self,
        active: String,
        asking: Option<Unplaced>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let restore = window.focused(cx);
        // Over the status bar, and over the sidebar's foot while it shows.
        let under = match self.sidebar_hidden {
            true => 8.,
            false => sidebar::FOOTER + switcher::INDICATOR,
        };
        let bottom = style::height::H26 + style::r(under);
        let entries = switcher::entries(&self.all);
        let path = asking.as_ref().map(|a| a.path.as_str());
        let machine = self.on_machine(cx);
        let view = cx.new(|cx| {
            Switcher::new(entries, &active, path, bottom, window, cx).on_machine(machine)
        });
        let events = cx.subscribe_in(
            &view,
            window,
            |this, _, event: &SwitcherEvent, window, cx| {
                let Some(mut open) = this.switcher.take() else {
                    return;
                };
                // The key that ended it is still down: its repeats aren't for
                // what gets focus next.
                let (SwitcherEvent::Chose(_, key) | SwitcherEvent::Dismissed(key)) = event;
                if let Some(key) = key {
                    this.prefix.held = Some(Held::new(key, window.modifiers()));
                }
                match (event, open.asking.take()) {
                    (SwitcherEvent::Chose(profile, _), Some(asking)) => {
                        this.restore_after_switcher(open.restore);
                        this.assign_place(profile.clone(), asking, cx);
                    }
                    (SwitcherEvent::Dismissed(_), Some(asking)) => {
                        this.restore_after_switcher(open.restore);
                        this.notice = Some(Notice::Failed(nothing_started(&asking.path)));
                    }
                    (SwitcherEvent::Chose(profile, _), None)
                        if this.target_profile() != Some(profile.as_str()) =>
                    {
                        this.choose_profile(profile, cx);
                    }
                    (SwitcherEvent::Chose(..) | SwitcherEvent::Dismissed(_), None) => {
                        this.restore_after_switcher(open.restore)
                    }
                }
                cx.notify();
            },
        );
        self.switcher = Some(OpenSwitcher {
            view,
            restore,
            asking,
            _events: events,
        });
        cx.notify();
    }

    fn restore_after_switcher(&mut self, restore: Option<FocusHandle>) {
        match restore {
            Some(handle) => self.refocus = Some(handle),
            None => self.focus_selected = true,
        }
    }

    /// Asks chasmd to show `profile`'s rows, the folds of
    /// the profile shown stored first; `false` if none is asked for.
    pub(super) fn switch_profile(&mut self, profile: &str, cx: &mut Context<Self>) -> bool {
        if !self.all.multi()
            || self.target_profile() == Some(profile)
            || self.all.profile(profile).is_none()
        {
            return false;
        }
        if !self.hub.read(cx).state().can_act() {
            self.hint("chasmd isn't connected; the profile can't change now.", cx);
            return false;
        }
        // It takes over from the one on its way, which may be a swipe's. No
        // swipe asks for a switch meanwhile, whose sidebar would be busy.
        if self.switch_pending() {
            self.swipe_back(cx);
        }
        // Stored even while an earlier store is on its way: the next
        // profile's replace them once it shows.
        if self.ui_dirty {
            self.ui_sent = None;
        }
        self.save_ui_state(cx);
        // A selection on its way is the profile shown's, not the next one's.
        self.ops.supersede_selections();
        let action = Action::SetActiveProfile {
            profile: profile.to_owned(),
        };
        let id = self.act_then(action, cx, Self::switched);
        self.switching = Some(Switch {
            id,
            from: self.target_profile().map(str::to_owned),
            to: profile.to_owned(),
        });
        true
    }

    /// chasmd answered the `SetActiveProfile` `id`; nothing happens if it
    /// isn't the one on its way.
    fn switched(&mut self, id: ActionId, result: ActResult, cx: &mut Context<Self>) {
        let Some(switch) = self.switching.take_if(|s| s.id == id) else {
            return;
        };
        // chasmd shows a profile before it answers: if it isn't this one, no
        // rows come to take the place of the page swiped to.
        if self.profile.as_ref() != Some(&switch.to) {
            self.swipe_back(cx);
        }
        if let ActResult::Rejected { reason } = &result {
            self.pending_jump = None;
            self.cancel_navigation();
            traversal::refused(&mut self.traversal);
            self.notice = Some(Notice::Failed(format!(
                "Couldn't switch profile: {}",
                describe(reason)
            )));
            cx.notify();
        }
    }

    /// Shows `selection` once its profile shows, if it is another
    /// profile's; `false` if it is the profile shown's.
    pub(super) fn jump_elsewhere(&mut self, selection: Selection, cx: &mut Context<Self>) -> bool {
        self.pending_jump = None;
        if self.model.scope.is_none() {
            return false;
        }
        let Some(profile) = self.all.profile_of(selection) else {
            return false;
        };
        self.jump_to(profile.to_owned(), Jump::Show(selection), cx)
    }

    /// Shows the archived session `mention` names once its profile shows,
    /// if it is another profile's; `false` if it is the profile shown's.
    pub(super) fn archive_elsewhere(
        &mut self,
        mention: chasm_model::SessionMention,
        cx: &mut Context<Self>,
    ) -> bool {
        self.pending_jump = None;
        if self.model.scope.is_none() {
            return false;
        }
        let Some(profile) = self.all.profile_of(Selection::Agent(mention.session)) else {
            return false;
        };
        self.jump_to(profile.to_owned(), Jump::Archive(mention), cx)
    }

    /// Selects `worktree`, and its tab `tab` if one is given, once its
    /// profile shows, if it is another profile's project's; `false` if it
    /// is the profile shown's.
    pub(super) fn worktree_elsewhere(
        &mut self,
        worktree: &WorktreeRef,
        tab: Option<WindowId>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.pending_jump = None;
        if self.model.scope.is_none() {
            return false;
        }
        let Some(profile) = self.all.worktree_profile(worktree) else {
            return false;
        };
        self.jump_to(
            profile.to_owned(),
            Jump::Worktree(worktree.clone(), tab),
            cx,
        )
    }

    /// Opens the review comments of `worktree`'s pull request once its
    /// profile shows, if it is another profile's project's; `false` if it
    /// is the profile shown's.
    pub(super) fn review_elsewhere(
        &mut self,
        worktree: &WorktreeRef,
        cx: &mut Context<Self>,
    ) -> bool {
        self.pending_jump = None;
        if self.model.scope.is_none() {
            return false;
        }
        let Some(profile) = self.all.worktree_profile(worktree) else {
            return false;
        };
        self.jump_to(profile.to_owned(), Jump::Review(worktree.clone()), cx)
    }

    /// Switches to `profile` for the pending Back or Forward visit;
    /// `false` if no switch is on its way.
    pub(super) fn switch_for_navigation(
        &mut self,
        profile: String,
        forward: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        self.pending_jump = None;
        self.jump_to(profile, Jump::Navigate { forward }, cx);
        self.pending_jump.is_some()
    }

    fn jump_to(&mut self, profile: String, target: Jump, cx: &mut Context<Self>) -> bool {
        if self.profile.as_ref() == Some(&profile) && !self.switch_pending() {
            return false;
        }
        self.traversal = None;
        // Back to the profile shown, a switch away on its way, is a switch
        // too: its `Workspace` comes after the other's. One to it on its
        // way shows it as well.
        if self.target_profile() == Some(profile.as_str()) || self.switch_profile(&profile, cx) {
            self.pending_jump = Some(PendingJump { profile, target });
        }
        true
    }

    /// Shows the agent or shell waiting for its profile, once that shows.
    pub(super) fn run_pending_jump(&mut self, cx: &mut Context<Self>) {
        if (self.pending_jump.as_ref()).is_none_or(|j| self.profile.as_ref() != Some(&j.profile)) {
            return;
        }
        if self.switch_pending() {
            return;
        }
        let Some(jump) = self.pending_jump.take() else {
            return;
        };
        // What went or archived meanwhile isn't shown.
        let selection = match jump.target {
            Jump::Worktree(worktree, tab) => {
                let there = !workspace::gone(&self.model, &worktree);
                return match (there, tab) {
                    (true, None) => self.select_worktree_showing(worktree, None, cx),
                    (true, Some(tab)) => self.select_tab_of(worktree, tab, cx),
                    (false, _) => self.hint("That worktree is gone", cx),
                };
            }
            Jump::Review(worktree) => {
                self.review_wanted = Some(worktree);
                return cx.notify();
            }
            Jump::Navigate { forward } => return self.land_navigation(forward, cx),
            Jump::Archive(mention) => {
                self.archive_wanted = Some(mention);
                return cx.notify();
            }
            Jump::Show(selection) => selection,
        };
        let there = match selection {
            Selection::Agent(id) => self.model.agent(id).is_some_and(|a| !a.archived()),
            Selection::Terminal(id) => self.model.shell(id).is_some(),
            Selection::Automation { id, .. } => self.model.automation(id).is_some(),
        };
        if !there {
            let gone = match selection {
                Selection::Automation { .. } => "That automation is gone",
                _ => "That agent or shell is gone",
            };
            return self.hint(gone, cx);
        }
        self.show(selection, cx);
        // The sidebar is another profile's now, scrolled wherever it was.
        self.reveal_line(selection, cx);
    }

    /// Gives `project` to `profile`: its next agents and shells use that
    /// profile's accounts, and it lists there. Its sessions keep theirs.
    pub(super) fn move_project(
        &mut self,
        project: ProjectId,
        profile: String,
        cx: &mut Context<Self>,
    ) {
        if !self.hub.read(cx).state().can_act() {
            return self.hint("chasmd isn't connected; the project can't move now.", cx);
        }
        let name = (self.all.projects.iter())
            .find(|p| p.id == project)
            .map_or_else(|| "the project".to_owned(), |p| p.name.clone());
        let label = self
            .all
            .profile(&profile)
            .map_or_else(|| profile.clone(), |p| p.label.clone());
        let action = Action::MoveProjectProfile { project, profile };
        let id = self.hub.update(cx, |hub, _| hub.act(action));
        self.moving.insert(id, format!("{name} to {label}"));
    }

    /// Takes chasmd's answer to the move on its way; `false` if `acked`
    /// is another's.
    pub(super) fn moved(&mut self, acked: &Acked, cx: &mut Context<Self>) -> bool {
        let Some(what) = self.moving.remove(&acked.id) else {
            return false;
        };
        match &acked.result {
            ActResult::Rejected { reason } => {
                self.notice = Some(Notice::Failed(format!(
                    "Couldn't move {what}: {}",
                    describe(reason)
                )));
                cx.notify();
            }
            _ => self.hint(format!("Moved {what}"), cx),
        }
        true
    }

    /// Whether to ask which profile's a place outside every root is, for
    /// a start chasmd rejected there: not with fewer than two profiles,
    /// nor again for the place just given one.
    pub(super) fn asks_place(&mut self, path: &str) -> bool {
        if self.assigned.as_deref() == Some(path) {
            self.assigned = None;
            return false;
        }
        self.all.multi()
    }

    /// Asks which profile's the place of the start rejected for having
    /// none is, once nothing else has the keys; or says why it didn't
    /// start, if something does.
    pub(super) fn ask_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(unplaced) = self.unplaced.take() else {
            return;
        };
        let active = self.profile.clone().filter(|_| self.all.multi());
        let busy = self.assigning.is_some() || self.overlays_panes() || self.switch_pending();
        let Some(active) = active.filter(|_| !busy) else {
            self.notice = Some(Notice::Failed(nothing_started(&unplaced.path)));
            return cx.notify();
        };
        self.cancel_prefix(window, cx);
        self.menu = None;
        self.close_processes(cx);
        self.close_github(cx);
        self.refocus = None;
        self.open_switcher(active, Some(unplaced), window, cx);
    }

    /// Starts the agent of `action`, a `NewSession`, the new one shown
    /// once chasmd has it.
    pub(super) fn start_agent(
        &mut self,
        action: Action,
        intent: AgentIntent,
        cx: &mut Context<Self>,
    ) {
        let id = self.act_then(action.clone(), cx, Self::agent_started);
        let blank = matches!(&action, Action::NewSession { resume: None, .. });
        let chat = ChatAhead {
            blank,
            ..ChatAhead::new(&intent)
        };
        self.await_chat(Some(id), chat, Spot::Tab, cx);
        self.new_agent = Some((id, action, intent));
    }

    /// Gives the place of `unplaced` to `profile`, to start it again.
    fn assign_place(&mut self, profile: String, mut unplaced: Unplaced, cx: &mut Context<Self>) {
        if !self.hub.read(cx).state().can_act() {
            return self.hint("chasmd isn't connected; nothing can start now.", cx);
        }
        unplaced.chosen = Some(profile.clone());
        let action = Action::AssignPlaceProfile {
            path: unplaced.path.clone(),
            profile,
        };
        let id = self.hub.update(cx, |hub, _| hub.act(action));
        self.assigning = Some((id, unplaced));
    }

    /// Takes chasmd's answer to the `AssignPlaceProfile` on its way,
    /// starting again what waited on it; `false` if `acked` is another's.
    pub(super) fn assigned_place(&mut self, acked: &Acked, cx: &mut Context<Self>) -> bool {
        if self
            .assigning
            .as_ref()
            .is_none_or(|(id, _)| *id != acked.id)
        {
            return false;
        }
        let Some((_, unplaced)) = self.assigning.take() else {
            return false;
        };
        if let ActResult::Rejected { reason } = &acked.result {
            self.notice = Some(Notice::Failed(format!(
                "Couldn't choose a profile for {}: {}",
                crate::paths::tilde(&unplaced.path),
                describe(reason)
            )));
            cx.notify();
            return true;
        }
        self.assigned = Some(unplaced.path);
        match unplaced.retry {
            Retry::Act(action, intent) if self.new_agent.is_none() => {
                self.start_agent(*action, intent, cx)
            }
            Retry::Act(action, AgentIntent::NewWorktree) => self.worktree_retry = Some(action),
            Retry::Act(..) => self.hint("The profile is chosen; start the agent again.", cx),
            Retry::Select(worktree) => {
                let elsewhere = (unplaced.chosen).is_some_and(|chosen| {
                    self.jump_to(chosen, Jump::Worktree(worktree.clone(), None), cx)
                });
                if !elsewhere {
                    self.select_worktree_showing(worktree, None, cx);
                }
            }
            Retry::Layout(action, intent) => {
                // In another profile's project now, shown once that shows.
                let worktree = match &*action {
                    LayoutAction::Place { target, .. } => Some(target.worktree.clone()),
                    _ => None,
                };
                self.layout_with_intent(*action, intent, cx);
                if let (Some(worktree), Some(chosen)) = (worktree, unplaced.chosen) {
                    self.jump_to(chosen, Jump::Worktree(worktree, None), cx);
                }
            }
        }
        cx.notify();
        true
    }

    /// The window shows another profile: what showed of the last one goes.
    pub(super) fn left_profile(&mut self, cx: &mut Context<Self>) {
        self.traversal = None;
        self.loose = None;
        self.loose_after.clear();
        self.showing = None;
        self.menu = None;
        self.switcher = None;
        self.chooser = None;
        self.refocus = None;
        self.notice = None;
        self.pending_insert = None;
        self.sort_held = None;
        // What waits on a place's profile was the last profile's to start.
        self.unplaced = None;
        self.assigning = None;
        self.worktree_retry = None;
        // chasmd's switch, from elsewhere too: the last profile's
        // selections on their way aren't this one's.
        self.ops.supersede_selections();
        self.hide_popup(cx);
        self.close_processes(cx);
        self.close_github(cx);
        self.close_page(cx);
        self.commit_rename(cx);
        self.focus_selected = true;
    }

    /// Brings the open switcher's counts up to date, or closes it once
    /// there aren't two profiles.
    pub(super) fn refresh_switcher(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.switcher else {
            return;
        };
        if !self.all.multi() {
            let open = self.switcher.take();
            self.restore_after_switcher(open.and_then(|o| o.restore));
            return;
        }
        let entries = switcher::entries(&self.all);
        open.view
            .update(cx, |view, cx| view.set_entries(entries, cx));
    }
}

/// Why nothing started at `path`, whose profile wasn't chosen.
fn nothing_started(path: &str) -> String {
    format!(
        "Nothing started: {} has no profile yet",
        crate::paths::tilde(path)
    )
}
