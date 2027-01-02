//! `Index` topic rows: the sidebar.

use chasm_model::config::GithubLevel;
use chasm_model::{
    ActionId, ApprovalMode, Harness, InterruptReason, ItemId, LiveState, PlanUsage, RequestId,
    RunSeq, SessionId, SubagentPhase, TaskId, TaskState, TerminalId,
};
use serde::{Deserialize, Serialize};

use crate::Action;

/// A subagent at work in a session, as the sidebar shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentSummary {
    /// The subagent: its task, and so its scope in the session.
    pub task: TaskId,
    /// What it was asked to do, in a few words.
    pub title: String,
    /// The model it runs, or was asked to run, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// A tool call of its own waits for the user's approval; else it
    /// works. One that ended isn't listed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_approval: bool,
    /// When its task started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_ms: Option<i64>,
    /// Its launch item, when its task names one. One without has no
    /// transcript of its own to open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<ItemId>,
}

impl SubagentSummary {
    /// Subagent `task` as `live`, which holds it, tells.
    pub fn of(task: &TaskState, live: &LiveState) -> Self {
        Self {
            task: task.id.clone(),
            title: chasm_model::one_line(&task.description),
            model: task.model.clone(),
            needs_approval: live.subagent_waits(&task.id),
            started_ms: task.started_ms,
            item: task.item.clone(),
        }
    }

    /// Where it is: [`SubagentPhase::Working`] or
    /// [`SubagentPhase::NeedsApproval`].
    pub fn phase(&self) -> SubagentPhase {
        match self.needs_approval {
            true => SubagentPhase::NeedsApproval,
            false => SubagentPhase::Working,
        }
    }

    /// Every subagent at work in `live` ([`LiveState::live_subagents`]).
    pub fn all(live: &LiveState) -> Vec<Self> {
        (live.live_subagents())
            .map(|task| Self::of(task, live))
            .collect()
    }
}

/// A registered project: chasmd's `projects` table key.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProjectId(pub String);

/// What a session is for. Only an ordinary one is in the lists of chats: the
/// sidebar's, History, search and whatever picks a chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SessionRole {
    /// A chat on its own.
    Ordinary {},
    /// A side chat of `of` ([`Action::StartSideChat`](crate::Action::StartSideChat)),
    /// which may be archived since. Unlike a
    /// [`parent`](SessionSummary::parent)'s, it shows beside that one.
    SideChat { of: SessionId },
    /// The chat of one run of an automation, which shows under it.
    AutomationRun {},
}

impl Default for SessionRole {
    fn default() -> Self {
        Self::Ordinary {}
    }
}

impl SessionRole {
    /// The session it is a side chat of, if it is one.
    pub fn side_chat_of(self) -> Option<SessionId> {
        match self {
            Self::SideChat { of } => Some(of),
            Self::Ordinary {} | Self::AutomationRun {} => None,
        }
    }

    pub fn is_side_chat(self) -> bool {
        self.side_chat_of().is_some()
    }

    /// Whether the lists of chats have it.
    pub fn is_ordinary(self) -> bool {
        matches!(self, Self::Ordinary {})
    }
}

