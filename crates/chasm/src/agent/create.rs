//! Creating, archiving, handing off, restoring, and resuming agents.

use std::process::ExitCode;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use chasm_client::ctl::{self, Response};
use chasm_model::{Harness, SessionId};
use chasm_protocol::{
    ActResult, Action, BusyReason, Created, FetchBody, FetchReq, ProjectId, Rejection, SendMode,
    WorktreeRef,
};

use super::address::Agent;
use super::remove;
use super::send::{
    SETTLE_WAIT, Sent, confirm_start, interrupt_and_settle, report_sent, send_as, sender_text,
};
use super::{Ctx, Wait, me, rejection, start, wait};

pub(super) fn archive(ctx: &mut Ctx<'_>, agent: &Agent, force: bool) -> Result<()> {
    if force {
        interrupt_and_settle(ctx, agent)?;
    }
    let deadline = Instant::now() + SETTLE_WAIT;
    loop {
        match ctx.chasmd.act(Action::Archive {
            session: agent.id(),
            force: false,
        })? {
            ActResult::Done { .. } => return Ok(()),
            // An interrupted turn's end may not have reached chasmd's
            // check yet.
            ActResult::Rejected {
                reason:
                    Rejection::Busy {
                        reason: BusyReason::Turn {},
                        ..
                    },
            } if force && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(200));
            }
            ActResult::Rejected { reason } => bail!("{}", rejection(&reason)),
        }
    }
}

/// Hands `agent` over to an agent of `to`; the new session. With `force`,
/// a running turn refusing it is interrupted first, and only then.
pub(super) fn handoff(
    ctx: &mut Ctx<'_>,
    agent: &Agent,
    to: Harness,
    force: bool,
) -> Result<SessionId> {
    let mut deadline = None;
    loop {
        match ctx.chasmd.act(Action::HandOver {
            session: agent.id(),
            to,
        })? {
            ActResult::Done {
                created: Some(Created::Session { session }),
                ..
            } => return Ok(session),
            ActResult::Done { created, .. } => bail!(crate::unexpected("result", created)),
            ActResult::Rejected {
                reason:
                    Rejection::Busy {
                        reason: BusyReason::Turn {},
                        ..
                    },
            } if force => match deadline {
                None => {
                    interrupt_and_settle(ctx, agent)?;
                    deadline = Some(Instant::now() + SETTLE_WAIT);
                }
                // An interrupted turn's end may not have reached chasmd's
                // check yet.
                Some(at) if Instant::now() < at => {
                    std::thread::sleep(Duration::from_millis(200));
                }
                Some(_) => bail!("the interrupted turn of {} hasn't ended", agent.address),
            },
            ActResult::Rejected { reason } => bail!("{}", rejection(&reason)),
        }
    }
}

pub(super) fn restore(ctx: &mut Ctx<'_>, agent: &Agent) -> Result<()> {
    let deadline = Instant::now() + SETTLE_WAIT;
    loop {
        match ctx.chasmd.act(Action::Restore {
            session: agent.id(),
        })? {
            ActResult::Done { .. } => return Ok(()),
            ActResult::Rejected {
                reason: Rejection::StopPending {},
            } if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(200)),
            ActResult::Rejected { reason } => bail!("{}", rejection(&reason)),
        }
    }
}

/// How a new agent starts, beside its prompt and where.
pub(super) struct Start {
    pub(super) base: Option<String>,
    /// A pull request to create the worktree for, instead of a branch.
    pub(super) pr: Option<String>,
    pub(super) chosen: start::Chosen,
    /// Started as a session of its own (`--detach`): no parent, and its
    /// first prompt's turn is reported to nobody.
    pub(super) detach: bool,
}

impl Start {
    fn harness(&self) -> Harness {
        self.chosen.harness.value
    }

    fn model(&self) -> Option<String> {
        self.chosen.model.as_ref().map(|c| c.value.clone())
    }

