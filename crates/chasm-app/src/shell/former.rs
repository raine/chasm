//! Recovery for conversations left in a former checkout.

use super::*;
use crate::chat::ui::{self, Tone};
use chasm_protocol::FormerCheckout;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Recovery {
    Recreate(WorktreeRef, String),
    /// Restores the worktree from its snapshot, by ref.
    Restore(WorktreeRef, String),
    Archive(WorktreeRef, Vec<SessionId>),
}

impl Recovery {
    /// Restoring brings back the snapshot exactly and loses nothing, so it
    /// runs at once. Recreating drops uncommitted files and archiving
    /// hides sessions, so those ask first.
    fn asks_first(&self) -> bool {
        !matches!(self, Recovery::Restore(..))
    }
}

impl Shell {
    /// A chat subscription may still be catching up when the worktree
    /// reappears. Never take focus back from a more recent selection.
    pub(super) fn resume_checkout(&mut self, cx: &mut Context<Self>) {
        if self.returning.is_none() || !self.hub.read(cx).state().can_act() {
            return;
        }
        if let Some((pick, worktree)) = self.returning.take()
            && self.loose == Some(pick)
            && !self.page_open()
            && self.model.selected_worktree(Some(pick)).as_ref() == Some(&worktree)
        {
            self.show(pick, cx);
        }
    }

    pub(super) fn former_checkout(&self) -> Option<(&ProjectId, &FormerCheckout)> {
        let session = self.loose.and(self.chat_in_view())?;
        let w = self.model.origins.get(&session)?;
        let row = self.model.agent(session)?;
        if row.project.as_ref() != Some(&w.project) || row.worktree.is_some() || row.archived() {
            return None;
        }
        let project = self
            .model
            .projects
            .iter()
            .find(|p| Some(&p.id) == row.project.as_ref())?;
        let origin = project.former.iter().find(|f| f.path == w.path)?;
        Some((&project.id, origin))
    }

    fn recovery_options(&self, cx: &App) -> Vec<Recovery> {
        let Some((project, f)) = self.former_checkout() else {
            return vec![];
        };
        if f.available || !self.hub.read(cx).state().can_act() {
            return vec![];
        }
        let worktree = WorktreeRef {
            project: project.clone(),
            path: f.path.clone(),
        };
        let mut options = vec![];
        match f.way_back(project) {
            Some(Action::RecreateWorktree { branch, .. }) => {
                options.push(Recovery::Recreate(worktree.clone(), branch));
            }
            Some(Action::RestoreWorktree { snapshot, .. }) => {
                options.push(Recovery::Restore(worktree.clone(), snapshot));
            }
            _ => {}
        }
        let sessions: Vec<_> = f
            .sessions
            .iter()
            .copied()
            .filter(|id| {
                self.model.agent(*id).is_some_and(|a| {
                    let ctx = self.actions_shown.sidebar.menu_ctx(*id, true);
                    !matches!(a.status, chasm_protocol::SessionStatus::New {})
                        && menu::can_archive(a, ctx)
                        && a.project.as_ref() == Some(project)
                        && a.worktree.is_none()
                        && a.disposition.is_none()
                        && a.role.is_ordinary()
                })
            })
            .collect();
        if sessions.len() > 1 {
            options.push(Recovery::Archive(worktree, sessions));
        }
        options
    }

    fn confirm_recovery(&mut self, choice: Recovery, cx: &mut Context<Self>) {
        if self.recovery.take() != Some(choice.clone()) {
            self.toast("Checkout changed. Review the available actions.", None, cx);
            return;
        }
        self.recover(choice, cx);
    }

    /// Runs `choice` unless the checkout changed since it was offered.
    fn recover(&mut self, choice: Recovery, cx: &mut Context<Self>) {
        if !self.recovery_options(cx).contains(&choice) {
            self.toast("Checkout changed. Review the available actions.", None, cx);
            return;
        }
        match choice {
            Recovery::Archive(_, ids) => {
                let sessions = ids
                    .into_iter()
                    .map(|id| (id, sidebar::model::agent_name(self.model.agent(id))))
                    .collect();
                self.actions
                    .update(cx, |a, cx| a.focus_group(sessions, FocusOp::Archive, cx));
            }
            Recovery::Recreate(worktree, branch) => {
                self.bring_back(
                    Action::RecreateWorktree { worktree, branch },
                    ("Checkout recreated", "Couldn't recreate checkout"),
                    cx,
                );
            }
            Recovery::Restore(worktree, snapshot) => {
                let action = Action::RestoreWorktree {
                    project: worktree.project,
                    snapshot,
                };
                self.bring_back(
                    action,
                    ("Worktree restored", "Couldn't restore worktree"),
                    cx,
                );
            }
        }
        cx.notify();
    }

