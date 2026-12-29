use chasm_protocol::layout::{WorkspaceSelection, WorktreeLayout};
use chasm_protocol::{DaemonPhase, DaemonRow, SessionStatus, TerminalKind};
use gpui::{TestAppContext, VisualTestContext};

use super::super::sidebar_view::tests::{index_events, mount};
use super::super::tests::{ack, id, last_acted, serve_chats, workspace_events_for_profile};
use super::super::worktree_tests::done;
use super::super::*;
use super::Destination;
use crate::chooser::{Chooser, Target};
use crate::fixtures::{of, profile_row, project, session, terminal, worktree};

fn start(cx: &mut TestAppContext) -> (Entity<Shell>, VisualTestContext) {
    cx.update(chasm_ui::theme::init);
    let (shell, mut window_cx) = mount(cx);
    let cx = &mut window_cx;
    let hub = cx.update(|_, cx| {
        crate::keymap::apply(&Keymap::default(), cx);
        SyncHub::global(cx)
    });
    let rows = vec![
        project("p", "One", "/p"),
        worktree("p", "/p", Some("main"), true),
        worktree("p", "/branch", Some("branch"), false),
        project("q", "Two", "/q"),
        worktree("q", "/q", Some("main"), true),
        session(1, "/p", Some("p"), SessionStatus::Idle {}),
        terminal(2, "p", "/branch", TerminalKind::Shell),
        session(3, "/q", Some("q"), SessionStatus::Idle {}),
        session(4, "/branch", Some("p"), SessionStatus::Idle {}),
    ];
    hub.update(cx, |hub, cx| {
        let index = hub.handle(&Topic::Index {}).unwrap();
        hub.apply_events(index_events(index, true, 0, rows), cx);
    });
    for at in 1..=3 {
        publish(cx, at, true);
    }
    (shell, window_cx)
}

// The terminal and chat 4 share a worktree. The terminal changes
// windows after its first visit, and can close while its row remains.
fn publish(cx: &mut VisualTestContext, at: u8, open: bool) {
    publish_for(cx, at, open, None);
}

fn publish_for(cx: &mut VisualTestContext, at: u8, open: bool, profile: Option<String>) {
    let hub = cx.update(|_, cx| SyncHub::global(cx));
    let seq = hub.read_with(cx, |hub, _| {
        hub.state()
            .snapshots(hub.handle(&Topic::Workspace {}).unwrap())
    });
    let rev = LayoutRev(seq + 1);
    let mut rows = vec![];
    for (n, project, path) in [(1, "p", "/p"), (2, "p", "/branch"), (3, "q", "/q")] {
        let w = WorktreeRef {
            project: ProjectId(project.into()),
            path: path.into(),
        };
        if n == at || (n == 2 && matches!(at, 4 | 5)) {
            rows.push(Row::WorkspaceSelection(WorkspaceSelection {
                rev,
                worktree: Some(w.clone()),
            }));
        }
        let mut layout = WorktreeLayout::new(w, rev);
        if n == 2 {
            layout
                .open_window(id(4), id(14), Binding::Agent { session: id(4) }, None, true)
                .unwrap();
            if at == 5 {
                use chasm_protocol::layout::{Axis, Side};
                layout
                    .split_background(
                        id(4),
                        id(14),
                        id(15),
                        id(16),
                        Binding::Terminal { terminal: id(102) },
                        Axis::LeftRight,
                        Side::After,
                    )
                    .unwrap();
            } else if open {
                let window = if seq <= 1 { 2 } else { 5 };
                layout
                    .open_window(
                        id(window),
                        id(window + 10),
                        Binding::Terminal { terminal: id(102) },
                        None,
                        at == 2,
                    )
                    .unwrap();
            }
        } else {
            layout
                .open_window(
                    id(n),
                    id(n + 10),
                    Binding::Agent { session: id(n) },
                    None,
                    true,
                )
                .unwrap();
        }
        rows.push(Row::WorktreeLayout(layout));
    }
    let events = workspace_events_for_profile(cx, seq, rows, profile);
    hub.update(cx, |hub, cx| hub.apply_events(events, cx));
    cx.run_until_parked_with_frame();
    serve_chats(cx);
}

fn step(cx: &mut VisualTestContext, key: &str, at: u8, open: bool) {
    step_in(cx, key, at, open, None);
}

fn step_in(cx: &mut VisualTestContext, key: &str, at: u8, open: bool, profile: Option<&str>) {
    let hub = cx.update(|_, cx| SyncHub::global(cx));
    let before = hub.read_with(cx, |hub, _| hub.acted().len());
    cx.simulate_keystrokes(key);
    let actions = acted_since(cx, before);
    settle(cx, &actions, at, open, profile);
}

