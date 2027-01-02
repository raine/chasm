//! `chasm agent`: list, read, message, wait on, start and control agent
//! sessions, by the addresses of [`address`], for the user's external
//! agents (a voice assistant) and for agents chasm runs alike.
//!
//! An agent chasm runs has its own session as `CHASM_SESSION`: `list` marks
//! it, and a prompt it sends names it as the sender.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use chasm_client::ctl::{self, Response};
use chasm_core::channel::ChannelPaths;
use chasm_core::clock::now_ms;
use chasm_model::{ActionId, Harness, SessionId};
use chasm_protocol::{
    ActResult, Action, Created, FetchBody, FetchError, FetchReq, LiveSnapshot, Rejection, Row,
    SendMode, TimelinePos, TimelineRow, Topic, TopicSnapshot, WorktreeOpRow, WorktreeRef,
};
use clap::{Args, Subcommand};

pub mod address;
pub mod automation;
mod create;
pub mod digest;
mod machines;
mod wakeup;
mod watch;
#[derive(clap::Subcommand)]
pub enum Ci {
    /// Watch CI for this worktree's open PR, else for the commit its branch
    /// was pushed to on GitHub. Failures always wake you.
    ///
    /// Without a target, that is the worktree this agent's session is in,
    /// whatever directory the command runs in. --branch, --tag and --run name
    /// a target in the GitHub repository of the current directory (`origin`),
    /// and work from any checkout, a detached one included.
    Watch {
        /// Watch every check on the commit this GitHub branch points at,
        /// following later pushes
        #[arg(long, value_name = "NAME", group = "target")]
        branch: Option<String>,
        /// Watch every check on the commit this tag names, and tell if the
        /// tag moves or is deleted
        #[arg(long, value_name = "NAME", group = "target")]
        tag: Option<String>,
        /// Watch this workflow run, its ID as in its URL, and its retries
        #[arg(long, value_name = "ID", group = "target")]
        run: Option<u64>,
        /// Full SHA just pushed. Fails if the target is at another commit,
        /// unless GitHub may only not show the push yet
        #[arg(long)]
        head: Option<String>,
        /// Wake on overall green too: a run once GitHub concludes it a
        /// success; a --branch or --tag once all its checks have passed for
        /// a minute. Checks that start later wake you again
        #[arg(long, conflicts_with = "no_success")]
        success: bool,
        /// Override a project's success notifications
        #[arg(long)]
        no_success: bool,
        /// Previous check ID after requesting a rerun
        #[arg(long)]
        after_run: Option<String>,
        /// Current owner's session ID
        #[arg(long)]
        takeover: Option<String>,
    },
    Status,
    Unwatch,
}
mod bring_back;
mod list;
mod relocate;
mod remove;
mod review;
mod send;
pub(crate) mod start;
mod wait;

pub use remove::RemoveOpts;

use crate::chasmd::Chasmd;
use address::{Agent, Agents};
use create::{Start, archive, handoff, new, restore, resume};
use send::{
    AnswerTarget, answer_target, answers, closed, inline_answer, interrupt_and_settle,
    interrupt_turn, open_request, prompt, send,
};

/// Names, in an agent run's environment, the session it belongs to.
pub const SESSION_ENV: &str = chasm_core::SESSION_ENV;

#[derive(Args)]
pub struct AgentCmd {
    #[command(subcommand)]
    command: Command,
}

#[derive(Args)]
struct Wait {
    /// Wait until the agent's turn ends, it needs you, or its run fails,
    /// then print what `read` prints. Exits 0 when done, 3 when it needs
    /// you, 4 when it failed, 5 on timeout. From an agent (CHASM_SESSION),
    /// also returns once another agent's message or a report reaches it,
    /// exiting 6 while the agent may still be working
    #[arg(long)]
    wait: bool,
    /// How long `--wait` waits, such as 90s, 10m or 1h; 0 waits for good
    #[arg(long, default_value = "10m", value_parser = parse_duration)]
    timeout: Duration,
}