/// One session in the sidebar. Changes on state transitions, never per
/// streamed token.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionSummary {
    pub id: SessionId,
    /// The agent the session runs.
    pub harness: Harness,
    /// Whether its agent asks before running commands and edits; only a
    /// harness with [`HarnessCaps::approvals_mode`](chasm_model::HarnessCaps)
    /// has the choice.
    #[serde(default, skip_serializing_if = "is_default")]
    pub approvals: ApprovalMode,
    /// The model the user chose for its turns from the next one on, one
    /// of those its agent lists; `None` until one is
    /// chosen, which leaves the agent's own default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The mode the user chose for its turns from the next one on, one of
    /// its harness's [`modes`](Harness::modes); `None` until one is chosen
    /// and once the agent left it on its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<chasm_model::AgentMode>,
    /// The reasoning effort the user chose for its turns from the next
    /// one on, one of its harness's [`efforts`](Harness::efforts); `None`
    /// until one is chosen, which leaves the agent's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// What its agent starts with where nothing is chosen, as chasmd reads
    /// the harness's own settings; only before its first run, after which
    /// the agent reports its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defaults: Option<StartDefaults>,
    /// For agents that require a restart to change approvals, the launch
    /// mode when it differs from [`Self::approvals`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_approvals: Option<ApprovalMode>,
    pub cwd: String,
    /// The agent that started this session, when one did (`chasm agent new`
    /// run inside it); it may be archived or gone since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<SessionId>,
    /// What it is for, and so where it shows.
    #[serde(default, skip_serializing_if = "is_default")]
    pub role: SessionRole,
    /// The automation's run it is the chat of, for that role.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_of: Option<crate::AutomationRunRef>,
    /// The project of [`Self::worktree`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    /// The worktree its cwd is in: the deepest listed one holding it,
    /// symlinks resolved, a folder project's only if it is the folder
    /// itself; of the Homes, only its profile's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<WorktreeRef>,
    /// The profile whose session it is, which its agent runs with; empty
    /// from a peer that doesn't say.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub profile: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub status: SessionStatus,
    /// How long its turn has worked, or its last turn worked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock: Option<TurnClock>,
    /// What the session needs from the user, if anything: its most
    /// pressing outstanding cause. Independent of [`Self::status`], the
    /// draft and the queue. A completed turn whose report goes to the
    /// agents that prompted it is none: [`Self::completed`] and
    /// [`Self::unseen`] alone tell of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_attention: Option<EffectiveAttention>,
    /// The usage limit the session waits out, which asks nothing of the
    /// user; [`Self::effective_attention`] may hold another cause beside it.
    /// `None` for one set aside.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_limit: Option<UsageLimit>,
    /// Activity the user hasn't seen.
    #[serde(default)]
    pub unseen: bool,
    /// Its latest turn completed and no other has started: the user can
    /// mark it unread ([`Action::MarkUnread`](crate::Action::MarkUnread)).
    #[serde(default)]
    pub completed: bool,
    /// The latest turn ended in error, even if the user has seen it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub last_turn_failed: bool,
    /// What the user set aside the session as, if anything. A snoozed or
    /// archived session shows no attention:
    /// [`Self::effective_attention`] is `None` and it raises no edges.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disposition: Option<Disposition>,
    /// A run of the session the user asked to stop, while chasmd hasn't yet
    /// seen it end with nothing of it left. Its end draws no attention.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<RunStop>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_preview: Option<String>,
    #[serde(default)]
    pub queued: u32,
    /// What will wake it by itself, if anything will. `None` for an archived
    /// session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub armed: Option<Armed>,
    /// What the first background command its agent left running runs,
    /// on one line, while its process is up and no turn runs. Never a subagent:
    /// those are [`Self::subagents`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    /// The subagents at work in it, in start order, whether or not a
    /// turn runs; none once its process is down.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subagents: Vec<SubagentSummary>,
    /// One line describing the oldest open request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_request: Option<String>,
    /// All projected open requests, for confirming a project close.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_request_ids: Vec<RequestId>,
    /// It was never sent a prompt, queued ones included, and continues no
    /// other conversation, as a resume, fork or handover does.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unprompted: bool,
    pub created_ms: i64,
    /// When it last changed state: its turn started or ended, or went on
    /// after a wait on the user, such a wait began or ended, its background
    /// work was all done, or its run ended. The progress of background work
    /// and of a turn leaves it, and so does a clean stop while it did nothing. `None` before any, and from a chasmd that
    /// doesn't say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_ms: Option<i64>,
    /// When it was last active, background work included: never before it was created, nor before a
    /// prompt that waits for its first run.
    pub last_activity_ms: i64,
}

/// What a session has armed that can wake its agent without the user. As a
/// repeating one runs only [`Self::next_ms`] changes. What is paused isn't
/// armed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Armed {
    /// The wake-ups that wake the agent once.
    #[serde(default, skip_serializing_if = "is_default")]
    pub wake_ups: u32,
    /// When the first of them is due.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake_at_ms: Option<i64>,
    /// The repeating wake-ups.
    #[serde(rename = "heartbeats", default, skip_serializing_if = "is_default")]
    pub repeating: u32,
    /// How often the only repeating wake-up does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<crate::WakeupCadence>,
    /// When the next of all the wake-ups is due, those that repeat too.
    /// `None` from a chasmd that doesn't say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_ms: Option<i64>,
    /// It watches CI.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ci: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub watches: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Disposition {
    /// Snoozed at `since_ms` until `until`.
    Snoozed {
        until: crate::action::SnoozeUntil,
        since_ms: i64,
    },
    /// Archived at `since_ms`: out of the Focus list until restored. While
    /// its run stops, [`SessionSummary::stop`] shows it.
    Archived { since_ms: i64 },
}

/// A stop of run `run` asked for at `since_ms`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunStop {
    pub run: RunSeq,
    pub since_ms: i64,
    pub state: StopState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StopState {
    /// chasmd is ending the run and its processes.
    Stopping {},
    /// The stop hasn't completed for a while; chasmd keeps trying.
    Failed { detail: String },
}

/// A session's turn clock, which counts work: it pauses while the turn
/// waits on the user's answer to a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TurnClock {
    /// A turn works, since `since_ms`, after `prior_ms` of work before it
    /// waited on the user.
    Working {
        since_ms: i64,
        #[serde(default, skip_serializing_if = "is_default")]
        prior_ms: i64,
    },
    /// A request has waited on the user since `since_ms`; the turn it
    /// paused, if one runs, had worked `worked_ms`.
    Waiting {
        since_ms: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worked_ms: Option<i64>,
    },
    /// No turn runs; the latest one worked `worked_ms`.
    Ended { worked_ms: i64 },
}