    fn effort(&self) -> Option<String> {
        self.chosen.effort.as_ref().map(|c| c.value.clone())
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn new(
    ctx: &mut Ctx<'_>,
    text: &str,
    branch: Option<String>,
    worktree: Option<String>,
    project: Option<String>,
    start: Start,
    wait: &Wait,
    json: bool,
) -> Result<ExitCode> {
    let harness = start.harness();
    if let Some(model) = &start.model() {
        harness.check_model(model).map_err(anyhow::Error::msg)?;
    }
    if let Some(effort) = &start.effort() {
        harness.check_effort(effort).map_err(anyhow::Error::msg)?;
    }
    let target: WorktreeRef = match (branch, worktree) {
        (name, _) if name.is_some() || start.pr.is_some() => {
            let name = name.unwrap_or_default();
            let project = match project {
                Some(name) => ctx
                    .agents
                    .projects
                    .iter()
                    .find(|(_, n)| **n == name)
                    .map(|(id, _)| id.clone())
                    .ok_or_else(|| anyhow!("no project {name:?}"))?,
                None => ctx.here()?.project,
            };
            if let Some(root) = ctx.agents.roots.get(&project).cloned() {
                check_listed(ctx, &start, &root)?;
            }
            return new_worktree(ctx, project, name, text, start, wait, json);
        }
        (_, Some(worktree)) => ctx
            .agents
            .worktree(&worktree)
            .map_err(anyhow::Error::msg)?
            .clone(),
        (_, None) => ctx.here()?,
    };
    check_listed(ctx, &start, &target.path)?;
    let (model, effort) = (start.model(), start.effort());
    let created = match ctx.chasmd.act(Action::NewSession {
        cwd: target.path.clone(),
        parent: me().filter(|_| !start.detach),
        harness,
        resume: None,
        fork: false,
        ask_approvals: false,
        model: None,
        effort: None,
        mode: None,
        last_picked: false,
    })? {
        ActResult::Done { created, .. } => created,
        ActResult::Rejected { reason } => bail!("{}", start_rejection(&start.chosen, &reason)),
    };
    let Some(Created::Session { session }) = created else {
        bail!(crate::unexpected("result", created));
    };
    // Chosen before its first prompt goes, which they come ahead of.
    if let Some(model) = model {
        ctx.act(Action::SetModel {
            session,
            model,
            picked: false,
        })?;
    }
    if let Some(effort) = effort {
        ctx.act(Action::SetEffort {
            session,
            effort,
            picked: false,
        })?;
    }
    ctx.refresh()?;
    let agent = ctx.agent(session)?;
    // With --json the digest, or the sent result, is the only output.
    let shown = start.chosen.with_defaults(agent.summary.defaults.as_ref());
    if !json {
        println!("started {}", agent.address);
        println!("as {}", shown.describe());
    }
    let started = json.then(|| shown.json());
    let code = send_as(
        ctx,
        &agent,
        text,
        SendMode::Queue,
        wait,
        json,
        started,
        match start.detach {
            true => Sent::Detached,
            false => Sent::Reported(true),
        },
    )?;
    Ok(code)
}

/// Checks the chosen model and effort against the models the harness's
/// agent lists in `cwd`, which chasmd reads for the composer's picker,
/// before anything starts. Where they can't be known, the choice goes to
/// the agent unchecked, with a note saying so.
fn check_listed(ctx: &mut Ctx<'_>, start: &Start, cwd: &str) -> Result<()> {
    let harness = start.harness();
    let (model, effort) = (start.model(), start.effort());
    if !harness.caps().reported_models || (model.is_none() && effort.is_none()) {
        return Ok(());
    }
    let asked = FetchReq::StartModels {
        harness,
        cwd: cwd.to_owned(),
    };
    let unchecked = |why: &str| {
        let chosen = [model.as_deref(), effort.as_deref()]
            .into_iter()
            .flatten()
            .map(|c| format!("{c:?}"))
            .collect::<Vec<_>>()
            .join(" and ");
        eprintln!("note: {why}, so {chosen} goes to {harness} unchecked");
    };
    match ctx.chasmd.fetch(asked)? {
        Ok(FetchBody::StartModels { models, .. }) if models.is_empty() => {
            unchecked(&format!("{harness} listed no models here"));
        }
        Ok(FetchBody::StartModels { models, default }) => harness
            .check_listed(
                &models,
                model.as_deref(),
                effort.as_deref(),
                default.as_deref(),
            )
            .map_err(anyhow::Error::msg)?,
        Ok(other) => bail!(crate::unexpected("StartModels", other)),
        Err(e) => unchecked(&format!(
            "chasm can't list {harness}'s models: {}",
            remove::fetch_error(&e)
        )),
    }
    Ok(())
}

/// Why chasmd refused to start the agent, saying where its harness came
/// from when it can't run it.
fn start_rejection(chosen: &start::Chosen, reason: &Rejection) -> String {
    match reason {
        Rejection::HarnessUnavailable { .. } => chosen.unavailable(rejection(reason)),
        _ => rejection(reason),
    }
}

/// Creates worktree `name` with an agent whose first prompt is `text`:
/// chasmd holds the prompt until the worktree's setup ends, so a failed
/// hook's retry or continue still delivers it.
pub(super) fn new_worktree(
    ctx: &mut Ctx<'_>,
    project: ProjectId,
    name: String,
    text: &str,
    start: Start,
    wait: &Wait,
    json: bool,
) -> Result<ExitCode> {
    let (harness, model, effort) = (start.harness(), start.model(), start.effort());
    let Start {
        base,
        pr,
        chosen,
        detach,
    } = start;
    let (text, from) = sender_text(ctx, text, detach);
    let id = chasm_client::new_action_id();
    let cwd = chasm_core::os::canonicalize(".")?;
    let start = ctx
        .here()
        .ok()
        .filter(|w| w.project == project && cwd.starts_with(&w.path))
        .map(|_| cwd.to_string_lossy().into_owned());
    let root = ctx.agents.roots.get(&project).cloned().unwrap_or_default();
    let mut told = crate::add::Told::of(std::path::Path::new(&root), &name);
    let action = Action::CreateWorktree {
        start,
        project,
        name,
        pr,
        base,
        prompt: Some(text),
        attachments: Vec::new(),
        agent: true,
        harness,
        from,
        model,
        effort,
        issue: None,
        issue_title: None,
        mode: None,
        last_picked: false,
    };
    let session = match (ctx.chasmd).act_worktree(id, action, |op| told.warn(op))? {
        ActResult::Done {
            created:
                Some(Created::Worktree {
                    session: Some(session),
                    ..
                }),
            ..
        } => session,
        ActResult::Done { created: None, .. } => bail!(crate::add::UNDONE),
        ActResult::Done { created, .. } => bail!(crate::unexpected("result", created)),
        ActResult::Rejected { reason } => {
            let mut message = start_rejection(&chosen, &reason);
            if let Some(op) = ctx.kept_op(id) {
                message += &format!(
                    "\nthe setup and its first prompt wait: {}",
                    crate::add::retry_help(&op)
                );
            }
            bail!("{message}")
        }
    };
    told.created();
    ctx.refresh()?;
    let agent = ctx.agent(session)?;
    // With --json the digest, or the sent result, is the only output.
    let shown = chosen.with_defaults(agent.summary.defaults.as_ref());
    if !json {
        println!("started {}", agent.address);
        println!("as {}", shown.describe());
    }
    let started = json.then(|| shown.json());
    // The prompt may have been delivered, and its turn run, before the
    // watch starts: it reads the timeline from the start.
    let watch = wait::Watch::follow_new(&mut ctx.chasmd, session, id);
    if wait.wait {
        return report_sent(
            ctx,
            &agent,
            id,
            ("sent", "sent"),
            Some(watch),
            wait,
            started,
        );
    }
    confirm_start(ctx, &agent, watch)?;
    report_sent(ctx, &agent, id, ("sent", "sent"), None, wait, started)
}

/// Continues an ended agent, or a past session from history.
pub(super) fn resume(ctx: &mut Ctx<'_>, reference: &str) -> Result<()> {
    if let Some((harness, native_id)) = crate::history::history_ref(reference) {
        return crate::history::resume(ctx, harness, native_id);
    }
    let agent = ctx.resolve(reference)?;
    if agent.archived() {
        restore(ctx, &agent)?;
    }
    let live = ctx.live(agent.id())?;
    if matches!(live.state.run, chasm_model::RunState::Running { .. }) {
        ctx.refresh()?;
        println!("{} is running", ctx.agent(agent.id())?.address);
        return Ok(());
    }
    match crate::request(
        ctx.paths,
        ctl::Request::Resume {
            session_id: agent.id().to_string(),
        },
    )? {
        Response::Resumed { .. } => {}
        Response::ResumeBlocked { check, detail } => {
            bail!("cannot resume {} ({check:?}): {detail}", agent.address)
        }
        other => bail!(crate::unexpected("response", other)),
    }
    ctx.refresh()?;
    println!("resumed {}", ctx.agent(agent.id())?.address);
    Ok(())
}