#[derive(Subcommand)]
enum Command {
    /// List agents: title, status, last activity and address, by
    /// project, those that need you first
    List {
        /// Only this project's agents, by name
        #[arg(long)]
        project: Option<String>,
        /// Only the agents of your worktree: CHASM_WORKTREE, else the one
        /// holding the current directory
        #[arg(long)]
        here: bool,
        /// Only the agents you started (`chasm agent new` from your
        /// session, CHASM_SESSION), wherever they work
        #[arg(long)]
        children: bool,
        /// Archived agents too
        #[arg(long)]
        archived: bool,
        /// One JSON object per agent, with its parent, model and effort
        #[arg(long)]
        json: bool,
    },
    /// Print an agent's status, open requests and questions, latest prompt and
    /// reply, without tool calls unless --tools. Runs of a repeating wake-up
    /// before the latest turn fold into one entry. `<agent>#<n>`, as a prompt's
    /// `@session:<id>#<n>` names it, prints turn n alone: its prompt and
    /// reply, counting turns from 1 as the app's chat does. Marks nothing
    /// seen
    Read {
        agent: String,
        /// How many of the latest turns to show; folded runs of a
        /// repeating wake-up count as one
        #[arg(long, default_value_t = 1)]
        turns: usize,
        /// Show tool calls, one line each
        #[arg(long)]
        tools: bool,
        /// Show each run of a repeating wake-up as its own turn
        #[arg(long)]
        wakeups: bool,
        #[arg(long)]
        json: bool,
    },
    /// Send an agent a prompt. From another agent (CHASM_SESSION) it goes
    /// into the receiver's running turn; otherwise it is queued after it.
    /// When the sender started the receiver (`chasm agent new`), the
    /// receiver's turn that takes it is reported back to the sender when it
    /// ends; to any other agent, only with --report. An archived agent is
    /// restored first, and its worktree if that was removed
    Send {
        agent: String,
        /// The prompt; else --file, else stdin
        text: Option<String>,
        /// Read the prompt from this file
        #[arg(long, conflicts_with = "text")]
        file: Option<PathBuf>,
        /// Send it into the running turn instead of queueing it
        #[arg(long, conflicts_with_all = ["interrupt", "queue"])]
        steer: bool,
        /// Queue it after the running turn, also from another agent
        #[arg(long, conflicts_with = "interrupt")]
        queue: bool,
        /// Interrupt the running turn, then send
        #[arg(long)]
        interrupt: bool,
        /// Report the receiver's turn that takes it back to you when it
        /// ends, also when you didn't start the receiver. Use it when you
        /// will act on the answer
        #[arg(long)]
        report: bool,
        #[command(flatten)]
        wait: Wait,
        #[arg(long)]
        json: bool,
    },
    /// Wait until an agent's turn ends, it needs you, or its run fails,
    /// then print what `read` prints. Exits 0 when done, 3 when it needs
    /// you, 4 when it failed, 5 on timeout. From an agent (CHASM_SESSION),
    /// also returns once another agent's message or a report reaches it,
    /// exiting 6
    Wait {
        #[arg(required = true)]
        agents: Vec<String>,
        /// Wait for every agent, not just the first to stop
        #[arg(long)]
        all: bool,
        /// Such as 90s, 10m or 1h; 0 waits for good
        #[arg(long, default_value = "10m", value_parser = parse_duration)]
        timeout: Duration,
        #[arg(long)]
        json: bool,
    },
    /// Start an agent and send it its first prompt, printing its address
    New {
        /// The prompt; else --file, else stdin
        prompt: Option<String>,
        /// Read the prompt from this file
        #[arg(long, conflicts_with = "prompt")]
        file: Option<PathBuf>,
        /// Create a worktree on this branch for it, running the project's
        /// .chasm.yaml hooks: a new branch, unless a local one has the
        /// name. `origin/<branch>` makes a local branch tracking the
        /// remote's, fetched first
        #[arg(long, conflicts_with = "worktree", group = "create")]
        branch: Option<String>,
        /// Create a worktree for this GitHub pull request instead (a
        /// number, #number or URL): its head branch, based on its base.
        /// Starts in the pull request's worktree if there is one already
        #[arg(long, conflicts_with = "worktree", group = "create")]
        pr: Option<String>,
        /// Start it in this existing worktree, by handle or path; by
        /// default CHASM_WORKTREE, else the one holding the current
        /// directory
        #[arg(long)]
        worktree: Option<String>,
        /// The project --branch or --pr creates the worktree in, by name
        #[arg(long, requires = "create")]
        project: Option<String>,
        /// The revision --branch branches from, such as a branch,
        /// origin/main or another worktree's branch; by default the
        /// project's base_branch, else the current branch
        #[arg(long, requires = "branch")]
        base: Option<String>,
        /// Start it as this preset of `agents.presets` in the config file:
        /// a harness, model and effort the flags below override
        #[arg(short = 'a', long = "agent")]
        preset: Option<String>,
        /// The agent: claude, agy, pi, codex or opencode. By default the preset's,
        /// else that of the agent session running this command
        /// (CHASM_SESSION), else `agents.default_harness`, else claude
        #[arg(long)]
        harness: Option<Harness>,
        /// The model its first turn runs on, one the harness lists. By
        /// default the preset's, else the harness's own, as its settings
        /// name it: never the calling session's
        #[arg(long)]
        model: Option<String>,
        /// The effort its first turn takes, one the harness lists; by
        /// default as for --model
        #[arg(long)]
        effort: Option<String>,
        /// Start it as a session of its own, for the user to continue,
        /// rather than as your worker: its turns aren't reported back to
        /// you and it isn't your child. Changes nothing outside an agent
        /// session (CHASM_SESSION)
        #[arg(long)]
        detach: bool,
        #[command(flatten)]
        wait: Wait,
        #[arg(long)]
        json: bool,
    },
    /// Allow the tool call an agent waits on
    Approve {
        agent: String,
        /// Also allow more calls for the session, where the agent offers it:
        /// `read` says which, and for how long
        #[arg(long)]
        always: bool,
        /// Which open request, as `read` numbers them
        #[arg(long)]
        request: Option<usize>,
    },
    /// Deny the request an agent waits on
    Deny {
        agent: String,
        /// Told to the agent
        #[arg(long)]
        reason: Option<String>,
        #[arg(long)]
        request: Option<usize>,
    },
    /// Answer the question an agent asks: one choice per question, an
    /// option's number or label, comma-separated where several are
    /// allowed, or free text
    Answer {
        agent: String,
        #[arg(required = true)]
        choices: Vec<String>,
        #[arg(long)]
        request: Option<usize>,
    },
    /// Stop an agent's running turn
    Interrupt { agent: String },
    /// Archive an agent, as the app does: it leaves the list and its run
    /// stops; its queued prompts are kept as stashed drafts; restore brings
    /// it back
    Archive {
        agent: String,
        /// Interrupt its running turn first
        #[arg(long)]
        force: bool,
    },
    /// Bring an archived agent back
    Restore { agent: String },
    /// Continue an agent's conversation in another harness: a new agent
    /// in the same worktree whose first prompt carries the conversation so
    /// far. The agent handed over is left as it is. Prints the new agent's
    /// address
    #[command(
        mut_arg("wait", |a| a.requires("text")),
        mut_arg("timeout", |a| a.requires("text"))
    )]
    Handoff {
        agent: String,
        /// The harness to continue in: claude, agy, pi, codex or opencode
        #[arg(long)]
        to: Harness,
        /// Send the new agent this first prompt
        text: Option<String>,
        /// Interrupt the agent's running turn first
        #[arg(long)]
        force: bool,
        /// Archive the agent handed over once the new one exists
        #[arg(long)]
        archive: bool,
        #[command(flatten)]
        wait: Wait,
        #[arg(long)]
        json: bool,
    },
    /// Move an agent, with its conversation, to another worktree of its
    /// project. While its turn runs, it moves when the turn ends. An agent
    /// that moves itself goes on there with what it was asked
    #[command(name = "move")]
    Relocate {
        /// By default the one running this command (CHASM_SESSION)
        agent: Option<String>,
        #[command(flatten)]
        opts: relocate::MoveOpts,
    },
    /// Remove an agent's worktree as the app's "Remove worktree…" does, and
    /// its branch unless --keep-branch: its agents are archived and its
    /// terminals closed, and a snapshot keeps its work for 30 days. Prints
    /// what it would lose and stop, and stops there unless -f or there
    /// is nothing
    Remove {
        /// An agent, or a worktree by handle or path
        agent: String,
        #[command(flatten)]
        opts: RemoveOpts,
    },
    /// Monitor this worktree's pull request checks
    Ci {
        #[command(subcommand)]
        command: Ci,
    },
    /// Have chasm wake an agent later, once or every so often, instead of
    /// sleeping inside your turn
    Wakeup {
        #[command(subcommand)]
        command: wakeup::WakeupCmd,
    },
    /// Add a background watch: chasm runs cheap lookups on a clock, and
    /// only a match shows in this chat and wakes the agent
    Watch {
        #[command(subcommand)]
        command: watch::WatchCmd,
    },
    /// Continue an ended session: an agent, or a past session of any
    /// harness by the `<harness>:<id>` ref `chasm history search` prints
    Resume {
        #[arg(value_name = "REF")]
        reference: String,
    },
}