impl TurnClock {
    /// The turn's work as of `now_ms`, if known.
    pub fn worked_ms(&self, now_ms: i64) -> Option<i64> {
        match *self {
            Self::Working { since_ms, prior_ms } => Some(prior_ms + (now_ms - since_ms).max(0)),
            Self::Waiting { worked_ms, .. } => worked_ms,
            Self::Ended { worked_ms } => Some(worked_ms),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionStatus {
    /// Allocated, no run yet.
    New {},
    /// A run is live and its agent waits for a prompt.
    Idle {},
    Working {},
    /// Waiting on an open request.
    Blocked {},
    /// No process: its latest run ended, as `outcome` says, at `at_ms`.
    /// Sending starts a new one, which resumes the conversation.
    Ended {
        outcome: chasm_model::RunOutcome,
        at_ms: i64,
        /// The user stopped it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        stopped: bool,
        /// A prompt sent to it is starting a new run.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        starting: bool,
        /// The end cut work short or left prompts unsent: the user may
        /// have something to redo.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        lost: bool,
        /// The machine restarted since, which `outcome` may not say.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        rebooted: bool,
    },
    /// The last run failed to start or crashed.
    Failed {
        message: String,
    },
}

/// A provider's usage limit a session waits out: until its reset, and past
/// it while chasmd is about to continue the turn the limit failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageLimit {
    pub resets_at_ms: i64,
    /// chasmd continues the turn the limit failed once it resets.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub continues: bool,
}

/// A session's most pressing outstanding cause. Within a session, the
/// oldest open request comes first, then a rate limit, a lost or failed
/// run, an unseen failure, inline questions and an unread completion.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveAttention {
    pub rank: AttentionRank,
    pub reason: AttentionReason,
    /// Names the cause and session for good. Each request, inline question,
    /// turn, run or rate limit episode has its own ID.
    pub cause_id: String,
    /// When the cause arose, in evidence time. Later output, drafts and
    /// the queue don't change it.
    pub cause_ms: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum AttentionRank {
    /// A completed turn newer than what the user has seen.
    FinishedUnread,
    /// The session needs the user's attention, even if work can continue.
    NeedsYou,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AttentionReason {
    /// A local CLI is waiting for private input.
    Secret {},
    /// A tool call waits for approval.
    Approval { tool: String },
    /// The agent asked the user a question.
    Question {},
    /// A request chasm can't answer for the user.
    UnsupportedRequest { subtype: String },
    /// The provider's usage limit stopped the session, and it is the
    /// user's to go on: the provider gave no reset time, or the reset has
    /// passed and chasmd doesn't continue the turn the limit failed. One
    /// that is waited out is a [`SessionSummary::usage_limit`].
    RateLimited {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resets_at_ms: Option<i64>,
    },
    /// The latest turn ended in an error. The message is bounded.
    TurnFailed { message: String },
    /// The latest turn didn't run: the agent wants the user to sign in.
    SignedOut {},
    /// The latest run failed to start. The message is bounded.
    SpawnFailed { message: String },
    /// The latest run was lost: chasm lost it without seeing it exit, or
    /// the agent exited during a turn, by a signal or with a failure
    /// status (`interrupt` is `None`).
    RunLost {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        interrupt: Option<InterruptReason>,
    },
    /// The setup of the new worktree it was made in stopped short, and
    /// holds its prompts until it is retried or continued. `message` says
    /// why its step failed, bounded; none when chasmd stopped while it ran.
    SetupStopped {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    /// The latest turn completed.
    TurnCompleted {},
}

impl AttentionReason {
    pub fn rank(&self) -> AttentionRank {
        match self {
            Self::TurnCompleted {} => AttentionRank::FinishedUnread,
            _ => AttentionRank::NeedsYou,
        }
    }

    /// Whether the agent asks the user something and waits for the answer.
    pub fn is_request(&self) -> bool {
        matches!(
            self,
            Self::Secret {}
                | Self::Approval { .. }
                | Self::Question {}
                | Self::UnsupportedRequest { .. }
        )
    }

    /// Whether an automation's run can't go on without the user: its agent
    /// [asks](Self::is_request), or its setup stopped short.
    pub fn holds_run(&self) -> bool {
        self.is_request() || matches!(self, Self::SetupStopped { .. })
    }
}

/// A worktree of a project, as [`WorktreeRow`] and
/// [`Key::Worktree`](crate::Key::Worktree) name it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WorktreeRef {
    pub project: ProjectId,
    pub path: String,
}

/// One terminal in the sidebar. Changes on lifecycle and metadata changes,
/// never per byte of output.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalRow {
    pub id: TerminalId,
    /// The worktree the terminal belongs to, fixed at creation. The shell's
    /// own directory is [`Self::cwd`]. A
    /// [`TerminalKind::GlobalPopup`] belongs to none: its project is
    /// empty and its path is the home directory it starts in.
    pub worktree: WorktreeRef,
    pub kind: TerminalKind,
    /// The profile a [`TerminalKind::GlobalPopup`] is of, whose accounts
    /// it runs with; `None` for a worktree's terminal, which runs with its
    /// project's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The current run: with [`Self::id`], the PTY shim to attach to.
    pub run: RunSeq,
    pub lifecycle: TerminalLifecycle,
    /// Set by the shell (OSC 0/2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The shell's working directory as it reports it (OSC 7).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// The name of the foreground process.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreground: Option<String>,
    pub created_ms: i64,
    /// When the terminal last produced output, coarsely.
    pub last_activity_ms: i64,
    /// The run's bell count; 0 before its first bell. A bell is a rise of
    /// it within one run: a snapshot's value is a baseline, not a bell.
    #[serde(default)]
    pub bell_seq: u64,
    /// The last command the shell reported finished (OSC 133 `D`). Like
    /// [`Self::bell_seq`], a rise of its `seq` within one run is a
    /// completion, and a snapshot's value is a baseline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_command: Option<CommandEnd>,
    /// The command the current run was started with, for a terminal made to
    /// run one (`chasm terminal create`); `None` for an interactive shell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<TerminalCommand>,
}

/// A command a terminal's run was started with: one `-c` argument to the
/// user's shell. A terminal never runs it again by itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalCommand {
    pub command: String,
    /// The name it was given, also used for a new tab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// A command the shell reported finished.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandEnd {
    /// Counts the completions chasmd has seen of the run, from 1. Starts
    /// again when a chasmd starts.
    pub seq: u64,
    /// The command's exit status, when the shell reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<i32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TerminalKind {
    /// A shell the user created; a worktree may have any number.
    Shell,
    /// The worktree's popup shell; at most one per worktree is live.
    Popup,
    /// A command run once over the window by a configured popup. It is
    /// in no layout and is closed when its result is read.
    CommandPopup,
    /// A profile's global popup shell, shown over every worktree when
    /// `terminal.popup_scope` is `global`; at most one per profile is
    /// live. It belongs to no worktree.
    GlobalPopup,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TerminalLifecycle {
    /// Made while its worktree is set up, and not started yet: a shell
    /// starts once the worktree has its files, and a command once setup
    /// ends, or with [`crate::Action::StartTerminal`].
    Waiting {},
    /// Reserved; the shell isn't running yet.
    Starting {},
    Running {},
    /// The shell exited, with its status or the signal that ended it.
    Exited {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<i32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signal: Option<i32>,
    },
    /// The run failed to start or was lost.
    Failed {
        message: String,
    },
    /// chasmd can't reach the run's shim, for the reason in `message`. The
    /// shell may still be running; the run can go on to any other state.
    Blocked {
        message: String,
    },
}

/// What a project is: a git repository, or a plain folder with no
/// worktrees.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectKind {
    #[default]
    Git,
    /// A directory outside every repository. It has one worktree, the
    /// folder itself, with no branch, and owns only that exact directory,
    /// not those under it.
    Folder,
    /// The home directory, a folder project each profile has its own of.
    /// chasm never sets up git in it.
    Home,
}

impl ProjectKind {
    /// Whether it is a folder project, Home included: no git, no
    /// worktrees but its one.
    pub fn is_folder(self) -> bool {
        self != Self::Git
    }