/// Answers the pane and worktree selections that show `at`, and nothing
/// else, as chasmd would.
fn settle(
    cx: &mut VisualTestContext,
    actions: &[(ActionId, Action)],
    at: u8,
    open: bool,
    profile: Option<&str>,
) {
    let publish = |cx: &mut VisualTestContext, at| {
        publish_for(cx, at, open, profile.map(str::to_owned));
    };
    let window = if at == 2 { 5 } else { at };
    let [
        (
            pane_id,
            Action::Layout(LayoutAction::SelectPane {
                window: tab, pane, ..
            }),
        ),
        (worktree_id, Action::Layout(LayoutAction::SelectWorktree { worktree, .. })),
    ] = actions
    else {
        panic!("expected only selection actions, got {actions:?}");
    };
    assert_eq!((*tab, *pane), (id(window), id(window + 10)));
    assert_eq!(
        worktree.path,
        match at {
            1 => "/p",
            2 | 4 => "/branch",
            _ => "/q",
        }
    );
    let done = ActResult::Done {
        created: None,
        draft_rev: None,
    };
    if at == 2 {
        // The worktree selection arrives before its requested pane.
        publish(cx, 4);
    }
    ack(cx, *worktree_id, done.clone());
    publish(cx, at);
    ack(cx, *pane_id, done);
}

const BACK: &str = chasm_editor::by_platform!("cmd-[", "ctrl-pageup");
const FORWARD: &str = chasm_editor::by_platform!("cmd-]", "ctrl-pagedown");

#[gpui::test]
fn secondary_click_mentions_main_and_linked_checkouts_in_the_current_chat(cx: &mut TestAppContext) {
    let (shell, mut cx) = start(cx);
    let cx = &mut cx;
    let chat = shell.read_with(cx, |shell, _| shell.selected_chat().unwrap().clone());
    cx.simulate_input("compare!");
    cx.simulate_keystrokes("left");
    let secondary = cx.update(|_, cx| gpui::Modifiers::secondary_key(cx));
    for row in ["worktree-/p", "worktree-/branch"] {
        let at = cx.debug_bounds(row).unwrap().center();
        cx.simulate_click(at, secondary);
        cx.run_until_parked_with_frame();
    }
    cx.simulate_input("here");
    assert!(
        last_acted(cx, |a| matches!(
            a,
            Action::Layout(LayoutAction::SelectWorktree { .. })
        ))
        .is_none()
    );
    shell.read_with(cx, |shell, cx| {
        assert_eq!(shell.selected_chat(), Some(&chat));
        let editor = chat.read(cx).composer_editor().read(cx);
        assert_eq!(editor.chips().len(), 2);
        assert_eq!(
            editor.text(),
            concat!(
                r#"compare @worktree:{"project":"One","branch":"main","path":"/p"} "#,
                r#"@worktree:{"project":"One","branch":"branch","path":"/branch"} here!"#,
            )
        );
    });
}

#[gpui::test]
fn navigation_keys_retrace_chats_and_terminals_across_projects(cx: &mut TestAppContext) {
    let (shell, mut cx) = start(cx);
    let cx = &mut cx;
    shell.update_in(cx, |shell, window, cx| {
        assert!(
            shell
                .selected_chat()
                .unwrap()
                .read(cx)
                .composer_focus(cx)
                .unwrap()
                .is_focused(window)
        );
    });
    step(cx, BACK, 2, true);
    shell.update_in(cx, |shell, window, cx| {
        assert!(shell.terminal_focused(window, cx))
    });
    step(cx, BACK, 1, true);
    step(cx, FORWARD, 2, true);
    step(cx, FORWARD, 3, true);
    step(cx, BACK, 2, true);
    publish(cx, 4, true);
    shell.read_with(cx, |shell, cx| {
        assert!(shell.navigation_target(true, cx).is_none())
    });
}

#[gpui::test]
fn closed_terminal_is_skipped_in_both_directions(cx: &mut TestAppContext) {
    let (_shell, mut cx) = start(cx);
    let cx = &mut cx;
    publish(cx, 3, false);
    step(cx, BACK, 1, false);
    step(cx, FORWARD, 3, false);
}

#[gpui::test]
fn repeated_back_steps_from_the_pending_target(cx: &mut TestAppContext) {
    let (shell, mut cx) = start(cx);
    let cx = &mut cx;
    cx.simulate_keystrokes(BACK);
    cx.simulate_keystrokes(BACK);
    publish(cx, 2, true);
    shell.read_with(cx, |shell, cx| {
        assert!(shell.navigation_target(false, cx).is_none());
        let (_, place) = shell.navigation_target(true, cx).unwrap();
        assert_eq!(placed(place).shows, Selection::Terminal(id(102)));
    });
    finish(
        cx,
        |l| matches!(l, LayoutAction::SelectPane {window,..} if *window == id(5)),
    );
    finish(cx, |l| matches!(l, LayoutAction::SelectWorktree { .. }));
    publish(cx, 1, true);
    finish(
        cx,
        |l| matches!(l, LayoutAction::SelectPane {window,..} if *window == id(1)),
    );
    finish(cx, |l| matches!(l, LayoutAction::SelectWorktree { .. }));
    step(cx, FORWARD, 2, true);
    step(cx, FORWARD, 3, true);
}