/// Parses `90s`, `10m`, `1h` or plain seconds; refuses one too long for
/// a [`deadline`].
pub fn parse_duration(s: &str) -> Result<Duration, String> {
    let (n, unit) = match s.find(|c: char| !c.is_ascii_digit()) {
        Some(i) => s.split_at(i),
        None => (s, "s"),
    };
    let n: u64 = n
        .parse()
        .map_err(|e: std::num::ParseIntError| match e.kind() {
            std::num::IntErrorKind::PosOverflow => format!("{s:?} is too long"),
            _ => format!("{s:?} is not a duration"),
        })?;
    let unit: u64 = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        _ => return Err(format!("{s:?} is not a duration: use s, m, h or d")),
    };
    let duration = n.checked_mul(unit).map(Duration::from_secs);
    match duration.map(|d| (d, deadline(d))) {
        Some((d, Ok(_))) => Ok(d),
        _ => Err(format!("{s:?} is too long")),
    }
}

/// The calling agent's own session, if chasm runs it.
pub(crate) fn me() -> Option<SessionId> {
    std::env::var(SESSION_ENV).ok()?.parse().ok()
}

/// `text` as a session of its own takes it from the agent session running
/// this command: under a header naming that agent.
pub(crate) fn detached_text(chasmd: &mut Chasmd<'_>, text: &str) -> Result<String> {
    let Some(me) = me() else {
        return Ok(text.to_owned());
    };
    let agents = Agents::of(&chasmd.index()?);
    Ok(chasm_model::detached_message_header(&agents.name(me)) + text)
}