    /// Whether it is a git repository.
    pub fn is_git(&self) -> bool {
        *self == Self::Git
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormerCheckout {
    pub path: String,
    pub branch: Option<String>,
    pub sessions: Vec<SessionId>,
    pub removed: bool,
    pub available: bool,
    pub can_recreate: bool,
    /// The snapshot ref of the newest removal of a worktree at this path,
    /// when the checkout can't be recreated and restoring the snapshot
    /// puts it back at this path, so its sessions go on there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<String>,
}

impl FormerCheckout {
    /// What brings the checkout, one of `project`, back at its path, so
    /// that its sessions go on there; `None` if nothing does.
    pub fn way_back(&self, project: &ProjectId) -> Option<Action> {
        if self.available {
            return None;
        }
        match (&self.branch, &self.snapshot) {
            (Some(branch), _) if self.can_recreate => Some(Action::RecreateWorktree {
                worktree: WorktreeRef {
                    project: project.clone(),
                    path: self.path.clone(),
                },
                branch: branch.clone(),
            }),
            (_, Some(snapshot)) => Some(Action::RestoreWorktree {
                project: project.clone(),
                snapshot: snapshot.clone(),
            }),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRow {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub former: Vec<FormerCheckout>,
    pub id: ProjectId,
    #[serde(default, skip_serializing_if = "is_default")]
    pub kind: ProjectKind,
    pub name: String,
    /// The user's display-name override for the project, if set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renamed: Option<String>,
    /// The main worktree, or the folder of a folder project.
    pub root: String,
    /// The canonical common git directory, which identifies the
    /// repository; `None` for a folder project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub common_git_dir: Option<String>,
    /// The harness of the project's latest new session, if it had one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_harness: Option<Harness>,
    /// The profile whose project it is; `None` until one is chosen for a
    /// project outside every profile's roots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The user muted it: its agents and terminals raise no banner and
    /// play no sound, whatever they need. What draws attention inside the
    /// app is as for any project.
    #[serde(default, skip_serializing_if = "is_default")]
    pub muted: bool,
    /// The user hid the line that says which `.env` files a new worktree
    /// lacks ([`FetchReq::MissingEnv`](crate::FetchReq::MissingEnv)).
    #[serde(default, skip_serializing_if = "is_default")]
    pub env_hint_hidden: bool,
    /// The icon the user chose for it, over the first of `images`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<ProjectIcon>,
    /// The images among the repository's files that could be its icon,
    /// the likeliest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ProjectImage>,
    /// Its repository on GitHub, and what is new there; `None` without one,
    /// while nothing is known of it, and while `gh` is missing or signed out
    /// unless the project is Off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github: Option<ProjectGithub>,
    /// chasmd hasn't read its worktrees since it started, so that one
    /// isn't listed doesn't mean it is gone. False once they were read, or
    /// couldn't be.
    #[serde(default, skip_serializing_if = "is_default")]
    pub worktrees_unread: bool,
    /// chasmd hasn't looked for `images` since it started, so that none are
    /// listed doesn't mean there are none. False once it has, or couldn't.
    #[serde(default, skip_serializing_if = "is_default")]
    pub images_unread: bool,
}

/// An icon the user chose for a project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProjectIcon {
    /// The image file at an absolute path.
    Image { path: String },
    /// The first letter of its name.
    Letter {},
    /// A single emoji.
    Emoji { emoji: String },
}

/// An image file that could stand for a project.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProjectImage {
    pub path: String,
    /// Its counterpart for dark backgrounds, if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dark: Option<String>,
    /// When either file last changed, so that a client reads them again.
    #[serde(default, skip_serializing_if = "is_default")]
    pub modified_ms: i64,
}

/// A project's repository on GitHub, and what is new there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectGithub {
    /// The repository's web URL.
    pub url: String,
    /// The project's own level; `None` follows the config.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice: Option<GithubLevel>,
    /// The level in force, once known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<GithubLevel>,
    pub new_issues: u32,
    pub new_prs: u32,
    pub open_issues: u32,
    pub open_prs: u32,
}

impl ProjectRow {
    /// What human-facing surfaces call the project: its custom name if set,
    /// otherwise its directory-derived name.
    pub fn display_name(&self) -> &str {
        self.renamed.as_deref().unwrap_or(&self.name)
    }
}

/// The agent watching this PR and the token needed to stop its watch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiWatcher {
    pub session: chasm_model::SessionId,
    pub generation: String,
    pub interrupted: bool,
}
/// A worktree of a project, from `git worktree list`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeRow {
    pub project: ProjectId,
    pub path: String,
    /// `None` for a detached HEAD.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    #[serde(default)]
    pub main: bool,
    /// The branch it rebases or merges onto: its recorded base, else the
    /// main branch. If it started from a commit that is neither a branch
    /// nor part of main, that one's short hash, and rebasing or merging it
    /// needs a target. Absent for the main worktree or a detached HEAD, and
    /// until read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub prunable: bool,
    /// Everything since the worktree's base, committed or not, which is
    /// the Branch scope of the changes panel; absent until read or when
    /// git couldn't tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<DiffStat>,
    /// The part of the changes not committed yet, against HEAD: the
    /// Uncommitted scope of the changes panel. Absent with `diff`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uncommitted: Option<DiffStat>,
    /// Commits from the base to HEAD; 0 for the main checkout.
    #[serde(default, skip_serializing_if = "no_commits")]
    pub commits: u64,
    /// When its HEAD commit was made, its committer date, in Unix
    /// milliseconds: read with `diff`, absent until then or when git
    /// couldn't tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub committed_ms: Option<i64>,
    /// When it was checked out, in Unix milliseconds; absent for a folder
    /// project's, or when the file system can't tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_ms: Option<i64>,
    /// The branch's pull request on GitHub; absent when it has none, or
    /// chasmd can't tell (no GitHub remote, no `gh`, not signed in).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<PullRequest>,
    /// The number of the GitHub issue it was made for
    /// ([`Action::CreateWorktree`](crate::Action::CreateWorktree)), while
    /// the project is of that issue's repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue: Option<u64>,
    /// How the main checkout's branch stands to the remote branch it
    /// tracks; absent for other worktrees, one that tracks none, and until
    /// read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<UpstreamRow>,
}

/// The remote branch a main checkout's branch tracks. chasmd asks the
/// remote for new commits every few minutes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpstreamRow {
    /// `<remote>/<branch>`, such as `origin/main`.
    pub name: String,
    /// The commits it has that the branch lacks; absent until the remote
    /// answered, and while the last check failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behind: Option<u64>,
    /// The commits the branch has that it lacks.
    #[serde(default, skip_serializing_if = "no_commits")]
    pub ahead: u64,
    /// The last check failed.
    #[serde(default)]
    pub failed: bool,
    /// With `failed`, when the remote last answered, in Unix milliseconds;
    /// absent if it hasn't since chasmd started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_ms: Option<i64>,
}