#[gpui::test]
fn profile_jump_skips_the_profiles_initial_selection(cx: &mut TestAppContext) {
    let (shell, mut cx) = start(cx);
    let cx = &mut cx;
    shell.update(cx, |shell, _| {
        let all = Rc::make_mut(&mut shell.all);
        all.profiles = vec![profile_row("work", "Work"), profile_row("home", "Home")];
        all.projects
            .iter_mut()
            .find(|p| p.id.0 == "p")
            .unwrap()
            .profile = Some("home".into());
    });
    publish_for(cx, 3, true, Some("work".into()));
    shell.update(cx, |shell, cx| shell.show(Selection::Terminal(id(102)), cx));
    publish_for(cx, 1, true, Some("home".into()));
    publish_for(cx, 2, true, Some("home".into()));
    finish(cx, |l| matches!(l, LayoutAction::SelectPane { .. }));
    finish(cx, |l| matches!(l, LayoutAction::SelectWorktree { .. }));
    shell.read_with(cx, |shell, cx| {
        assert_eq!(shell.selected(), Some(Selection::Terminal(id(102))));
        // Back returns to the chat the jump left, not to the chat the
        // profile showed before the terminal did.
        let (_, to) = shell.navigation_target(false, cx).unwrap();
        assert!(matches!(to, Destination::Place(p) if p.shows == Selection::Agent(id(3))));
    });
}

/// Home holds project p, with chats 1 and 4 and the terminal; work holds
/// project q and chat 3. The window shows chat 1, then the terminal, in
/// home.
fn two_profiles(cx: &mut TestAppContext) -> (Entity<Shell>, VisualTestContext) {
    cx.update(chasm_ui::theme::init);
    let (shell, mut window_cx) = mount(cx);
    let cx = &mut window_cx;
    let hub = cx.update(|_, cx| {
        crate::keymap::apply(&Keymap::default(), cx);
        SyncHub::global(cx)
    });
    let rows = vec![
        Row::Daemon(DaemonRow {
            profiles: vec![profile_row("work", "Work"), profile_row("home", "Home")],
            phase: DaemonPhase::Ready {},
            harnesses: vec![],
            usage: vec![],
            plugin_problem: None,
            disk_full: false,
        }),
        of("home", project("p", "One", "/p")),
        worktree("p", "/p", Some("main"), true),
        worktree("p", "/branch", Some("branch"), false),
        of("work", project("q", "Two", "/q")),
        worktree("q", "/q", Some("main"), true),
        of("home", session(1, "/p", Some("p"), SessionStatus::Idle {})),
        terminal(2, "p", "/branch", TerminalKind::Shell),
        of("work", session(3, "/q", Some("q"), SessionStatus::Idle {})),
        of(
            "home",
            session(4, "/branch", Some("p"), SessionStatus::Idle {}),
        ),
    ];
    hub.update(cx, |hub, cx| {
        let index = hub.handle(&Topic::Index {}).unwrap();
        hub.apply_events(index_events(index, true, 0, rows), cx);
    });
    publish_for(cx, 1, true, Some("home".into()));
    publish_for(cx, 2, true, Some("home".into()));
    (shell, window_cx)
}

/// Switches profile as the profile switcher does, chasmd then showing
/// that profile's own selection, `at`.
fn switch(shell: &Entity<Shell>, cx: &mut VisualTestContext, profile: &str, at: u8) {
    shell.update(cx, |shell, cx| assert!(shell.switch_profile(profile, cx)));
    let (action, _) = last_acted(cx, |a| matches!(a, Action::SetActiveProfile { .. })).unwrap();
    publish_for(cx, at, true, Some(profile.into()));
    ack(
        cx,
        action,
        ActResult::Done {
            created: None,
            draft_rev: None,
        },
    );
}

/// Two fingers at `at` move `(dx, dy)`, a while after what they did last.
fn scroll_xy(
    cx: &mut VisualTestContext,
    at: gpui::Point<Pixels>,
    dx: f32,
    dy: f32,
    touch_phase: gpui::TouchPhase,
) {
    cx.advance_clock(std::time::Duration::from_millis(100));
    cx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(dx), px(dy))),
        touch_phase,
        ..Default::default()
    });
    cx.run_until_parked_with_frame();
}

