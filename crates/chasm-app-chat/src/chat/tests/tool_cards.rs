use super::*;

#[test]
fn command_output_stays_neutral_on_failure() {
    use crate::chat::rows::ToolState;
    use chasm_model::ToolKind;

    assert!(!ToolState::Failed.tint_output_as_error(ToolKind::Bash));
    assert!(ToolState::Failed.tint_output_as_error(ToolKind::Read));
    assert!(!ToolState::Done.tint_output_as_error(ToolKind::Read));
}

/// All of a long command can be read in its card's well, while it runs and
/// after, by wheel notches and by a trackpad's gesture, wherever in the
/// well the pointer is; past its end a new gesture moves the transcript.
#[gpui::test]
fn a_long_command_scrolls_in_its_well(cx: &mut TestAppContext) {
    use chasm_model::{ItemStatus, ToolKind, ToolOutcome, ToolResult};
    use gpui::TouchPhase::{Ended, Moved, Started};
    let (chats, mut cx) = mount_split(cx);
    let cx = &mut cx;
    serve_live(cx, (1..=3).map(|n| (n, live(1, ""))).collect(), 0);
    let chat = chats[0].clone();
    let command: String = (1..=50).map(|n| format!("echo {n}\n")).collect();
    let bash = |n: u64, output: Option<&str>| {
        let status = if output.is_some() {
            ItemStatus::Complete
        } else {
            ItemStatus::Streaming
        };
        let mut row = reply(n, "", status);
        row.item.body = ItemBody::ToolCall {
            tool: ToolKind::Bash,
            name: "Bash".into(),
            input: serde_json::json!({ "command": command }),
            result: output.map(|output| ToolResult {
                outcome: ToolOutcome::Success,
                preview: output.into(),
                full: None,
                patch: Vec::new(),
                exit_code: Some(0),
                images: Vec::new(),
            }),
            ended_ms: None,
            live_tail: None,
        };
        row
    };
    for (seq, output) in [(1, None), (2, Some("")), (3, Some("done\n"))] {
        let call = bash(1, output);
        let key = RowKey::Run(ScopeId::Main {}, call.item.id.clone());
        // Enough after it that the transcript scrolls.
        let rows = std::iter::once(call)
            .chain((2..40).map(|n| reply(n, "after", ItemStatus::Complete)))
            .collect();
        serve_timeline(cx, seq, rows);
        if seq == 1 {
            chat.update(cx, |chat, cx| chat.toggle(key.clone(), cx));
        }
        scroll_to_top(&chat, cx);
        find::tests::frames(cx);
        let well = chat.read_with(cx, |chat, _| {
            chat.wells[&(key.clone(), rows::Well::Input)].clone()
        });
        let max = well.max_offset().y;
        // Fifty lines, far more than the well is tall.
        assert!(max > well.bounds().size.height, "{output:?}: {max:?}");
        let bounds = well.bounds();
        let send = |cx: &mut VisualTestContext, position, delta, touch_phase| {
            cx.simulate_event(gpui::ScrollEvent {
                position,
                delta,
                touch_phase,
                ..Default::default()
            });
            find::tests::frames(cx);
        };
        let pixels = |dy: f32| gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(dy)));
        let copy = cx.debug_bounds("copy-input").expect("copy-input").center();
        let dollar = bounds.origin + gpui::point(px(12.), px(14.));
        for at in [bounds.center(), dollar, copy] {
            well.set_offset(gpui::Point::default());
            find::tests::frames(cx);
            let notch = gpui::ScrollDelta::Lines(gpui::point(0., -3.));
            send(cx, at, notch, Moved);
            let notched = well.offset().y;
            assert!(notched < px(0.), "{output:?}: no notch at {at:?}");
            send(cx, at, pixels(0.), Started);
            send(cx, at, pixels(-40.), Moved);
            assert_eq!(well.offset().y, notched - px(40.), "{output:?}: {at:?}");
            send(cx, at, pixels(-10000.), Moved);
            send(cx, at, pixels(0.), Ended);
            assert_eq!(well.offset().y, -max);
        }
        let top = |cx: &mut VisualTestContext| {
            chat.read_with(cx, |chat, _| {
                format!("{:?}", chat.list.logical_scroll_top())
            })
        };
        let before = top(cx);
        send(cx, bounds.center(), pixels(0.), Started);
        send(cx, bounds.center(), pixels(-60.), Moved);
        send(cx, bounds.center(), pixels(0.), Ended);
        assert_ne!(top(cx), before, "{output:?}: the transcript didn't scroll");
    }
}