    /// Brings the selected session's checkout back with `action`, then
    /// sends the prompt waiting first in its queue, which resumes it there.
    fn bring_back(
        &mut self,
        action: Action,
        (done, failed): (&'static str, &'static str),
        cx: &mut Context<Self>,
    ) {
        let session = self.loose.and(self.chat_in_view());
        let next = self
            .loose_chat
            .as_ref()
            .and_then(|c| c.read(cx).next_queued(cx));
        self.act_then(action, cx, move |this, _, result, cx| {
            match result {
                ActResult::Done { .. } => {
                    this.toast(done, None, cx);
                    if let (Some(session), Some(prompt)) = (session, next) {
                        let send = Action::SendQueuedNow { session, prompt };
                        this.hub.update(cx, |hub, _| hub.act(send));
                    }
                }
                ActResult::Rejected { reason } => {
                    this.notice = Some(Notice::Failed(format!("{failed}: {}", describe(&reason))));
                }
            }
            cx.notify();
        });
    }

    /// The card shown in the composer's place while the selected session's
    /// checkout folder is gone (or no longer a listed worktree): what
    /// happened, where, what can be done, and the actions that do it.
    pub(super) fn checkout_notice(&self, cx: &Context<Self>) -> Option<Div> {
        let (_, f) = self.former_checkout()?;
        let path = f.path.clone();
        let options = self.recovery_options(cx);
        let confirming = self
            .recovery
            .as_ref()
            .filter(|c| options.contains(c))
            .cloned();
        let copy = notice_copy(f, &options, confirming.as_ref());
        let mut actions = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(style::space::S8);
        if let Some(choice) = confirming {
            actions = actions
                .child(
                    ui::button("cancel-checkout", "Cancel", Tone::Secondary, true).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.recovery = None;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    ui::button(
                        "confirm-checkout",
                        confirm_label(&choice),
                        Tone::Primary,
                        true,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.confirm_recovery(choice.clone(), cx);
                        },
                    )),
                );
        } else {
            let copied = path.clone();
            actions = actions.child(
                ui::button("copy-checkout", "Copy path", Tone::Secondary, true).on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.write_clipboard(
                            gpui::ClipboardKind::Standard,
                            ClipboardItem::new_string(copied.clone()),
                        );
                        this.toast("Path copied", None, cx);
                    }),
                ),
            );
            // The archive offer is secondary; bringing the checkout back
            // is the way on, so it comes last, in the accent.
            let mut options = options;
            options.sort_by_key(|o| matches!(o, Recovery::Recreate(..) | Recovery::Restore(..)));
            for option in options {
                let (id, label, tone) = match &option {
                    Recovery::Recreate(..) => (
                        "recreate-checkout",
                        "Recreate worktree…".to_owned(),
                        Tone::Primary,
                    ),
                    Recovery::Restore(..) => (
                        "restore-checkout",
                        "Restore worktree".to_owned(),
                        Tone::Primary,
                    ),
                    Recovery::Archive(_, ids) if ids.len() == 2 && f.sessions.len() == 2 => (
                        "archive-checkout",
                        "Archive both…".to_owned(),
                        Tone::Secondary,
                    ),
                    Recovery::Archive(_, ids) => (
                        "archive-checkout",
                        format!("Archive {} sessions…", ids.len()),
                        Tone::Secondary,
                    ),
                };
                actions = actions.child(ui::button(id, label, tone, true).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        if option.asks_first() {
                            this.recovery = Some(option.clone());
                            cx.notify();
                        } else {
                            this.recovery = None;
                            this.recover(option.clone(), cx);
                        }
                    },
                )));
            }
        }
        let tint = if f.available {
            style::muted()
        } else {
            style::wait()
        };
        let full = SharedString::from(path.clone());
        let text = div()
            .flex_1()
            .min_w(style::r(160.))
            .flex()
            .flex_col()
            .gap(style::space::S2)
            .child(
                div()
                    .ty(style::ty::LABEL)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(style::strong())
                    .child(copy.title),
            )
            .child(
                div()
                    .id("checkout-path")
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_middle()
                    .ty(style::ty::CAPTION.mono())
                    .text_color(style::muted())
                    .child(crate::paths::tilde(&path))
                    .tooltip(move |_, cx| crate::tooltip::text(full.clone(), cx)),
            )
            .child(
                div()
                    .pt(style::space::S4)
                    .ty(style::ty::CAPTION)
                    .text_color(style::text())
                    .child(copy.detail),
            );
        let card = div()
            .w_full()
            .max_w(style::column::MAX_WIDTH)
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(style::space::S12)
            .gap_y(style::space::S10)
            .pl(style::space::S12)
            .pr(style::space::S14)
            .py(style::space::S12)
            .rounded(style::radius::R10)
            .border_1()
            .border_color(style::mix(tint, 0.35, style::edge()))
            .bg(style::mix(tint, 0.04, style::panel()))
            .child(
                div()
                    .flex_none()
                    .self_start()
                    .size(style::height::H28)
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(style::radius::R7)
                    .bg(style::alpha(tint, 0.14))
                    .child(
                        icon(
                            if f.available {
                                Icon::Folder
                            } else {
                                Icon::Warn
                            },
                            style::icon::I14,
                        )
                        .text_color(tint),
                    ),
            )
            .child(text)
            .child(actions);
        // The composer's slot: its column, gutter and bottom margin, so
        // the transcript above keeps its place.
        Some(
            div()
                .flex_none()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .px(style::column::GUTTER)
                .pb(style::space::S16)
                .child(card),
        )
    }
}