/// Two fingers at `at` move `dx` sideways, a while after what they did last.
fn scroll(
    cx: &mut VisualTestContext,
    at: gpui::Point<Pixels>,
    dx: f32,
    touch_phase: gpui::TouchPhase,
) {
    scroll_xy(cx, at, dx, 0., touch_phase);
}

fn swipe(cx: &mut VisualTestContext, at: gpui::Point<Pixels>, dx: f32) {
    scroll(cx, at, 0., gpui::TouchPhase::Started);
    scroll(cx, at, dx, gpui::TouchPhase::Moved);
    scroll(cx, at, 0., gpui::TouchPhase::Ended);
}

/// The switch last asked of chasmd, which is to `to`.
fn asked_for(cx: &mut VisualTestContext, to: &str) -> ActionId {
    let (action, asked) = last_acted(cx, |a| matches!(a, Action::SetActiveProfile { .. })).unwrap();
    assert!(matches!(asked, Action::SetActiveProfile { profile } if profile == to));
    action
}

/// Swipes from home to work, before it in the config. Returns the switch
/// it asks chasmd for, which its page waits for.
fn swipe_to_work(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> ActionId {
    let at = cx.debug_bounds("sidebar-page-home").unwrap().center();
    swipe(cx, at, 200.);
    draw_frames(cx);
    let (offset, beside) = page_at(shell, cx);
    assert!(offset > 300. && beside.as_deref() == Some("work"));
    asked_for(cx, "work")
}

/// How far the sidebar's page is off its place, and whose is beside it.
fn page_at(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> (f32, Option<String>) {
    shell.read_with(cx, |shell, cx| {
        let (at, beside) = shell.sidebar.as_ref().unwrap().0.read(cx).page_at();
        (at, beside.map(str::to_owned))
    })
}

/// Draws frames until none is asked for.
fn draw_frames(cx: &mut VisualTestContext) {
    for _ in 0..200 {
        cx.run_until_parked_with_frame();
        cx.advance_clock(std::time::Duration::from_millis(16));
        if !cx.run_frame() {
            return;
        }
    }
    panic!("it never settles");
}

#[gpui::test]
fn a_swipe_over_the_sidebar_switches_profile(cx: &mut TestAppContext) {
    let (shell, mut cx) = two_profiles(cx);
    let cx = &mut cx;
    let at = cx.debug_bounds("sidebar-page-home").unwrap().center();
    let to_work = swipe_to_work(&shell, cx);
    // No other starts while the switch is on its way.
    swipe(cx, at, -200.);
    assert_eq!(asked_for(cx, "work"), to_work);
    assert!(page_at(&shell, cx).0 > 300.);
    publish_for(cx, 3, true, Some("work".into()));
    ack(cx, to_work, done(None));
    draw_frames(cx);
    assert_eq!(page_at(&shell, cx), (0., None));
    shows(&shell, cx, "work", Selection::Agent(id(3)));

    // The other way, to the profile after it.
    swipe(cx, at, -200.);
    let to_home = asked_for(cx, "home");
    publish_for(cx, 1, true, Some("home".into()));
    ack(cx, to_home, done(None));
    draw_frames(cx);
    assert_eq!(page_at(&shell, cx), (0., None));
    shows(&shell, cx, "home", Selection::Agent(id(1)));
}

#[gpui::test]
fn a_tall_sidebar_both_swipes_profiles_and_bounces_vertically(cx: &mut TestAppContext) {
    let (shell, mut cx) = two_profiles(cx);
    let cx = &mut cx;
    let hub = cx.update(|_, cx| SyncHub::global(cx));
    // Add enough projects in home to make the sidebar scrollable so ListBounce is active.
    let mut extra = Vec::new();
    for n in 0..12u8 {
        let project_id = format!("extra-{n}");
        let name = format!("Extra {n}");
        let path = format!("/extra-{n}");
        extra.push(of("home", project(&project_id, &name, &path)));
        extra.push(worktree(&project_id, &path, Some("main"), true));
        extra.push(of(
            "home",
            session(20 + n, &path, Some(&project_id), SessionStatus::Idle {}),
        ));
    }
    hub.update(cx, |hub, cx| {
        let index = hub.handle(&Topic::Index {}).unwrap();
        hub.apply_events(index_events(index, false, 1, extra), cx);
    });
    cx.run_until_parked_with_frame();

    let metrics = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |shell, cx| {
            shell.sidebar.as_ref().unwrap().0.read(cx).scroll_metrics()
        })
    };
    let (max_y, _, _) = metrics(cx);
    assert!(max_y > 0., "sidebar should scroll (max_y={max_y})");

    let at = cx.debug_bounds("sidebar-page-home").unwrap().center();
    // Vertical stretch at the top works, and sideways wobble doesn't hijack it.
    scroll_xy(cx, at, 0., 0., gpui::TouchPhase::Started);
    scroll_xy(cx, at, 0., 60., gpui::TouchPhase::Moved);
    assert!(metrics(cx).2 > 0., "vertical stretch should engage");
    scroll_xy(cx, at, 200., 0., gpui::TouchPhase::Moved);
    assert_eq!(page_at(&shell, cx), (0., None));
    scroll_xy(cx, at, 0., 0., gpui::TouchPhase::Ended);
    cx.advance_clock(std::time::Duration::from_secs(2));
    draw_frames(cx);
    assert_eq!(metrics(cx).2, 0., "vertical stretch should return");

    // Vertical scrolling down works too.
    scroll_xy(cx, at, 0., 0., gpui::TouchPhase::Started);
    scroll_xy(cx, at, 0., -80., gpui::TouchPhase::Moved);
    scroll_xy(cx, at, 0., 0., gpui::TouchPhase::Ended);
    assert!(metrics(cx).1 > 0., "sidebar should scroll down");

    // Sideways swipe still switches profile while ListBounce is active.
    let to_work = swipe_to_work(&shell, cx);
    publish_for(cx, 3, true, Some("work".into()));
    ack(cx, to_work, done(None));
    draw_frames(cx);
    assert_eq!(page_at(&shell, cx), (0., None));
    assert_eq!(metrics(cx).2, 0.);
    shows(&shell, cx, "work", Selection::Agent(id(3)));
}