/// A command's connection and the agents as of its start.
pub struct Ctx<'a> {
    pub paths: &'a ChannelPaths,
    pub chasmd: Chasmd<'a>,
    pub agents: Agents,
}

impl<'a> Ctx<'a> {
    pub fn connect(paths: &'a ChannelPaths) -> Result<Self> {
        let mut chasmd = Chasmd::connect(paths)?;
        let agents = Agents::of(&chasmd.index()?);
        Ok(Self {
            paths,
            chasmd,
            agents,
        })
    }

    /// Reads the agents again.
    pub fn refresh(&mut self) -> Result<()> {
        self.agents = Agents::of(&self.chasmd.index()?);
        Ok(())
    }

    pub fn resolve(&self, input: &str) -> Result<Agent> {
        Ok(self.agents.resolve(input)?.clone())
    }

    pub fn agent(&self, id: SessionId) -> Result<Agent> {
        self.agents
            .agents
            .iter()
            .find(|a| a.id() == id)
            .cloned()
            .ok_or_else(|| anyhow!("chasmd doesn't list session {id}"))
    }

    pub fn live(&mut self, session: SessionId) -> Result<LiveSnapshot> {
        match self.chasmd.snapshot(Topic::Live { session })? {
            TopicSnapshot::Live { live } => Ok(*live),
            other => bail!(crate::unexpected("Live snapshot", other)),
        }
    }

    /// The session's last `tail` main-scope rows.
    pub fn rows(&mut self, session: SessionId, tail: u32) -> Result<Vec<TimelineRow>> {
        match self.chasmd.fetch(FetchReq::Peek {
            session,
            tail,
            preview: false,
            before: None,
        })? {
            Ok(FetchBody::Peek { rows, .. }) => Ok(rows),
            Ok(other) => bail!(crate::unexpected("fetch result", other)),
            Err(FetchError::NotFound {}) => bail!("no session {session}"),
            Err(e) => bail!("cannot read session {session}: {e:?}"),
        }
    }