/// A merge of a worktree's branch, keyed by the action that asked for it:
/// published while it waits its turn and runs, and for a while after. One
/// that failed for an agent stays until that worktree's next merge or its
/// removal; one that landed stays until its target has been quiet for a
/// moment. chasmd keeps none of them across a restart.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeMergeRow {
    pub id: ActionId,
    pub worktree: WorktreeRef,
    pub branch: String,
    pub into: String,
    /// The agent that asked for it, if one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<SessionId>,
    pub asked_ms: i64,
    /// Which try to merge the branch into `into` this is since the last
    /// one that landed, from 1.
    pub attempt: u32,
    pub state: MergeState,
    /// Why the try before this one failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<MergeFailure>,
}

impl WorktreeMergeRow {
    /// Whether it waits its turn or runs.
    pub fn active(&self) -> bool {
        matches!(
            self.state,
            MergeState::Queued { .. } | MergeState::Running { .. }
        )
    }
}

/// Where a merge is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MergeState {
    /// It waits for other merges into the same branch.
    Queued {
        /// The branches that go first, in order, the running one included.
        ahead: Vec<String>,
    },
    Running {
        /// When its turn came.
        started_ms: i64,
        /// The branch was rebased onto the target first.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        rebased: bool,
        /// When its first `pre_merge` hook started.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        checks_ms: Option<i64>,
        /// The `pre_merge` hook running now.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hook: Option<MergeHook>,
        /// How long merges into the target usually take once their turn
        /// comes: the median of the latest that landed, once there are a
        /// few.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        usual_ms: Option<i64>,
    },
    Failed(MergeFailure),
    Landed {
        /// The branch's commit that landed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        head: Option<String>,
        /// The commits the target gained, if git counted them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        commits: Option<u64>,
        /// The worktree is gone, so another one at its path isn't this one.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        removed: bool,
        /// When the row goes, once no other merge into the target waits or
        /// runs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until_ms: Option<i64>,
    },
}

