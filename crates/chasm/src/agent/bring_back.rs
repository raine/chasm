//! Bringing an agent back to take a prompt: out of the archive, and its
//! worktree if that is gone.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use chasm_protocol::{ActResult, Action, FetchBody, FetchReq, FormerCheckout, ProjectId, Row};

use super::address::Agent;
use super::create::{archive, restore};
use super::{Ctx, rejection};

/// How long chasmd may take to tell what is left of a restored session's
/// worktree: it looks every few seconds, and asks git.
const FORMER_WAIT: Duration = Duration::from_secs(20);

/// How long a worktree brought back may take to be listed.
const LISTED_WAIT: Duration = Duration::from_secs(5);

/// `agent`, ready for a prompt. One that can't be brought back stays
/// archived.
pub(super) fn run(ctx: &mut Ctx<'_>, agent: Agent, json: bool) -> Result<Agent> {
    let archived = agent.archived();
    let gone = gone(&agent);
    if !archived && !gone {
        return Ok(agent);
    }
    if archived {
        restore(ctx, &agent)?;
    }
    let mut how = String::new();
    if gone {
        match worktree(ctx, &agent) {
            Ok(said) => how = said,
            Err(e) => {
                let mut message = format!("can't bring {} back: {e:#}", agent.address);
                if archived && let Err(e) = archive(ctx, &agent, false) {
                    message += &format!("\nit is no longer archived: {e:#}");
                }
                bail!("{message}");
            }
        }
    }
    ctx.refresh()?;
    let agent = ctx.agent(agent.id())?;
    if !json {
        println!("restored {}{how}", agent.address);
    }
    Ok(agent)
}

/// Whether the directory `agent` works in went with its worktree.
fn gone(agent: &Agent) -> bool {
    let there = |path: &str| Path::new(path).is_dir();
    !there(&agent.summary.cwd) && !(agent.summary.worktree.as_ref()).is_some_and(|w| there(&w.path))
}

/// Brings the worktree of `agent`, which isn't archived, back as the app
/// does; what to say of it.
fn worktree(ctx: &mut Ctx<'_>, agent: &Agent) -> Result<String> {
    let (project, former) = former(ctx, agent)?;
    let Some(action) = former.way_back(&project) else {
        bail!("{}", no_way_back(ctx, agent, project, &former)?);
    };
    let how = match &action {
        Action::RecreateWorktree { branch, .. } => {
            format!(", its worktree with what was committed on {branch}")
        }
        _ => " and its worktree".to_owned(),
    };
    let id = chasm_client::new_action_id();
    let mut warnings = crate::add::Warnings::default();
    match ctx
        .chasmd
        .act_worktree(id, action, |op| warnings.print(op))?
    {
        ActResult::Done { created: None, .. } => bail!(crate::add::UNDONE),
        ActResult::Done { .. } => {}
        ActResult::Rejected { reason } => {
            let mut message = rejection(&reason);
            if let Some(op) = ctx.kept_op(id) {
                message += &format!("\n{}", crate::add::retry_help(&op));
            }
            bail!("{message}");
        }
    }
    // Its address is the worktree's name once that is listed.
    let deadline = Instant::now() + LISTED_WAIT;
    while Instant::now() < deadline {
        ctx.refresh()?;
        if ctx.agent(agent.id())?.summary.worktree.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(how)
}

/// What chasmd knows of the gone worktree of `agent`, and its project.
fn former(ctx: &mut Ctx<'_>, agent: &Agent) -> Result<(ProjectId, FormerCheckout)> {
    let deadline = Instant::now() + FORMER_WAIT;
    loop {
        let found = ctx.chasmd.index()?.into_iter().find_map(|row| match row {
            Row::Project(p) => (p.former.into_iter())
                .find(|f| f.sessions.contains(&agent.id()))
                .map(|f| (p.id, f)),
            _ => None,
        });
        if let Some(found) = found {
            return Ok(found);
        }
        if Instant::now() >= deadline {
            return Err(anyhow!(
                "{} is gone, and it isn't a worktree of an open project. {}",
                agent.summary.cwd,
                instead(agent)
            ));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Why the worktree `former` can't come back, and what to do instead.
fn no_way_back(
    ctx: &mut Ctx<'_>,
    agent: &Agent,
    project: ProjectId,
    former: &FormerCheckout,
) -> Result<String> {
    let path = &former.path;
    let kept = match ctx.chasmd.fetch(FetchReq::RemovedWorktrees {
        project,
        landed: false,
    })? {
        Ok(FetchBody::RemovedWorktrees { snapshots, .. }) => {
            snapshots.into_iter().find(|s| s.path == *path)
        }
        Ok(other) => bail!(crate::unexpected("fetch result", other)),
        Err(e) => bail!("cannot list the removed worktrees: {e:?}"),
    };
    let why = match (kept, &former.branch) {
        (Some(_), Some(branch)) => format!(
            "its worktree can't go back to {path} while another has its branch {branch} or that \
             folder is in use"
        ),
        (Some(_), None) => format!("its worktree's snapshot can't go back to {path}"),
        (None, _) => format!(
            "its worktree {path} is gone, and no snapshot of it is left: they are kept for \
             30 days"
        ),
    };
    Ok(format!("{why}. {}", instead(agent)))
}

fn instead(agent: &Agent) -> String {
    format!(
        "Start a new agent, which can read what this one did with `chasm agent read {}`",
        agent.id()
    )
}