    /// Prints turn `n`, counting from 1, of `agent`'s main conversation:
    /// its prompt and what followed until the next prompt.
    fn print_turn(&mut self, agent: &Agent, n: u32, tools: bool, json: bool) -> Result<()> {
        let session = agent.id();
        let prompts = match self.chasmd.fetch(FetchReq::SessionPrompts {
            session,
            before: TimelinePos(i64::MAX as u64),
        })? {
            Ok(FetchBody::SessionPrompts { prompts }) => prompts,
            Ok(other) => bail!(crate::unexpected("fetch result", other)),
            Err(FetchError::NotFound {}) => bail!("no session {session}"),
            Err(e) => bail!("cannot read session {session}: {e:?}"),
        };
        let total = prompts.len();
        let Some(start) = (n as usize).checked_sub(1).and_then(|k| prompts.get(k)) else {
            bail!("{} has no turn {n}: it has {total}", agent.address);
        };
        let end = prompts.get(n as usize).map(|p| p.pos);
        let rows = self.rows_between(session, start.pos, end)?;
        if json {
            println!("{}", digest::turn_json(agent, (n, total), &rows));
        } else {
            let now = now_ms();
            let text = digest::turn_text(&self.agents, agent, (n, total), &rows, tools, now);
            print!("{text}");
        }
        Ok(())
    }

    /// The session's main-scope rows from `start` up to `end`, or to its
    /// last if `None`, a page at a time from the end.
    fn rows_between(
        &mut self,
        session: SessionId,
        start: TimelinePos,
        end: Option<TimelinePos>,
    ) -> Result<Vec<TimelineRow>> {
        /// Rows per fetch: as many as chasmd answers at once.
        const PAGE: u32 = 2000;
        let mut pages = Vec::new();
        let mut before = end;
        loop {
            let page = match self.chasmd.fetch(FetchReq::Peek {
                session,
                tail: PAGE,
                preview: false,
                before,
            })? {
                Ok(FetchBody::Peek { rows, .. }) => rows,
                Ok(other) => bail!(crate::unexpected("fetch result", other)),
                Err(FetchError::NotFound {}) => bail!("no session {session}"),
                Err(e) => bail!("cannot read session {session}: {e:?}"),
            };
            let Some(first) = page.first().map(|r| r.pos) else {
                break;
            };
            pages.push(page);
            if first <= start {
                break;
            }
            before = Some(first);
        }
        Ok(pages
            .into_iter()
            .rev()
            .flatten()
            .filter(|r| r.pos >= start)
            .collect())
    }

    /// Sends `action`, failing with its rejection.
    pub(crate) fn act(&mut self, action: Action) -> Result<Option<Created>> {
        match self.chasmd.act(action)? {
            ActResult::Done { created, .. } => Ok(created),
            ActResult::Rejected { reason } => bail!("{}", rejection(&reason)),
        }
    }

    /// The worktree operation `id`, if it failed and was kept, unless
    /// another client retried it since.
    fn kept_op(&mut self, id: ActionId) -> Option<WorktreeOpRow> {
        (self.chasmd.index().ok()?.into_iter()).find_map(|row| match row {
            Row::WorktreeOp(op) if op.id == id && op.attempt == id => Some(*op),
            _ => None,
        })
    }

    /// Prints the agent's digest.
    pub fn print_digest(&mut self, agent: &Agent, shown: digest::Shown, json: bool) -> Result<()> {
        if json {
            println!("{}", self.digest_json(agent, shown.turns)?);
            return Ok(());
        }
        let live = self.live(agent.id()).ok();
        let tail = (shown.turns.max(1) * 300).min(2000) as u32;
        let rows = self.rows(agent.id(), tail)?;
        let text = digest::text(&self.agents, agent, live.as_ref(), &rows, shown, now_ms());
        print!("{text}");
        Ok(())
    }