/// A `pre_merge` hook a merge runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeHook {
    /// Its command's first line.
    pub command: String,
    /// Which of the merge's `count` hooks it is, from 1.
    pub index: u32,
    pub count: u32,
    pub started_ms: i64,
    /// The latest line it printed, cut short if long.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<String>,
}

/// Why a merge landed nothing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeFailure {
    pub at_ms: i64,
    /// How long it ran once its turn came.
    pub ran_ms: i64,
    /// The turn that asked for the merge is over, so nothing its agent
    /// does now is known to be about it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub turn_over: bool,
    pub why: MergeFailed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MergeFailed {
    /// A `pre_merge` hook failed.
    Hook {
        /// Its command's first line.
        command: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exit_code: Option<i32>,
        /// It was stopped at its time limit.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timed_out: bool,
        /// The last lines it printed, each cut short if long.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        output: Vec<String>,
    },
    /// Rebasing onto the target conflicts in these files.
    Conflict { files: Vec<String> },
    /// Something else stood in the way, such as uncommitted changes.
    Refused { message: String },
}

/// A worktree operation: a create, restore or removal chasmd runs as a
/// plan of steps, keyed by the action that started it. Published while it
/// runs, and after it fails or is interrupted until it is retried,
/// continued or dismissed; removed once it succeeds. Updated when a step
/// starts or ends, and with new output or progress at most ten times a
/// second.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeOpRow {
    pub id: ActionId,
    pub kind: WorktreeOpKind,
    pub project: ProjectId,
    /// The worktree's path, as it is or will be.
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Each step's label, in order.
    pub steps: Vec<String>,
    /// The step running, or the one it stopped at; `steps.len()` once
    /// every step is done.
    pub step: u32,
    pub state: WorktreeOpState,
    /// The action that started its current or last run: the operation's
    /// own, or a retry or continue of it. Retry, Continue, Stop and
    /// Dismiss name it, so they act on the run they were shown.
    pub attempt: ActionId,
    /// What a create's step is, or was when it stopped; absent once every
    /// step is done, and for a removal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<SetupStage>,
    /// The whole command of the `pre_remove` hook a removal is at, whose
    /// first line the step's name in `steps` is; absent for other steps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hook: Option<String>,
    /// How far the running step is, where git says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<StepProgress>,
    /// When the running step started.
    #[serde(default)]
    pub step_started_ms: i64,
    /// The worktree is listed and doesn't have its files yet: stopping or
    /// dismissing the create undoes it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub placed: bool,
    /// The session a create made in the worktree, or the one a move takes
    /// there; its prompts wait while this row is there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionId>,
    /// The agent that started the session a create is about to make in the
    /// worktree: its [`SessionSummary::parent`] to be. Absent once `session`
    /// is there, or if it couldn't be made yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead: Option<SessionId>,
    /// `session` was there before and moves to the worktree
    /// ([`crate::Action::MoveSession`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moves: Option<SessionMove>,
    /// The step it stopped at may be skipped with
    /// [`crate::Action::ContinueWorktreeOp`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub can_continue: bool,
    /// The latest output lines, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub log: Vec<String>,
    /// Older lines were dropped from `log`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub log_truncated: bool,
    /// What the user should know of a step that went on regardless.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// When its current or last run started.
    pub started_ms: i64,
}