/// What the checkout card says: a title naming what happened, and what
/// can be done about it, or the question an action asks first.
#[derive(Debug, PartialEq)]
struct NoticeCopy {
    title: &'static str,
    detail: String,
}

fn notice_copy(
    f: &FormerCheckout,
    options: &[Recovery],
    confirming: Option<&Recovery>,
) -> NoticeCopy {
    let title = if f.available {
        "Folder isn't a worktree anymore"
    } else if f.removed {
        "Worktree removed"
    } else {
        "Checkout folder missing"
    };
    let offers = |m: fn(&Recovery) -> bool| options.iter().any(m);
    let detail = match confirming {
        Some(Recovery::Recreate(_, branch)) => {
            format!("Check out {branch} here again? Only committed files will be available.")
        }
        Some(Recovery::Archive(_, ids)) => {
            format!(
                "Archive {} sessions from this checkout? You can undo this.",
                ids.len()
            )
        }
        // Restoring runs without asking, so it is never pending.
        Some(Recovery::Restore(..)) | None => {
            if f.available {
                "The folder is there, but the project no longer lists it as a worktree.".to_owned()
            } else if offers(|o| matches!(o, Recovery::Recreate(..))) {
                "Recreate it from its branch to send a follow-up.".to_owned()
            } else if offers(|o| matches!(o, Recovery::Restore(..))) {
                "Restore it to send a follow-up.".to_owned()
            } else if f.can_recreate || f.snapshot.is_some() {
                "It can be brought back once Chasm reconnects.".to_owned()
            } else if f.branch.is_none() {
                "Its branch is unknown, so it can't be recreated. \
                 You can still read this conversation."
                    .to_owned()
            } else {
                "It can't be brought back. You can still read this conversation.".to_owned()
            }
        }
    };
    NoticeCopy { title, detail }
}