    /// The agent's digest as `--json` prints it.
    fn digest_json(&mut self, agent: &Agent, turns: usize) -> Result<serde_json::Value> {
        let live = self.live(agent.id()).ok();
        let tail = (turns.max(1) * 300).min(2000) as u32;
        let rows = self.rows(agent.id(), tail)?;
        Ok(digest::json(agent, live.as_ref(), &rows, turns, now_ms()))
    }

    /// The harness of the agent session running this command
    /// (CHASM_SESSION); `None` outside an agent session.
    fn caller(&self) -> Option<Harness> {
        Some(self.agent(me()?).ok()?.summary.harness)
    }

    /// The worktree the caller works in: CHASM_WORKTREE, else the one
    /// holding the current directory.
    fn here(&self) -> Result<WorktreeRef> {
        let worktree = std::env::var_os(chasm_core::WORKTREE_ENV)
            .filter(|w| !w.is_empty())
            .map(PathBuf::from);
        let request = ctl::Request::ResolveTarget {
            worktree,
            caller: std::env::current_dir()?,
            launch: None,
        };
        match crate::request(self.paths, request)? {
            Response::TargetResolved { worktree, .. } => Ok(worktree),
            other => bail!(crate::unexpected("response", other)),
        }
    }
}

/// What a rejected action means for the caller.
pub fn rejection(reason: &Rejection) -> String {
    crate::fmt::rejection(reason)
}