impl WorktreeOpRow {
    pub fn worktree(&self) -> WorktreeRef {
        WorktreeRef {
            project: self.project.clone(),
            path: self.path.clone(),
        }
    }

    /// Whether it stopped short, and waits for what the user makes of it.
    pub fn stopped(&self) -> bool {
        matches!(
            self.state,
            WorktreeOpState::Failed { .. } | WorktreeOpState::Interrupted {}
        )
    }
}

/// A session's move to an operation's worktree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionMove {
    /// The branch it moves from, or the directory's name without one.
    pub from: String,
    /// The path of the worktree it moves from.
    pub from_path: String,
    /// It has moved: what is left is the worktree's setup. Until then it is
    /// where it was, and the move can be cancelled or given up.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub moved: bool,
    /// The old worktree's uncommitted changes come along.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub with_changes: bool,
}

/// What a step of a create does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SetupStage {
    /// Fetches the branch from `remote`.
    Fetch { remote: String },
    /// Writes the branch's files into the worktree.
    Checkout {},
    /// Runs a `post_create` hook, which the step's name in
    /// [`WorktreeOpRow::steps`] is.
    Hook {},
    /// Copies and links files, or names the branch.
    Setup {},
    /// Moves a session to a worktree that was there already.
    Move {},
}

/// How far a step is, as git counts it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepProgress {
    pub done: u64,
    pub total: u64,
    /// The bytes received so far by a fetch, which has no known total.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
}

impl StepProgress {
    pub fn percent(&self) -> u64 {
        (self.done * 100 / self.total.max(1)).min(100)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorktreeOpKind {
    Create,
    Restore,
    Remove,
    /// Moves a session to a worktree that was there already; a move to a
    /// new one is a `Create`.
    Move,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorktreeOpState {
    /// A move waits for its session's turn to end before its first step.
    Waiting {},
    Running {},
    /// A stop was asked for; the step hasn't ended yet.
    Stopping {},
    /// Its step failed; [`crate::Action::RetryWorktreeOp`] runs it again.
    Failed {
        failure: crate::WorktreeFailure,
    },
    /// chasmd stopped while it ran.
    Interrupted {},
}

/// A worktree branch's pull request, as chasmd last read it from GitHub.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch: Option<CiWatcher>,
    pub number: u64,
    pub url: String,
    pub state: PrState,
    /// The rollup of its head commit's checks; absent when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<Checks>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<Review>,
    /// The commit its head branch points at, or did when it was merged or
    /// closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
    /// What it merges into.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<PrBase>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The branch it merges from, as named in its head repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_branch: Option<String>,
    /// When GitHub last saw it change, in Unix milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_ms: Option<i64>,
    /// Whether it merges without conflicts; absent while GitHub hasn't
    /// worked it out, and once it is merged or closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mergeable: Option<bool>,
    /// How many of its head commit's checks pass, fail and run, of those
    /// GitHub listed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_counts: Option<CheckCounts>,
    /// Its failing checks, then its running ones, a few at most.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub check_runs: Vec<PrCheck>,
    /// The reviewers who approved or asked for changes, then those whose
    /// review is requested, each with that as their review.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reviewers: Vec<PrReviewer>,
}

/// How many of a pull request's checks are in each state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckCounts {
    #[serde(default)]
    pub passing: u32,
    #[serde(default)]
    pub failing: u32,
    #[serde(default)]
    pub pending: u32,
}

/// One of a pull request's checks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrCheck {
    pub name: String,
    pub state: Checks,
    /// Where its details are, an `https` URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// A user or team and their part in a pull request's review.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrReviewer {
    /// A user's login, or a team's name.
    pub name: String,
    pub review: Review,
}