/// What each kind of tool card draws as selectable paragraphs is what
/// find searches: the same keys, with the same text, as
/// [`ChatView::tool_paragraphs`] numbers them, bar a diff's rows.
#[gpui::test]
fn tool_cards_draw_the_paragraphs_find_searches(cx: &mut TestAppContext) {
    use chasm_model::{ItemStatus, ToolKind, ToolOutcome, ToolResult};
    use std::collections::BTreeMap;
    let result = |outcome, preview: &str| {
        Some(ToolResult {
            outcome,
            preview: preview.into(),
            full: None,
            patch: Vec::new(),
            exit_code: None,
            images: Vec::new(),
        })
    };
    let ok = |preview: &str| result(ToolOutcome::Success, preview);
    let apply_patch = chasm_codex::tools::call(&serde_json::json!({"type":"fileChange","changes":[
        {"path":"src/a.rs","kind":{"type":"update"}},
        {"path":"tests/a.rs","kind":{"type":"add"}}
    ]}))
    .unwrap();
    let edit = serde_json::json!({
        "file_path": "src/lib.rs",
        "old_string": "let a = 1;\nlet b = 2;",
        "new_string": "let a = 1;\nlet b = 3;\nlet c = 4;",
    });
    let call = |tool, name: &str, input, result| ItemBody::ToolCall {
        tool,
        name: name.into(),
        input,
        result,
        ended_ms: None,
        live_tail: None,
    };
    let bash = |command: &str| serde_json::json!({"command": command});
    let mut running = call(ToolKind::Bash, "Bash", bash("make"), None);
    if let ItemBody::ToolCall { live_tail, .. } = &mut running {
        *live_tail = Some("building\nlinking".into());
    }
    let questions = serde_json::json!({"questions": [
        {"question": "Which one?", "options": ["a", "b"]},
        {"question": "And then?", "options": [{"label": "c"}]},
    ]});
    let search = serde_json::json!({"query": "zebra", "limit": 3});
    let nested = serde_json::json!({"nested": {"a": [1, 2]}});
    let patched = ok("src/a.rs\ntests/a.rs");
    let failed = result(ToolOutcome::Error, "no such string");
    #[rustfmt::skip]
    let calls = [
        ("bash", call(ToolKind::Bash, "Bash", bash("ls\necho hi"), ok("one\ntwo"))),
        ("bash that printed nothing", call(ToolKind::Bash, "Bash", bash("true"), ok(""))),
        ("mcp", call(ToolKind::Mcp, "mcp__test__search", search, ok("found it"))),
        ("question", call(ToolKind::Other, "AskUserQuestion", questions, ok("a"))),
        ("json input", call(ToolKind::Other, "Custom", nested, ok("done"))),
        ("apply_patch", call(apply_patch.kind, &apply_patch.name, apply_patch.input, patched)),
        ("edit", call(ToolKind::Edit, "Edit", edit.clone(), ok("edited"))),
        ("failed edit", call(ToolKind::Edit, "Edit", edit, failed)),
        ("running", running),
    ];
    let (chats, mut cx) = mount_split(cx);
    let cx = &mut cx;
    serve_live(cx, (1..=3).map(|n| (n, live(1, ""))).collect(), 0);
    let chat = chats[0].clone();
    for (round, (what, body)) in calls.into_iter().enumerate() {
        let ItemBody::ToolCall {
            tool,
            name,
            input,
            result,
            live_tail,
            ..
        } = body.clone()
        else {
            unreachable!()
        };
        for (layout, under_run) in [false, true].into_iter().enumerate() {
            // Each snapshot is a subscription of its own.
            let sub = 300 + (round * 2 + layout) as u32;
            let mut row = reply(1, "", ItemStatus::Complete);
            row.item.id = chasm_model::ItemId::user("call");
            row.item.body = body.clone();
            let id = row.item.id.clone();
            let mut rows = vec![row.clone()];
            // A lone call is the run's inline card; with another, the
            // open run draws each on a row of its own.
            let key = if under_run {
                RowKey::Run(ScopeId::Main {}, id.clone())
            } else {
                let mut other = reply(2, "", ItemStatus::Complete);
                other.item.id = chasm_model::ItemId::user("other");
                other.item.body = ItemBody::ToolCall {
                    tool: ToolKind::Bash,
                    name: "Bash".into(),
                    input: serde_json::json!({"command": "pwd"}),
                    result: ok("/"),
                    ended_ms: None,
                    live_tail: None,
                };
                rows.push(other);
                RowKey::Item(ScopeId::Main {}, id.clone())
            };
            serve_scope(cx, 1, ScopeId::Main {}, sub, rows);
            // A command that printed nothing has no card to open.
            let open_ok =
                !(tool == ToolKind::Bash && result.as_ref().is_some_and(|r| r.preview.is_empty()));
            // Open them, if an earlier call hasn't left them so.
            let open = |key: RowKey, cx: &mut VisualTestContext| {
                chat.update(cx, |chat, cx| {
                    if !chat.model.is_open(&key) {
                        chat.toggle(key, cx);
                    }
                })
            };
            if !under_run {
                open(RowKey::Run(ScopeId::Main {}, id.clone()), cx);
            }
            if open_ok {
                open(key.clone(), cx);
            }
            find::tests::frames(cx);
            cx.update(|window, _| window.refresh());
            find::tests::frames(cx);

            let label = format!(
                "{what} ({})",
                if under_run { "under a run" } else { "own row" }
            );
            let (drawn, expected) = chat.update(cx, |chat, cx| {
                let ix = chat
                    .rows
                    .iter()
                    .position(|row| row.key == key)
                    .unwrap_or_else(|| panic!("{label}: no row"));
                let body = chat.select_at(ix, 0).key.0;
                let drawn: BTreeMap<usize, String> = chat
                    .selection
                    .read(cx)
                    .paragraphs()
                    .filter(|((b, _), _)| *b == body)
                    .map(|((_, n), text)| (n, text.to_owned()))
                    .collect();
                let item = &row.item;
                let state = chat.call_state(item.status, result.as_ref());
                let edit = diff::Edit {
                    id: &item.id,
                    cumulative: None,
                    rev: row.rev,
                    tool,
                    input: &input,
                    result: result.as_ref(),
                };
                let (paras, _) = chat.tool_paragraphs(
                    &name,
                    &edit,
                    state,
                    live_tail.as_deref(),
                    matches!(key, RowKey::Run(..)),
                );
                let mut expected: BTreeMap<usize, Option<String>> = paras
                    .into_iter()
                    .map(|(n, _, text)| (n, Some(text)))
                    .collect();
                // The diff's rows aren't in `tool_paragraphs`.
                if matches!(tool, ToolKind::Edit | ToolKind::Write)
                    && let Some(rows) = chat
                        .diffs
                        .counts(&edit)
                        .map(|_| chat.diffs.row_count(&edit))
                {
                    for n in 2..2 + rows {
                        expected.entry(n).or_insert(None);
                    }
                }
                (drawn, expected)
            });
            assert!(!drawn.is_empty(), "{label}: nothing was drawn");
            assert_eq!(
                drawn.keys().collect::<Vec<_>>(),
                expected.keys().collect::<Vec<_>>(),
                "{label}: keys differ: {drawn:?} vs {expected:?}"
            );
            for (n, text) in &expected {
                if let Some(text) = text {
                    assert_eq!(&drawn[n], text, "{label}: paragraph {n}");
                }
            }
        }
    }
}