pub fn run(paths: &ChannelPaths, cmd: AgentCmd) -> Result<ExitCode> {
    let mut ctx = Ctx::connect(paths)?;
    match cmd.command {
        Command::List {
            project,
            here,
            children,
            archived,
            json,
        } => list::run(
            &mut ctx,
            list::Filter {
                project,
                here,
                children,
                archived,
            },
            json,
        )?,
        Command::Read {
            agent,
            turns,
            tools,
            wakeups,
            json,
        } => {
            if let Some((address, turn)) = chasm_model::split_turn(&agent) {
                let agent = ctx.resolve(address)?;
                ctx.print_turn(&agent, turn, tools, json)?;
                return Ok(ExitCode::SUCCESS);
            }
            let agent = ctx.resolve(&agent)?;
            let shown = digest::Shown {
                turns,
                tools,
                wakeups,
            };
            ctx.print_digest(&agent, shown, json)?;
        }
        Command::Send {
            agent,
            text,
            file,
            steer,
            queue,
            interrupt,
            report,
            wait,
            json,
        } => {
            let agent = ctx.resolve(&agent)?;
            let text = prompt(text, file)?;
            let agent = bring_back::run(&mut ctx, agent, json)?;
            // An agent's message reaches the receiver in its running turn,
            // where it can act on it; the user's waits its turn.
            let mode = match steer || (me().is_some() && !queue && !interrupt) {
                true => SendMode::Steer,
                false => SendMode::Queue,
            };
            if interrupt {
                interrupt_and_settle(&mut ctx, &agent)?;
            }
            return send(&mut ctx, &agent, &text, mode, report, &wait, json);
        }
        Command::Wait {
            agents,
            all,
            timeout,
            json,
        } => {
            let agents = agents
                .iter()
                .map(|a| ctx.resolve(a))
                .collect::<Result<Vec<_>>>()?;
            return wait::many(&mut ctx, &agents, all, deadline(timeout)?, json);
        }
        Command::New {
            prompt: text,
            file,
            branch,
            pr,
            worktree,
            project,
            base,
            preset,
            harness,
            model,
            effort,
            detach,
            wait,
            json,
        } => {
            let text = prompt(text, file)?;
            let preset = preset
                .map(|name| anyhow::Ok((name.clone(), crate::config::agent_preset(paths, &name)?)))
                .transpose()?;
            let flags = start::Flags {
                harness,
                model,
                effort,
            };
            let caller = ctx.caller();
            let chosen = start::resolve(flags, preset, caller, || {
                crate::config::default_harness(paths)
            })?;
            let start = Start {
                base,
                pr,
                chosen,
                detach,
            };
            return new(
                &mut ctx, &text, branch, worktree, project, start, &wait, json,
            );
        }
        Command::Ci { command } => {
            use chasm_protocol::{CiCommand, CiTarget, FetchBody, FetchReq};
            let session = me().ok_or_else(|| anyhow::anyhow!("run inside an agent"))?;
            let command = match command {
                Ci::Watch {
                    branch,
                    tag,
                    run,
                    head,
                    success,
                    no_success,
                    after_run,
                    takeover,
                } => {
                    let success = (success || no_success).then_some(success);
                    let target = (branch.map(|name| CiTarget::Branch { name }))
                        .or(tag.map(|name| CiTarget::Tag { name }))
                        .or(run.map(|id| CiTarget::Run { id }));
                    match target {
                        Some(target) => CiCommand::WatchTarget {
                            target,
                            dir: std::env::current_dir()?.to_string_lossy().into_owned(),
                            head,
                            success,
                            after_run,
                            takeover,
                        },
                        None => CiCommand::Watch {
                            head,
                            success,
                            after_run,
                            takeover,
                        },
                    }
                }
                Ci::Status => CiCommand::Status,
                Ci::Unwatch => CiCommand::Stop { generation: None },
            };
            match ctx.chasmd.fetch(FetchReq::Ci { session, command })? {
                Ok(FetchBody::Ci { text }) => println!("{text}"),
                Err(chasm_protocol::FetchError::Internal { message }) => anyhow::bail!("{message}"),
                other => anyhow::bail!("unexpected CI response {other:?}"),
            }
        }
        Command::Wakeup { command } => wakeup::run(&mut ctx, command)?,
        Command::Watch { command } => watch::run(&mut ctx, command)?,
        Command::Approve {
            agent,
            always,
            request,
        } => {
            let agent = ctx.resolve(&agent)?;
            let (id, req) = match answer_target(&mut ctx, &agent, request)? {
                AnswerTarget::Request(id, req) => (id, req),
                AnswerTarget::Inline(_) => {
                    bail!("{} asks a question: `chasm agent answer` it", agent.address);
                }
            };
            if matches!(req, chasm_model::Request::Question { .. }) {
                bail!("{} asks a question: `chasm agent answer` it", agent.address);
            }
            let session = agent.id();
            ctx.act(match always {
                true => Action::ApproveAlways {
                    session,
                    request: id.clone(),
                    from: me(),
                },
                false => Action::Approve {
                    session,
                    request: id.clone(),
                    mode: None,
                    from: me(),
                    chat: None,
                },
            })?;
            closed(&mut ctx, &agent, &id)?;
            println!("approved");
        }
        Command::Deny {
            agent,
            reason,
            request,
        } => {
            let agent = ctx.resolve(&agent)?;
            let (id, _) = open_request(&mut ctx, &agent, request)?;
            ctx.act(Action::Deny {
                session: agent.id(),
                request: id.clone(),
                message: reason,
                from: me(),
                chat: None,
            })?;
            closed(&mut ctx, &agent, &id)?;
            println!("denied");
        }
        Command::Answer {
            agent,
            choices,
            request,
        } => {
            let agent = ctx.resolve(&agent)?;
            match answer_target(&mut ctx, &agent, request)? {
                AnswerTarget::Request(id, req) => {
                    let chasm_model::Request::Question { questions } = req else {
                        bail!(
                            "{} isn't asking a question: approve or deny it",
                            agent.address
                        );
                    };
                    let answers = answers(&questions, &choices)?;
                    ctx.act(Action::Answer {
                        session: agent.id(),
                        request: id.clone(),
                        answers,
                        from: me(),
                    })?;
                    closed(&mut ctx, &agent, &id)?;
                    println!("answered");
                }
                AnswerTarget::Inline(question) => {
                    let answer = inline_answer(&question, &choices)?;
                    let text =
                        chasm_model::async_questions::reply(&question.as_question(), &answer);
                    ctx.act(Action::Send {
                        session: agent.id(),
                        text,
                        attachments: Vec::new(),
                        mode: SendMode::Steer,
                        consumes_draft_rev: None,
                        from: me(),
                        no_report: false,
                    })?;
                    println!("answered");
                }
            }
        }
        Command::Interrupt { agent } => {
            let agent = ctx.resolve(&agent)?;
            match interrupt_turn(&mut ctx, &agent)? {
                true => println!("interrupted"),
                false => println!("not working"),
            }
        }
        Command::Archive { agent, force } => {
            let agent = ctx.resolve(&agent)?;
            archive(&mut ctx, &agent, force)?;
            println!("archived {}", agent.address);
        }
        Command::Handoff {
            agent,
            to,
            text,
            force,
            archive: and_archive,
            wait,
            json,
        } => {
            let agent = ctx.resolve(&agent)?;
            let session = handoff(&mut ctx, &agent, to, force)?;
            ctx.refresh()?;
            let new = ctx.agent(session)?;
            if json {
                if text.is_none() {
                    println!(
                        "{}",
                        serde_json::json!({
                            "agent": new.address,
                            "session": session,
                            "from": agent.address,
                        })
                    );
                }
            } else {
                println!("handed {} over to {}", agent.address, new.address);
            }
            if and_archive {
                archive(&mut ctx, &agent, false).with_context(|| {
                    format!(
                        "handed over to {}, but archiving {}",
                        new.address, agent.address
                    )
                })?;
            }
            if let Some(text) = text {
                return send(&mut ctx, &new, &text, SendMode::Queue, false, &wait, json);
            }
        }
        Command::Restore { agent } => {
            let agent = match ctx.resolve(&agent) {
                Ok(agent) => agent,
                Err(e) => {
                    // chasmd knows of a run's chat that is deleted.
                    if let Ok(session) = agent.parse()
                        && let ActResult::Rejected {
                            reason: reason @ Rejection::BadAutomation { .. },
                        } = ctx.chasmd.act(Action::Restore { session })?
                    {
                        bail!("{}", rejection(&reason));
                    }
                    return Err(e);
                }
            };
            restore(&mut ctx, &agent)?;
            ctx.refresh()?;
            println!("restored as {}", ctx.agent(agent.id())?.address);
        }
        Command::Relocate { agent, opts } => relocate::run(&mut ctx, agent.as_deref(), opts)?,
        Command::Remove { agent, opts } => {
            let worktree = ctx.agents.removal_worktree(&agent)?.clone();
            if !remove::run(&mut ctx, worktree, opts)? {
                return Ok(ExitCode::FAILURE);
            }
        }
        Command::Resume { reference } => resume(&mut ctx, &reference)?,
    }
    Ok(ExitCode::SUCCESS)
}