/// The branch a pull request merges into, and its repository.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrBase {
    /// The repository's owner and name, lowercased.
    pub owner: String,
    pub name: String,
    pub branch: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrState {
    #[default]
    Open,
    Draft,
    Merged,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Checks {
    Passing,
    Failing,
    Pending,
}

/// What reviews the pull request needs or got.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Review {
    Approved,
    ChangesRequested,
    Required,
}

fn no_commits(n: &u64) -> bool {
    *n == 0
}

/// A worktree's changes, committed, staged, unstaged, and untracked files
/// that aren't ignored, against its base: HEAD for the main checkout, and
/// the merge base with its target branch for a linked worktree, falling
/// back to the main checkout's HEAD when no target is known.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffStat {
    pub files: u64,
    pub added: u64,
    pub deleted: u64,
}

/// The `Index` topic's daemon row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonRow {
    pub phase: DaemonPhase,
    /// Whether chasmd can start each harness's agents, every harness once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub harnesses: Vec<HarnessRow>,
    /// How much of the user's plan each harness's sessions last reported
    /// used, one entry per harness that reported any, in harness order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub usage: Vec<HarnessUsage>,
    /// Why the last Claude agent chasmd started went without chasm's plugin,
    /// the skill that teaches it `chasm terminal`: chasmd couldn't write it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_problem: Option<String>,
    /// The disk chasmd's data is on is full: agents wait until what they
    /// print can be saved.
    #[serde(default, skip_serializing_if = "is_default")]
    pub disk_full: bool,
    /// The profiles config.yaml sets, in its order; none when it sets
    /// none, everything being the one implicit profile's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<ProfileRow>,
}

/// A profile: an account's settings that its projects and sessions run
/// with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileRow {
    pub id: String,
    pub label: String,
    /// `#rrggbb`.
    pub color: String,
    /// The directories whose projects are its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roots: Vec<String>,
    /// The profile shown at first, and offered first for a directory
    /// outside every root.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub default: bool,
    /// Whether it can start each harness's agents, every harness once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub harnesses: Vec<HarnessRow>,
}

/// The latest plan usage a harness's sessions reported.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessUsage {
    pub harness: Harness,
    pub usage: PlanUsage,
    /// The account signed in to the harness in the active profile, as
    /// the harness's own files name it; `None` when they name none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<Account>,
}

/// Who a harness is signed in as.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    /// The account's email address.
    pub email: String,
    /// The subscription's name, such as `Max` or `Plus`, where known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
}

/// Whether chasmd can start `harness`'s agents.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessRow {
    pub harness: Harness,
    pub availability: Availability,
    /// The shell command that signs in to it interactively in a terminal,
    /// with the profile's environment: its own login command, run by the
    /// path chasmd starts it from. Empty where chasmd can't start it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sign_in: String,
}

/// The model, permission mode and reasoning effort a session's agent
/// starts with when none is chosen, by the agent's own names: what its
/// settings say, else the default known to apply; `None` where neither is
/// known before it runs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartDefaults {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_disabled: bool,
    /// The catalog entry for the chosen or default model, so a new chat
    /// can draw its name and effort scale before its Live snapshot arrives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listed_model: Option<Box<chasm_model::ModelOption>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<Preset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<Preset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<Preset>,
    /// For a session that never ran, what each other harness would start
    /// with in its place, so a change of harness shows them at once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub others: Vec<(Harness, StartDefaults)>,
    /// For a session that never ran, the model and effort the user last
    /// picked for the harness, which a change to it chooses. In `others`,
    /// `listed_model` and `effort` are that model's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picked: Option<StartPick>,
}

/// A model and effort the user last picked, as far as a new chat can start
/// with them; `None` follows the harness's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartPick {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

/// One of a session's [`StartDefaults`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Preset {
    /// The user's settings for the harness name it.
    Set { value: String },
    /// Nothing names it, and the harness's built-in default is this.
    Fallback { value: String },
}

impl Preset {
    pub fn value(&self) -> &str {
        match self {
            Self::Set { value } | Self::Fallback { value } => value,
        }
    }
}

/// Whether a harness can run, and why not.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Availability {
    Ready {},
    /// Its command isn't installed: not on `path`, the `PATH` chasmd
    /// looked in, when set.
    Missing {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        path: String,
    },
    /// The profile can't run it: it's turned off there, or a directory
    /// the profile names for it is missing.
    Unavailable {
        reason: String,
    },
    /// It is installed, but its own status command says no account is
    /// signed in to it in the profile; the row's `sign_in` signs in.
    SignedOut {},
}

impl Availability {
    pub fn ready(&self) -> bool {
        matches!(self, Self::Ready {})
    }
}

pub(crate) fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DaemonPhase {
    /// Reattaching to runs and folding their evidence; actions wait.
    Recovering {
        done: u64,
        total: u64,
    },
    Ready {},
    /// Recovery found errors, or one arose since, that only a restart of
    /// chasmd retries; it takes no actions. One line per error.
    Failed {
        errors: Vec<String>,
    },
    ShuttingDown {},
}
