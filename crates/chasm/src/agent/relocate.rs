//! `chasm agent move`.

use anyhow::{Result, bail};
use chasm_protocol::{ActResult, Action, Created, MoveTarget};
use clap::Args;

use super::address::{Agent, handle};
use super::{Ctx, me, rejection};

/// Where `chasm agent move` takes a session.
#[derive(Args)]
pub(super) struct MoveOpts {
    /// Move to a new worktree on this new branch, running the project's
    /// .chasm.yaml hooks there
    #[arg(long, required_unless_present = "worktree")]
    branch: Option<String>,
    /// The revision --branch branches from, such as a branch, origin/main
    /// or another worktree's branch; by default the project's
    /// base_branch, else the current branch
    #[arg(long, conflicts_with = "worktree")]
    base: Option<String>,
    /// Move to this existing worktree of the project, by handle or path,
    /// its main checkout included
    #[arg(long, conflicts_with = "branch")]
    worktree: Option<String>,
    /// Bring the worktree's uncommitted changes along to the new one,
    /// staged, unstaged and untracked, and leave the old one clean
    #[arg(long, conflicts_with = "worktree")]
    with_changes: bool,
}

/// Moves `agent`, the caller itself by default, as the app's "Move to
/// worktree" does. The caller goes on by itself in the new worktree.
pub(super) fn run(ctx: &mut Ctx<'_>, agent: Option<&str>, opts: MoveOpts) -> Result<()> {
    let agent = match agent {
        Some(agent) => ctx.resolve(agent)?,
        None => match me() {
            Some(me) => ctx.agent(me)?,
            None => bail!("name the agent to move: this isn't run by an agent of chasm's"),
        },
    };
    let own = me() == Some(agent.id());
    let MoveOpts {
        branch,
        base,
        worktree,
        with_changes,
    } = opts;
    let (to, name) = match (branch, worktree) {
        (Some(name), _) => {
            let to = MoveTarget::NewBranch {
                name: name.clone(),
                base,
            };
            (to, name)
        }
        (None, Some(worktree)) => {
            let path = worktree_of(ctx, &agent, &worktree)?;
            let name = handle(&path).unwrap_or(&path).to_owned();
            (MoveTarget::Worktree { path }, name)
        }
        (None, None) => bail!("name a --branch or a --worktree"),
    };
    let id = chasm_client::new_action_id();
    let action = Action::MoveSession {
        session: agent.id(),
        to,
        with_changes,
        go_on: own,
    };
    let mut warnings = crate::add::Warnings::default();
    let result = ctx.chasmd.act_worktree(id, action, |op| {
        warnings.print(op);
    })?;
    match result {
        ActResult::Done {
            created: Some(Created::MoveWaits { .. }),
            ..
        } if own => println!(
            "you move to {name} when this turn ends, and go on there by yourself: end your turn \
             now, without waiting or working on here"
        ),
        ActResult::Done {
            created: Some(Created::MoveWaits { .. }),
            ..
        } => println!("{} moves to {name} when its turn ends", agent.address),
        ActResult::Done {
            created: Some(Created::Worktree { path, .. }),
            ..
        } => {
            ctx.refresh()?;
            let address = ctx.agent(agent.id())?.address;
            println!("moved {} to {path}, as {address}", agent.address);
        }
        ActResult::Done { created: None, .. } => bail!("cancelled before it moved"),
        ActResult::Done { created, .. } => bail!(crate::unexpected("result", created)),
        ActResult::Rejected { reason } => {
            let mut message = rejection(&reason);
            if let Some(op) = ctx.kept_op(id) {
                message += &format!("\n{}", crate::add::retry_help(&op));
            }
            bail!("{message}")
        }
    }
    Ok(())
}

/// The path of the worktree `name` means to `agent`: its own project's of
/// that handle before another's.
fn worktree_of(ctx: &Ctx<'_>, agent: &Agent, name: &str) -> Result<String> {
    let own = agent
        .project
        .as_ref()
        .and_then(|project| ctx.agents.worktree(&format!("{project}:{name}")).ok());
    match own {
        Some(worktree) => Ok(worktree.path.clone()),
        None => Ok(ctx
            .agents
            .worktree(name)
            .map_err(anyhow::Error::msg)?
            .path
            .clone()),
    }
}