#[gpui::test]
fn the_page_comes_back_from_a_swipe_chasmd_rejects(cx: &mut TestAppContext) {
    let (shell, mut cx) = two_profiles(cx);
    let cx = &mut cx;
    let action = swipe_to_work(&shell, cx);
    let reason = chasm_protocol::Rejection::NotFound {};
    ack(cx, action, ActResult::Rejected { reason });
    draw_frames(cx);
    assert_eq!(page_at(&shell, cx), (0., None));
    shell.read_with(cx, |shell, _| {
        assert_eq!(shell.profile.as_deref(), Some("home"));
        assert!(shell.notice.is_some());
    });
}

/// Another window switched back before chasmd read the profile to show.
#[gpui::test]
fn the_page_comes_back_from_a_swipe_that_lost(cx: &mut TestAppContext) {
    let (shell, mut cx) = two_profiles(cx);
    let cx = &mut cx;
    let action = swipe_to_work(&shell, cx);
    ack(cx, action, done(None));
    draw_frames(cx);
    assert_eq!(page_at(&shell, cx), (0., None));
}

#[gpui::test]
fn another_switch_takes_over_from_a_swipe(cx: &mut TestAppContext) {
    let (shell, mut cx) = two_profiles(cx);
    let cx = &mut cx;
    swipe_to_work(&shell, cx);
    shell.update(cx, |shell, cx| assert!(shell.switch_profile("home", cx)));
    draw_frames(cx);
    assert_eq!(page_at(&shell, cx), (0., None));
}

#[gpui::test]
fn clicking_the_profile_indicator_opens_the_switcher_and_switches_profile(cx: &mut TestAppContext) {
    let (shell, mut cx) = two_profiles(cx);
    let cx = &mut cx;
    let shown = cx.debug_bounds("profile-shown").unwrap().center();
    cx.simulate_click(shown, gpui::Modifiers::none());
    cx.run_until_parked_with_frame();
    assert!(shell.read_with(cx, |shell, _| shell.switcher.is_some()));

    cx.simulate_keystrokes("escape");
    cx.run_until_parked_with_frame();
    assert!(shell.read_with(cx, |shell, _| shell.switcher.is_none()));

    let dot = cx.debug_bounds("profile-dot-work").unwrap().center();
    cx.simulate_click(dot, gpui::Modifiers::none());
    cx.run_until_parked_with_frame();
    asked_for(cx, "work");
}

#[gpui::test]
fn swipe_under_reduce_motion_switches_without_animating(cx: &mut TestAppContext) {
    let (shell, mut cx) = two_profiles(cx);
    let cx = &mut cx;
    cx.update(|_, cx| cx.set_reduce_motion(true));
    draw_frames(cx);
    let rest = cx.debug_bounds("sidebar-page-home").unwrap();
    let at = rest.center();
    scroll(cx, at, 0., gpui::TouchPhase::Started);
    scroll(cx, at, 200., gpui::TouchPhase::Moved);
    assert_eq!(cx.debug_bounds("sidebar-page-home").unwrap(), rest);
    assert!(cx.debug_bounds("sidebar-page-work").is_none());
    scroll(cx, at, 0., gpui::TouchPhase::Ended);
    asked_for(cx, "work");
    assert_eq!(page_at(&shell, cx), (0., None));
}