fn confirm_label(choice: &Recovery) -> &'static str {
    match choice {
        Recovery::Recreate(..) => "Recreate",
        Recovery::Restore(..) => "Restore",
        Recovery::Archive(..) => "Archive",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::sidebar_view::tests::{index_events, mount, rows};
    use chasm_protocol::SessionStatus;

    fn gone(removed: bool, branch: Option<&str>) -> FormerCheckout {
        FormerCheckout {
            path: "/gone".into(),
            branch: branch.map(Into::into),
            available: false,
            removed,
            can_recreate: false,
            snapshot: None,
            sessions: vec![],
        }
    }

    fn worktree() -> WorktreeRef {
        WorktreeRef {
            project: ProjectId("p".into()),
            path: "/gone".into(),
        }
    }

    #[test]
    fn recreating_and_archiving_ask_before_they_run() {
        let recreate = Recovery::Recreate(worktree(), "topic".into());
        let f = FormerCheckout {
            can_recreate: true,
            ..gone(false, Some("topic"))
        };
        let copy = notice_copy(&f, std::slice::from_ref(&recreate), Some(&recreate));
        assert_eq!(
            copy.detail,
            "Check out topic here again? Only committed files will be available."
        );
        assert_eq!(confirm_label(&recreate), "Recreate");
        let archive = Recovery::Archive(worktree(), vec![]);
        assert!(recreate.asks_first() && archive.asks_first());
    }

    #[gpui::test]
    fn a_removed_checkout_with_a_snapshot_offers_its_restore(cx: &mut gpui::TestAppContext) {
        let (shell, mut cx) = mount(cx);
        let cx = &mut cx;
        let hub = cx.update(|_, cx| SyncHub::global(cx));
        let mut rows = rows(1, 0);
        let mut id = None;
        for row in &mut rows {
            if let Row::Session(s) = row {
                s.cwd = "/gone".into();
                s.project = None;
                s.status = SessionStatus::Idle {};
                id.get_or_insert(s.id);
            }
        }
        let id = id.unwrap();
        let Row::Project(p) = &mut rows[0] else {
            unreachable!()
        };
        let project = p.id.clone();
        p.former.push(FormerCheckout {
            path: "/gone".into(),
            branch: Some("topic".into()),
            available: false,
            removed: true,
            can_recreate: false,
            snapshot: Some("refs/chasm/removed/topic-1".into()),
            sessions: vec![id],
        });
        let workspace = crate::shell::tests::workspace_events(cx, 0, vec![]);
        hub.update(cx, |hub, cx| {
            let handle = hub.handle(&Topic::Index {}).unwrap();
            hub.apply_events(index_events(handle, true, 0, rows), cx);
            hub.apply_events(workspace, cx);
        });
        cx.run_until_parked_with_frame();
        shell.update(cx, |shell, cx| {
            shell.show(Selection::Agent(id), cx);
            let worktree = WorktreeRef {
                project,
                path: "/gone".into(),
            };
            assert_eq!(
                shell.recovery_options(cx),
                [Recovery::Restore(
                    worktree,
                    "refs/chasm/removed/topic-1".into()
                )]
            );
        });
    }

    #[gpui::test]
    fn former_checkout_archives_only_the_eligible_subset(cx: &mut gpui::TestAppContext) {
        let (shell, mut cx) = mount(cx);
        let cx = &mut cx;
        let hub = cx.update(|_, cx| SyncHub::global(cx));
        let mut rows = rows(2, 0);
        let mut ids = Vec::new();
        for row in &mut rows {
            if let Row::Session(s) = row {
                s.cwd = "/gone".into();
                s.project = None;
                s.status = match ids.len() {
                    0 => SessionStatus::Blocked {},
                    1 => SessionStatus::New {},
                    _ => SessionStatus::Idle {},
                };
                ids.push(s.id);
            }
        }
        let Row::Project(p) = &mut rows[0] else {
            unreachable!()
        };
        p.former.push(FormerCheckout {
            path: "/gone".into(),
            branch: None,
            available: false,
            removed: false,
            can_recreate: false,
            snapshot: None,
            sessions: ids.clone(),
        });
        let workspace = crate::shell::tests::workspace_events(cx, 0, vec![]);
        hub.update(cx, |hub, cx| {
            let handle = hub.handle(&Topic::Index {}).unwrap();
            hub.apply_events(index_events(handle, true, 0, rows), cx);
            hub.apply_events(workspace, cx);
        });
        cx.run_until_parked_with_frame();
        shell.update(cx, |shell, cx| {
            shell.show(Selection::Agent(ids[0]), cx);
            let options = shell.recovery_options(cx);
            let [Recovery::Archive(_, eligible)] = options.as_slice() else {
                panic!("expected only archive")
            };
            assert_eq!(eligible, &ids[2..]);
        });
    }
}