/// Removes `worktree` as `chasm agent remove` does, from `chasm worktree
/// remove`; `false` if it stopped.
pub fn remove_worktree(
    paths: &ChannelPaths,
    worktree: chasm_protocol::WorktreeRef,
    opts: RemoveOpts,
) -> Result<bool> {
    let mut ctx = Ctx::connect(paths)?;
    remove::run(&mut ctx, worktree, opts)
}

/// When `timeout` from now ends; `None` for zero, which waits without end.
/// Fails for one too long to represent.
pub fn deadline(timeout: Duration) -> Result<Option<Instant>> {
    if timeout.is_zero() {
        return Ok(None);
    }
    match Instant::now().checked_add(timeout) {
        Some(at) => Ok(Some(at)),
        None => bail!("a timeout of {}s is too long", timeout.as_secs()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_parse() {
        assert_eq!(parse_duration("90s"), Ok(Duration::from_secs(90)));
        assert_eq!(parse_duration("10m"), Ok(Duration::from_secs(600)));
        assert_eq!(parse_duration("2h"), Ok(Duration::from_secs(7200)));
        assert_eq!(parse_duration("30"), Ok(Duration::from_secs(30)));
        assert_eq!(parse_duration("0"), Ok(Duration::ZERO));
        assert_eq!(parse_duration("1d"), Ok(Duration::from_secs(86_400)));
        assert!(parse_duration("1w").is_err());
        let huge = format!("{}d", u64::MAX / 86_400 + 1);
        assert_eq!(parse_duration(&huge), Err(format!("{huge:?} is too long")));
        assert!(parse_duration(&u64::MAX.to_string()).is_err());
        let overflow = format!("{}0s", u64::MAX);
        assert_eq!(
            parse_duration(&overflow),
            Err(format!("{overflow:?} is too long"))
        );
        assert!(parse_duration("m").is_err());
    }
}