#[gpui::test]
fn swiping_while_disconnected_springs_back_on_release(cx: &mut TestAppContext) {
    let (shell, mut cx) = two_profiles(cx);
    let cx = &mut cx;
    let hub = cx.update(|_, cx| SyncHub::global(cx));
    let before = hub.read_with(cx, |hub, _| hub.acted().len());
    let lost = chasm_client::Event::State(chasm_client::ConnState::Disconnected);
    hub.update(cx, |hub, cx| hub.apply_events(vec![lost], cx));
    cx.run_until_parked_with_frame();
    let at = cx.debug_bounds("sidebar-page-home").unwrap().center();
    swipe(cx, at, 200.);
    assert!(acted_since(cx, before).is_empty());
    draw_frames(cx);
    assert_eq!(page_at(&shell, cx), (0., None));
    assert!(shell.read_with(cx, |shell, _| shell.hint.is_some()));
}

/// The end of a swipe went missing, and the next scroll is another pane's.
#[gpui::test]
fn a_scroll_outside_the_sidebar_lets_go_of_its_page(cx: &mut TestAppContext) {
    let (shell, mut cx) = two_profiles(cx);
    let cx = &mut cx;
    let hub = cx.update(|_, cx| SyncHub::global(cx));
    let before = hub.read_with(cx, |hub, _| hub.acted().len());
    let page = cx.debug_bounds("sidebar-page-home").unwrap();
    scroll(cx, page.center(), 0., gpui::TouchPhase::Started);
    scroll(cx, page.center(), 120., gpui::TouchPhase::Moved);
    assert_eq!(page_at(&shell, cx), (120., Some("work".into())));
    let outside = gpui::point(page.right() + px(100.), page.center().y);
    swipe(cx, outside, 200.);
    assert!(acted_since(cx, before).is_empty());
    draw_frames(cx);
    assert_eq!(page_at(&shell, cx), (0., None));
}

/// Presses `key`, which switches to `profile`. chasmd shows that profile's
/// own selection, `arrives`, before the window shows the visit, `at`.
fn step_across(
    cx: &mut VisualTestContext,
    key: &str,
    profile: &str,
    arrives: u8,
    at: u8,
    open: bool,
) {
    let hub = cx.update(|_, cx| SyncHub::global(cx));
    let before = hub.read_with(cx, |hub, _| hub.acted().len());
    cx.simulate_keystrokes(key);
    let actions = acted_since(cx, before);
    let [(switch, Action::SetActiveProfile { profile: to })] = actions.as_slice() else {
        panic!("expected only a profile switch, got {actions:?}");
    };
    assert_eq!(to, profile);
    let before = hub.read_with(cx, |hub, _| hub.acted().len());
    publish_for(cx, arrives, open, Some(profile.into()));
    ack(
        cx,
        *switch,
        ActResult::Done {
            created: None,
            draft_rev: None,
        },
    );
    let actions = acted_since(cx, before);
    settle(cx, &actions, at, open, Some(profile));
}

/// The layout actions and profile switches sent since the first
/// `before`, not the stores of what the sidebar shows that go with them.
fn acted_since(cx: &mut VisualTestContext, before: usize) -> Vec<(ActionId, Action)> {
    let hub = cx.update(|_, cx| SyncHub::global(cx));
    hub.read_with(cx, |hub, _| hub.acted()[before..].to_vec())
        .into_iter()
        .filter(|(_, a)| matches!(a, Action::Layout(_) | Action::SetActiveProfile { .. }))
        .collect()
}

fn shows(shell: &Entity<Shell>, cx: &mut VisualTestContext, profile: &str, selection: Selection) {
    shell.read_with(cx, |shell, _| {
        assert_eq!(shell.profile.as_deref(), Some(profile));
        assert_eq!(shell.selected(), Some(selection));
    });
}

#[gpui::test]
fn back_and_forward_follow_a_profile_switch(cx: &mut TestAppContext) {
    let (shell, mut cx) = two_profiles(cx);
    let cx = &mut cx;
    switch(&shell, cx, "work", 3);
    shows(&shell, cx, "work", Selection::Agent(id(3)));
    // Home shows chat 4 when it comes back, which Back doesn't record.
    step_across(cx, BACK, "home", 4, 2, true);
    shows(&shell, cx, "home", Selection::Terminal(id(102)));
    shell.read_with(cx, |shell, cx| {
        let (_, to) = shell.navigation_target(false, cx).unwrap();
        assert!(matches!(to, Destination::Place(p) if p.shows == Selection::Agent(id(1))));
        let (_, to) = shell.navigation_target(true, cx).unwrap();
        assert!(matches!(to, Destination::Profile(p) if p == "work"));
    });
    step_across(cx, FORWARD, "work", 3, 3, true);
    shows(&shell, cx, "work", Selection::Agent(id(3)));
    shell.read_with(cx, |shell, cx| {
        assert!(shell.navigation_target(true, cx).is_none())
    });
    step_across(cx, BACK, "home", 1, 2, true);
    step_in(cx, BACK, 1, true, Some("home"));
    shows(&shell, cx, "home", Selection::Agent(id(1)));
}