/// Has chasmd say whether devices are turned on.
fn serve_devices(enabled: bool, sub: u32, cx: &mut VisualTestContext) {
    use chasm_client::Event;
    use chasm_protocol::{DevicesSnapshot, ServerMsg, SubId, Topic, TopicSnapshot};
    let hub = cx.update(|_, cx| SyncHub::global(cx));
    hub.update(cx, |hub, cx| {
        let handle = hub.handle(&Topic::Devices {}).unwrap();
        let sub = SubId(sub);
        let snapshot = Box::new(DevicesSnapshot {
            enabled,
            ..DevicesSnapshot::default()
        });
        let msg = ServerMsg::Snapshot {
            sub,
            seq: 0,
            body: TopicSnapshot::Devices { snapshot },
        };
        let events = vec![
            Event::Resubscribed { handle, sub },
            Event::Topic { handle, msg },
        ];
        hub.apply_events(events, cx);
    });
    find::tests::frames(cx);
}

/// A command that used the device, and the reply that ends its turn.
fn tapped_and_told() -> (chasm_protocol::TimelineRow, chasm_protocol::TimelineRow) {
    use chasm_model::{ToolKind, ToolOutcome, ToolResult};
    let mut call = reply(1, "", chasm_model::ItemStatus::Complete);
    call.item.body = ItemBody::ToolCall {
        tool: ToolKind::Bash,
        name: "Bash".into(),
        input: serde_json::json!({ "command": "chasm device tap e12" }),
        result: Some(ToolResult {
            outcome: ToolOutcome::Success,
            preview: "[device] Tapped \"Save\".\n".into(),
            full: None,
            patch: Vec::new(),
            exit_code: None,
            images: Vec::new(),
        }),
        ended_ms: Some(1000),
        live_tail: None,
    };
    let mut last = reply(2, "Saved it.", chasm_model::ItemStatus::Complete);
    let turn = Some(chasm_model::TurnId {
        run: chasm_model::RunSeq(1),
        n: 1,
    });
    (call.item.turn, last.item.turn) = (turn, turn);
    (call, last)
}

/// The devices of this machine are none of a server's: a chat there shows
/// what its commands printed, and leads nowhere.
#[gpui::test]
fn a_chat_on_a_server_leads_to_no_device_here(cx: &mut TestAppContext) {
    let (call, last) = tapped_and_told();
    let (run, said) = (call.item.id.clone(), last.item.clone());
    let (there, mut cx) = super::remote_files::fixture_with(live(1, ""), vec![call, last], cx);
    let cx = &mut cx;
    // Something else here follows them, and they are on.
    let hub = cx.update(|_, cx| SyncHub::global(cx));
    let _here = hub.update(cx, |hub, cx| {
        hub.acquire(chasm_protocol::Topic::Devices {}, cx)
    });
    serve_devices(true, 9100, cx);
    there.chat.update(cx, |chat, cx| {
        chat.toggle(RowKey::Run(ScopeId::Main {}, run), cx)
    });
    find::tests::frames(cx);
    let moment = (there.chat).read_with(cx, |chat, cx| chat.device_moment(&said, cx));
    assert_eq!(moment, None);
    assert!(cx.debug_bounds("device-result").is_none());
}