#[gpui::test]
fn back_skips_a_pane_closed_in_the_profile_it_returns_to(cx: &mut TestAppContext) {
    let (shell, mut cx) = two_profiles(cx);
    let cx = &mut cx;
    switch(&shell, cx, "work", 3);
    // The terminal's tab closed meanwhile; its row remains.
    step_across(cx, BACK, "home", 4, 1, false);
    shows(&shell, cx, "home", Selection::Agent(id(1)));
    shell.read_with(cx, |shell, cx| {
        assert!(shell.navigation_target(false, cx).is_none());
        let (_, to) = shell.navigation_target(true, cx).unwrap();
        assert!(matches!(to, Destination::Profile(p) if p == "work"));
    });
}

#[gpui::test]
fn back_skips_a_removed_profiles_visits(cx: &mut TestAppContext) {
    let (shell, mut cx) = two_profiles(cx);
    let cx = &mut cx;
    switch(&shell, cx, "work", 3);
    switch(&shell, cx, "home", 4);
    shows(&shell, cx, "home", Selection::Agent(id(4)));
    shell.update(cx, |shell, _| {
        Rc::make_mut(&mut shell.all)
            .profiles
            .retain(|p| p.id != "work");
    });
    step_in(cx, BACK, 2, true, Some("home"));
    step_in(cx, BACK, 1, true, Some("home"));
    step_in(cx, FORWARD, 2, true, Some("home"));
    step_in(cx, FORWARD, 4, true, Some("home"));
}

/// Ctrl+Shift+Space then Ctrl+J, with Shift still down from the prefix.
#[gpui::test]
fn a_modifier_still_held_from_the_prefix_is_ignored(cx: &mut TestAppContext) {
    let (shell, mut cx) = start(cx);
    let cx = &mut cx;
    let yaml = "keys:\n  prefix_key: ctrl-shift-space\n";
    let config = chasm_config::parse(yaml, "", std::path::Path::new("/"))
        .config
        .unwrap();
    let keymap = Keymap::new(&chasm_protocol::Interaction {
        keys: config.keys,
        ..Default::default()
    });
    cx.update(|_, cx| crate::keymap::apply(&keymap, cx));
    shell.update(cx, |shell, _| shell.keymap = keymap.clone());
    let prefix = keymap.prefix_key.clone().unwrap();
    cx.simulate_keystrokes(&format!("{prefix} ctrl-shift-j"));
    assert!(shell.read_with(cx, |shell, _| shell.chooser.is_some()));
}

#[gpui::test]
fn back_after_cycling_panes_before_the_daemon_replies(cx: &mut TestAppContext) {
    let (shell, mut cx) = start(cx);
    let cx = &mut cx;
    publish(cx, 5, true);
    cx.simulate_keystrokes(chasm_editor::by_platform!(
        "alt-cmd-]",
        "ctrl-shift-pagedown"
    ));
    shell.read_with(cx, |shell, cx| {
        assert_eq!(shell.selected(), Some(Selection::Terminal(id(102))));
        let (_, place) = shell.navigation_target(false, cx).unwrap();
        assert_eq!(placed(place).shows, Selection::Agent(id(4)));
    });
}

fn finish(cx: &mut VisualTestContext, matches: impl Fn(&LayoutAction) -> bool) {
    let (action, _) = last_acted(cx, |a| matches!(a, Action::Layout(l) if matches(l))).unwrap();
    ack(
        cx,
        action,
        ActResult::Done {
            created: None,
            draft_rev: None,
        },
    );
}

#[gpui::test]
fn opening_a_shell_skips_the_worktrees_previous_tab(cx: &mut TestAppContext) {
    let (shell, mut cx) = start(cx);
    let cx = &mut cx;
    publish(cx, 3, false);
    shell.update(cx, |shell, cx| {
        shell.new_shell(
            WorktreeRef {
                project: ProjectId("p".into()),
                path: "/branch".into(),
            },
            cx,
        )
    });
    publish(cx, 4, false);
    finish(cx, |l| matches!(l, LayoutAction::SelectWorktree { .. }));
    publish(cx, 2, true);
    finish(cx, |l| matches!(l, LayoutAction::Place { .. }));
    step(cx, BACK, 3, true);
}

#[gpui::test]
fn a_pane_closed_during_back_does_not_add_its_sibling(cx: &mut TestAppContext) {
    let (_shell, mut cx) = start(cx);
    let cx = &mut cx;
    cx.simulate_keystrokes(BACK);
    let (pane, _) = last_acted(cx, |a| {
        matches!(a, Action::Layout(LayoutAction::SelectPane { .. }))
    })
    .unwrap();
    publish(cx, 4, false);
    finish(cx, |l| matches!(l, LayoutAction::SelectWorktree { .. }));
    ack(
        cx,
        pane,
        ActResult::Rejected {
            reason: Rejection::NotFound {},
        },
    );
    let (_, action) = last_acted(cx, |a| {
        matches!(a, Action::Layout(LayoutAction::SelectPane { .. }))
    })
    .unwrap();
    assert!(
        matches!(action, Action::Layout(LayoutAction::SelectPane { window, .. }) if window == id(1))
    );
    publish(cx, 1, false);
    finish(cx, |l| matches!(l, LayoutAction::SelectPane { .. }));
    finish(cx, |l| matches!(l, LayoutAction::SelectWorktree { .. }));
    step(cx, FORWARD, 3, false);
}

fn placed(to: Destination) -> crate::workspace::Place {
    match to {
        Destination::Place(place) => place,
        _ => panic!("expected a pane in the profile shown"),
    }
}

const CHOOSE_WINDOW: &str = chasm_editor::by_platform!("cmd-p", "ctrl-shift-space");

/// What the open window chooser lists, and whether it is every
/// profile's list.
fn chooser_lists(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> (Vec<Target>, bool) {
    shell.read_with(cx, |shell, cx| {
        let open = shell.chooser.as_ref().expect("the chooser is open");
        let chooser = open.view.clone().downcast::<Chooser>().unwrap();
        let chooser = chooser.read(cx);
        (chooser.shown_targets(), chooser.everywhere())
    })
}

#[gpui::test]
fn the_window_chooser_s_key_again_lists_and_reaches_every_profile(cx: &mut TestAppContext) {
    let (shell, mut cx) = two_profiles(cx);
    let cx = &mut cx;
    let home = |path: &str| WorktreeRef {
        project: ProjectId("p".into()),
        path: path.into(),
    };
    let work = WorktreeRef {
        project: ProjectId("q".into()),
        path: "/q".into(),
    };
    cx.simulate_keystrokes(CHOOSE_WINDOW);
    let (local, everywhere) = chooser_lists(&shell, cx);
    assert!(!everywhere);
    assert!(local.contains(&Target::Worktree(home("/p"))));
    assert!(!local.contains(&Target::Worktree(work.clone())));
    // Pressed again, it lists work's windows after home's.
    cx.simulate_keystrokes(CHOOSE_WINDOW);
    let (global, everywhere) = chooser_lists(&shell, cx);
    assert!(everywhere);
    assert_eq!(global[..local.len()], local[..]);
    assert_eq!(
        global[local.len()..],
        [
            Target::Worktree(work.clone()),
            Target::Tab(work.clone(), id(3))
        ]
    );
    // And once more, home's alone.
    cx.simulate_keystrokes(CHOOSE_WINDOW);
    assert_eq!(chooser_lists(&shell, cx), (local, false));
    cx.simulate_keystrokes(CHOOSE_WINDOW);
    // A search finds work's tab, by its project's name.
    cx.simulate_input("two");
    let (found, _) = chooser_lists(&shell, cx);
    assert_eq!(found[1], Target::Tab(work.clone(), id(3)));
    // Choosing it switches to work, then shows the tab.
    let hub = cx.update(|_, cx| SyncHub::global(cx));
    let before = hub.read_with(cx, |hub, _| hub.acted().len());
    cx.simulate_keystrokes("down enter");
    let actions = acted_since(cx, before);
    let [(switch, Action::SetActiveProfile { profile })] = actions.as_slice() else {
        panic!("expected only a profile switch, got {actions:?}");
    };
    assert_eq!(profile, "work");
    shell.read_with(cx, |shell, _| assert!(shell.chooser.is_none()));
    let before = hub.read_with(cx, |hub, _| hub.acted().len());
    publish_for(cx, 3, true, Some("work".into()));
    ack(
        cx,
        *switch,
        ActResult::Done {
            created: None,
            draft_rev: None,
        },
    );
    let actions = acted_since(cx, before);
    let [
        (_, Action::Layout(LayoutAction::SelectTab { target, window })),
        (_, Action::Layout(LayoutAction::SelectWorktree { worktree, .. })),
    ] = actions.as_slice()
    else {
        panic!("expected the tab and its worktree selected, got {actions:?}");
    };
    assert_eq!((&target.worktree, *window), (&work, id(3)));
    assert_eq!(worktree, &work);
}
