//! How `chasm agent` names sessions.
//!
//! An agent that isn't archived and whose directory is in a registered
//! worktree is addressed by that worktree's directory name, its handle:
//! `agent-cli` names the worktree's only such agent, and `agent-cli/1`,
//! `agent-cli/2` its agents in creation order when it has several. A
//! handle two projects share takes the project's name first,
//! `chasm:agent-cli`. Every session, archived or not, is also named by its
//! ID or a prefix of it that no other session's ID starts with, and by a
//! prompt's mention of it, `@session:<id>`. An archived session also goes
//! by its worktree's handle, even once the worktree is gone, while that
//! names nothing else. Nothing is guessed: an address that names no session
//! or several is an error listing the candidates.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};

use chasm_model::SessionId;
use chasm_protocol::{Disposition, ProjectId, Row, SessionRole, SessionSummary, WorktreeRef};

/// The fewest characters of an ID prefix taken as an address.
const MIN_PREFIX: usize = 4;
/// The fewest characters of an ID prefix `list` prints.
const SHOWN_PREFIX: usize = 8;

/// A session with how `chasm agent` names it.
#[derive(Clone, Debug)]
pub struct Agent {
    pub summary: SessionSummary,
    /// Its project's name, if registered.
    pub project: Option<String>,
    /// The shortest address naming it alone.
    pub address: String,
}

impl Agent {
    pub fn id(&self) -> SessionId {
        self.summary.id
    }

    pub fn archived(&self) -> bool {
        matches!(self.summary.disposition, Some(Disposition::Archived { .. }))
    }

    /// Whether it goes by its worktree's name. An automation's run goes by
    /// its ID alone, so that it never changes what another is called.
    fn by_worktree(&self) -> bool {
        !self.archived() && self.summary.role != (SessionRole::AutomationRun {})
    }

    /// The worktree's directory name, which addresses it.
    pub fn handle(&self) -> Option<&str> {
        self.summary.worktree.as_ref().and_then(|w| handle(&w.path))
    }
}

/// Every session the `Index` lists, addressed.
#[derive(Clone, Debug, Default)]
pub struct Agents {
    pub agents: Vec<Agent>,
    /// Each project's name.
    pub projects: HashMap<ProjectId, String>,
    /// Each project's main worktree, or folder.
    pub roots: HashMap<ProjectId, String>,
    /// Every registered worktree.
    worktrees: Vec<WorktreeRef>,
    folders: HashSet<ProjectId>,
}

impl Agents {
    /// `text` with the address of each session in the place of its ID.
    pub fn named(&self, text: &str) -> String {
        let mut named = text.to_owned();
        for (word, id) in sessions_in(text) {
            if let Some(agent) = self.agents.iter().find(|a| a.id() == id) {
                named = named.replace(word, &agent.address);
            }
        }
        named
    }
}

/// An address that names no session, or several.
#[derive(Debug, PartialEq, Eq)]
pub struct Unresolved {
    pub input: String,
    pub ambiguous: bool,
    /// Whether the candidates are archived agents.
    pub archived: bool,
    /// What it could have meant: each candidate's address and title.
    pub candidates: Vec<(String, String)>,
}

impl fmt::Display for Unresolved {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.ambiguous {
            true if self.archived => write!(
                f,
                "{:?} names several archived agents; use the ID of one, newest first:",
                self.input
            )?,
            true => write!(f, "{:?} names several agents; use one of:", self.input)?,
            false if self.candidates.is_empty() => {
                return write!(f, "no agent {:?}, and no agents are running", self.input);
            }
            false => write!(f, "no agent {:?}; agents:", self.input)?,
        }
        for (address, title) in &self.candidates {
            write!(f, "\n  {address}")?;
            if !title.is_empty() {
                write!(f, "  {title}")?;
            }
        }
        if !self.ambiguous {
            write!(f, "\n`chasm agent list --archived` has archived ones too")?;
        }
        Ok(())
    }
}

impl std::error::Error for Unresolved {}

/// The last component of a worktree's path.
pub fn handle(path: &str) -> Option<&str> {
    Path::new(path).file_name().and_then(|n| n.to_str())
}

impl Agents {
    pub fn of(rows: &[Row]) -> Self {
        let mut projects = HashMap::new();
        let mut roots = HashMap::new();
        let mut folders = HashSet::new();
        let mut worktrees = Vec::new();
        let mut sessions = Vec::new();
        for row in rows {
            match row {
                Row::Project(p) => {
                    projects.insert(p.id.clone(), p.name.clone());
                    roots.insert(p.id.clone(), p.root.clone());
                    if p.kind.is_folder() {
                        folders.insert(p.id.clone());
                    }
                }
                Row::Worktree(w) => worktrees.push(WorktreeRef {
                    project: w.project.clone(),
                    path: w.path.clone(),
                }),
                Row::Session(s) => sessions.push(s.clone()),
                _ => {}
            }
        }
        sessions.sort_by_key(|s| (s.created_ms, s.id));
        let mut agents: Vec<Agent> = sessions
            .into_iter()
            .map(|summary| Agent {
                project: summary
                    .project
                    .as_ref()
                    .and_then(|p| projects.get(p))
                    .cloned(),
                summary,
                address: String::new(),
            })
            .collect();
        let addresses = addresses(&agents, &projects);
        let handles: HashSet<_> = agents
            .iter()
            .filter(|a| a.by_worktree())
            .filter_map(Agent::handle)
            .collect();
        let mut ids: Vec<_> = agents.iter().map(|agent| agent.id().to_string()).collect();
        ids.sort_unstable();
        let named: Vec<String> = agents
            .iter()
            .map(|agent| {
                let id = agent.id().to_string();
                match addresses.get(&agent.id()).filter(|address| {
                    let prefix = address.to_ascii_uppercase();
                    let start = ids.partition_point(|id| id < &prefix);
                    prefix.len() < MIN_PREFIX
                        || !ids[start..]
                            .iter()
                            .take_while(|id| id.starts_with(&prefix))
                            .any(|other| other != &id)
                }) {
                    Some(address) => address.clone(),
                    None => shortest_prefix(&ids, &handles, &id),
                }
            })
            .collect();
        for (agent, address) in agents.iter_mut().zip(named) {
            agent.address = address;
        }
        Self {
            agents,
            projects,
            roots,
            worktrees,
            folders,
        }
    }

    /// How `session` is named: its agent's address, else its ID.
    pub fn name(&self, session: SessionId) -> String {
        self.agents
            .iter()
            .find(|a| a.id() == session)
            .map_or_else(|| session.to_string(), |a| a.address.clone())
    }

    /// The session `input` names: an archived one by its worktree's handle
    /// only if nothing else goes by it.
    pub fn resolve(&self, input: &str) -> Result<&Agent, Unresolved> {
        let unresolved = match self.resolve_listed(input) {
            Err(unresolved) if !unresolved.ambiguous => unresolved,
            resolved => return resolved,
        };
        match self.archived_by_handle(input).as_slice() {
            [] => Err(unresolved),
            [one] => Ok(one),
            many => Err(Unresolved {
                archived: true,
                ..self.unresolved(input, true, many)
            }),
        }
    }

    /// The session `input` names, an archived one only by its ID.
    fn resolve_listed(&self, input: &str) -> Result<&Agent, Unresolved> {
        let matches = self.matching(input);
        match matches.as_slice() {
            [one] => Ok(one),
            [] => {
                let live: Vec<&Agent> = self.agents.iter().filter(|a| a.by_worktree()).collect();
                Err(self.unresolved(input, false, &live))
            }
            many => Err(self.unresolved(input, true, many)),
        }
    }

    /// The archived agents whose worktree's handle is `input`, the latest
    /// archived first. Side chats come back with the chat they are of.
    fn archived_by_handle(&self, input: &str) -> Vec<&Agent> {
        let (project, name) = match input.split_once(':') {
            Some((project, name)) => (Some(project), name),
            None => (None, input),
        };
        let mut found: Vec<(i64, &Agent)> = (self.agents.iter())
            .filter(|a| a.summary.role.is_ordinary())
            .filter_map(|a| match a.summary.disposition {
                Some(Disposition::Archived { since_ms }) => Some((since_ms, a)),
                _ => None,
            })
            .filter(|(_, a)| {
                let (of, handle) = self.last_worktree(a);
                handle == Some(name) && project.is_none_or(|p| of == Some(p))
            })
            .collect();
        found.sort_by_key(|(since_ms, a)| std::cmp::Reverse((*since_ms, a.id())));
        found.into_iter().map(|(_, a)| a).collect()
    }

    /// The project's name and the handle of the worktree `agent` is in, or
    /// was in before it was removed.
    fn last_worktree<'a>(&'a self, agent: &'a Agent) -> (Option<&'a str>, Option<&'a str>) {
        if agent.summary.worktree.is_some() {
            return (agent.project.as_deref(), agent.handle());
        }
        // chasmd no longer says, so it is told from where the projects'
        // worktrees are.
        let cwd = Path::new(&agent.summary.cwd);
        let beside =
            (self.roots.iter()).map(|(id, root)| (id, format!("{root}__worktrees").into()));
        let linked = (self.worktrees.iter())
            .filter(|w| self.roots.get(&w.project) != Some(&w.path))
            .filter_map(|w| Some((&w.project, Path::new(&w.path).parent()?.to_path_buf())));
        let found = beside
            .chain(linked)
            .filter_map(|(id, dir): (_, PathBuf)| {
                let handle = cwd.strip_prefix(&dir).ok()?.iter().next()?.to_str()?;
                Some((dir.as_os_str().len(), id, handle))
            })
            .max_by_key(|(len, ..)| *len);
        match found {
            Some((_, id, handle)) => (self.projects.get(id).map(String::as_str), Some(handle)),
            None => (None, handle(&agent.summary.cwd)),
        }
    }

    fn matching(&self, input: &str) -> Vec<&Agent> {
        // A prompt's mention of a session, `@session:<id>`, names it by ID.
        // An automation's run isn't one to mention.
        if let Some(id) = input.strip_prefix("@session:") {
            let mut found = self.matching(id);
            found.retain(|a| a.summary.role != (SessionRole::AutomationRun {}));
            return found;
        }
        let mut matches = self.by_address(input);
        let prefix = input.to_ascii_uppercase();
        if prefix.len() >= MIN_PREFIX {
            for agent in &self.agents {
                let id = agent.id().to_string();
                if id == prefix {
                    return vec![agent];
                }
                if id.starts_with(&prefix) && !matches.iter().any(|a| a.id() == agent.id()) {
                    matches.push(agent);
                }
            }
        }
        matches
    }

    /// The worktree an agent address or a worktree name refers to.
    pub fn removal_worktree(&self, input: &str) -> anyhow::Result<&WorktreeRef> {
        match self.resolve_listed(input) {
            Ok(agent) => {
                let owned = agent.summary.worktree.as_ref();
                // Session lookup gives the full ID priority over a handle.
                if input.eq_ignore_ascii_case(&agent.id().to_string())
                    && self.matching_worktrees(input).any(|w| Some(w) != owned)
                {
                    anyhow::bail!(
                        "{input:?} names both an agent and a different worktree. \
                         Use `chasm worktree remove` with the worktree path."
                    );
                }
                owned.ok_or_else(|| {
                    anyhow::anyhow!("{} isn't in a registered worktree", agent.address)
                })
            }
            Err(unresolved) => match self.worktree(input) {
                Ok(worktree)
                    if !unresolved.ambiguous
                        || self
                            .matching(input)
                            .iter()
                            .all(|agent| agent.summary.worktree.as_ref() == Some(worktree)) =>
                {
                    Ok(worktree)
                }
                _ => Err(unresolved.into()),
            },
        }
    }

    /// The agents by worktree that `input` names as a handle: every
    /// agent of the worktree unless it picks one by number.
    fn by_address(&self, input: &str) -> Vec<&Agent> {
        let (project, rest) = match input.split_once(':') {
            Some((project, rest)) => (Some(project), rest),
            None => (None, input),
        };
        let (name, n) = match rest.rsplit_once('/') {
            Some((name, n)) => match n.parse::<usize>() {
                Ok(n) if n > 0 => (name, Some(n)),
                _ => return Vec::new(),
            },
            None => (rest, None),
        };
        let mut groups: BTreeMap<(ProjectId, String), Vec<&Agent>> = BTreeMap::new();
        for agent in self.agents.iter().filter(|a| a.by_worktree()) {
            let Some(worktree) = &agent.summary.worktree else {
                continue;
            };
            if agent.handle() != Some(name)
                || project.is_some_and(|p| agent.project.as_deref() != Some(p))
            {
                continue;
            }
            groups
                .entry((worktree.project.clone(), worktree.path.clone()))
                .or_default()
                .push(agent);
        }
        match n {
            // Several worktrees by that name: each of their agents.
            None => groups.into_values().flatten().collect(),
            Some(n) => groups
                .into_values()
                .filter_map(|agents| agents.get(n - 1).copied())
                .collect(),
        }
    }

    fn unresolved(&self, input: &str, ambiguous: bool, agents: &[&Agent]) -> Unresolved {
        Unresolved {
            input: input.to_owned(),
            ambiguous,
            archived: false,
            candidates: agents
                .iter()
                .map(|a| {
                    (
                        a.address.clone(),
                        a.summary.title.clone().unwrap_or_default(),
                    )
                })
                .collect(),
        }
    }

    /// The worktree `input` names by its handle, `project:handle`, or its
    /// path.
    pub fn worktree(&self, input: &str) -> Result<&WorktreeRef, String> {
        let found: Vec<_> = self.matching_worktrees(input).collect();
        match found.as_slice() {
            [one] => Ok(one),
            [] => Err(format!("no worktree {input:?}")),
            many => {
                let mut message = format!("{input:?} names several worktrees; use one of:");
                for w in many {
                    let project = self.projects.get(&w.project).map_or("?", String::as_str);
                    message += &format!("\n  {project}:{}", handle(&w.path).unwrap_or(&w.path));
                }
                Err(message)
            }
        }
    }

    fn matching_worktrees<'a>(&'a self, input: &str) -> impl Iterator<Item = &'a WorktreeRef> {
        let (project, name) = match input.split_once(':') {
            Some((project, name)) => (Some(project), name),
            None => (None, input),
        };
        self.worktrees.iter().filter(move |w| {
            (w.path == input || handle(&w.path) == Some(name))
                && project
                    .is_none_or(|p| self.projects.get(&w.project).map(String::as_str) == Some(p))
        })
    }

    /// The deepest listed worktree holding a history directory. A folder
    /// project owns only its root.
    pub fn worktree_holding(&self, cwd: &Path) -> Option<&WorktreeRef> {
        self.worktrees
            .iter()
            .filter(|w| match self.folders.contains(&w.project) {
                true => cwd == Path::new(&w.path),
                false => cwd.starts_with(&w.path),
            })
            .max_by_key(|w| w.path.len())
    }
}

/// The sessions that `text` names by their whole IDs.
pub fn sessions_in(text: &str) -> impl Iterator<Item = (&str, SessionId)> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| word.len() == ulid::ULID_LEN)
        .filter_map(|word| Some((word, word.parse().ok()?)))
}

/// The handle address of each agent that has one: not archived, in a
/// worktree, and in the only worktree of its project with that handle.
fn addresses(
    agents: &[Agent],
    projects: &HashMap<ProjectId, String>,
) -> HashMap<SessionId, String> {
    // Each worktree's agents, in creation order (`agents` is sorted).
    let mut groups: BTreeMap<(ProjectId, String), Vec<&Agent>> = BTreeMap::new();
    for agent in agents.iter().filter(|a| a.by_worktree()) {
        if let Some(w) = &agent.summary.worktree {
            groups
                .entry((w.project.clone(), w.path.clone()))
                .or_default()
                .push(agent);
        }
    }
    // How many of those worktrees each handle names, overall and per
    // project.
    let mut by_handle: HashMap<&str, usize> = HashMap::new();
    let mut by_project_handle: HashMap<(&str, &str), usize> = HashMap::new();
    for (project, path) in groups.keys() {
        let Some(h) = handle(path) else { continue };
        *by_handle.entry(h).or_default() += 1;
        if let Some(name) = projects.get(project) {
            *by_project_handle.entry((name, h)).or_default() += 1;
        }
    }
    let mut out = HashMap::new();
    for ((project, path), members) in &groups {
        let Some(h) = handle(path).filter(|h| !h.contains(':')) else {
            continue;
        };
        let base = match by_handle[h] {
            1 => h.to_owned(),
            _ => match projects.get(project) {
                Some(name)
                    if !name.contains(':')
                        && by_project_handle.get(&(name.as_str(), h)) == Some(&1) =>
                {
                    format!("{name}:{h}")
                }
                _ => continue,
            },
        };
        for (i, agent) in members.iter().enumerate() {
            let address = match members.len() {
                1 => base.clone(),
                _ => format!("{base}/{}", i + 1),
            };
            out.insert(agent.id(), address);
        }
    }
    out
}

/// The shortest prefix of `id`, at least [`SHOWN_PREFIX`] characters, that
/// no other session's ID starts with and no live worktree uses as a handle.
/// A full ID always resolves to its session.
fn shortest_prefix(ids: &[String], handles: &HashSet<&str>, id: &str) -> String {
    let index = ids.partition_point(|other| other.as_str() < id);
    // The longest shared prefix belongs to one of this ID's sorted neighbors.
    let shared = [ids[..index].last(), ids.get(index + 1)]
        .into_iter()
        .flatten()
        .map(|other| {
            id.chars()
                .zip(other.chars())
                .take_while(|(a, b)| a == b)
                .count()
        })
        .max()
        .unwrap_or(0);
    let first = (shared + 1).max(SHOWN_PREFIX);
    let len = (first..id.len())
        .find(|&len| !handles.contains(&id[..len]))
        .unwrap_or(id.len());
    id[..len].to_owned()
}

#[cfg(test)]
mod tests {
    use chasm_model::Harness;
    use chasm_protocol::{ProjectRow, SessionStatus, WorktreeRow};

    use super::*;

    fn project(id: &str, name: &str) -> Row {
        Row::Project(ProjectRow {
            former: Vec::new(),
            worktrees_unread: false,
            muted: false,
            env_hint_hidden: false,
            images_unread: false,
            id: ProjectId(id.into()),
            name: name.into(),
            renamed: None,
            root: format!("/code/{name}"),
            kind: Default::default(),
            common_git_dir: Some(format!("/code/{name}/.git")),
            last_harness: None,
            profile: None,
            icon: None,
            images: Vec::new(),
            github: None,
        })
    }

    fn worktree(project: &str, path: &str) -> Row {
        Row::Worktree(WorktreeRow {
            project: ProjectId(project.into()),
            path: path.into(),
            branch: None,
            head: None,
            main: false,
            base: None,
            locked: false,
            prunable: false,
            diff: None,
            uncommitted: None,
            commits: 0,
            committed_ms: None,
            created_ms: None,
            pr: None,
            issue: None,
            upstream: None,
        })
    }

    fn session(id: &str, project: &str, worktree: &str, created_ms: i64) -> SessionSummary {
        SessionSummary {
            parent: None,
            role: Default::default(),
            run_of: None,
            id: id.parse().unwrap(),
            harness: Harness::Claude,
            approvals: Default::default(),
            model: None,
            mode: None,
            effort: None,
            defaults: None,
            run_approvals: None,
            cwd: worktree.into(),
            project: Some(ProjectId(project.into())),
            worktree: Some(WorktreeRef {
                project: ProjectId(project.into()),
                path: worktree.into(),
            }),
            profile: String::new(),
            title: Some(format!("title of {id}")),
            status: SessionStatus::Idle {},
            clock: None,
            effective_attention: None,
            usage_limit: None,
            unseen: false,
            completed: false,
            last_turn_failed: false,
            disposition: None,
            stop: None,
            draft_preview: None,
            queued: 0,
            armed: None,
            unprompted: false,
            background: None,
            subagents: Vec::new(),
            open_request: None,
            open_request_ids: Vec::new(),
            created_ms,
            changed_ms: None,
            last_activity_ms: created_ms,
        }
    }

    const A: &str = "01JEB6R2A1B2C3D4E5F6G7H8J0";
    const B: &str = "01JEB6R2A1B2C3D4E5F6G7H8J1";
    const C: &str = "01JEB6S000000000000000000C";
    const D: &str = "01JEB7T000000000000000000D";
    const E: &str = "01JEB8V000000000000000000E";

    fn agents() -> Agents {
        let archived = SessionSummary {
            disposition: Some(Disposition::Archived { since_ms: 9 }),
            ..session(E, "p1", "/code/chasm__worktrees/agent-cli", 0)
        };
        let rows = vec![
            project("p1", "chasm"),
            project("p2", "aven"),
            worktree("p1", "/code/chasm"),
            worktree("p1", "/code/chasm__worktrees/agent-cli"),
            worktree("p1", "/code/chasm__worktrees/fix"),
            worktree("p2", "/code/aven"),
            worktree("p2", "/code/aven__worktrees/fix"),
            // Created second, numbered second.
            Row::Session(SessionSummary {
                cwd: "/code/chasm__worktrees/agent-cli/crates".into(),
                ..session(B, "p1", "/code/chasm__worktrees/agent-cli", 2)
            }),
            Row::Session(session(A, "p1", "/code/chasm__worktrees/agent-cli", 1)),
            Row::Session(session(C, "p1", "/code/chasm__worktrees/fix", 3)),
            Row::Session(session(D, "p2", "/code/aven__worktrees/fix", 4)),
            Row::Session(archived),
        ];
        Agents::of(&rows)
    }

    fn address(agents: &Agents, id: &str) -> String {
        let id: SessionId = id.parse().unwrap();
        agents
            .agents
            .iter()
            .find(|a| a.id() == id)
            .unwrap()
            .address
            .clone()
    }

    fn resolved(agents: &Agents, input: &str) -> String {
        agents.resolve(input).unwrap().id().to_string()
    }

    #[test]
    fn addresses_are_the_shortest_unique_names() {
        let agents = agents();
        assert_eq!(address(&agents, A), "agent-cli/1");
        assert_eq!(address(&agents, B), "agent-cli/2");
        assert_eq!(address(&agents, C), "chasm:fix");
        assert_eq!(address(&agents, D), "aven:fix");
        // Archived: by ID prefix only.
        assert_eq!(address(&agents, E), "01JEB8V0");
    }

    #[test]
    fn resolves_handles_numbers_projects_and_id_prefixes() {
        let agents = agents();
        assert_eq!(resolved(&agents, "agent-cli/2"), B);
        assert_eq!(resolved(&agents, "chasm:agent-cli/1"), A);
        assert_eq!(resolved(&agents, "aven:fix"), D);
        assert_eq!(resolved(&agents, A), A);
        assert_eq!(resolved(&agents, "01jeb7"), D);
        // An archived session, by its ID.
        assert_eq!(resolved(&agents, "01JEB8V"), E);
        // A prompt's mention of a session.
        assert_eq!(resolved(&agents, &format!("@session:{E}")), E);
        // An only agent goes by its bare handle.
        let one = Agents::of(&[
            project("p1", "chasm"),
            worktree("p1", "/code/chasm__worktrees/agent-cli"),
            Row::Session(session(A, "p1", "/code/chasm__worktrees/agent-cli", 1)),
        ]);
        assert_eq!(address(&one, A), "agent-cli");
        assert_eq!(resolved(&one, "agent-cli"), A);
    }

    #[test]
    fn an_archived_agent_goes_by_its_removed_worktrees_name_while_nothing_else_does() {
        let gone = |id, path: &str, since_ms| {
            Row::Session(SessionSummary {
                project: None,
                worktree: None,
                disposition: Some(Disposition::Archived { since_ms }),
                ..session(id, "p1", path, 1)
            })
        };
        let side = |of: &str| SessionRole::SideChat {
            of: of.parse().unwrap(),
        };
        let mut rows = vec![
            project("p1", "chasm"),
            project("p2", "aven"),
            worktree("p1", "/code/chasm"),
            worktree("p2", "/code/aven"),
            worktree("p2", "/trees/other"),
            gone(A, "/code/chasm__worktrees/fix/crates", 5),
            gone(C, "/trees/fix", 7),
            gone(D, "/code/chasm__worktrees/done", 6),
        ];
        // A side chat of it isn't another by that name.
        let Row::Session(mut chat) = gone(E, "/code/chasm__worktrees/done", 6) else {
            unreachable!()
        };
        chat.role = side(D);
        rows.push(Row::Session(chat));
        let agents = Agents::of(&rows);
        assert_eq!(resolved(&agents, "done"), D);
        assert_eq!(resolved(&agents, "chasm:fix"), A);
        assert_eq!(resolved(&agents, "aven:fix"), C);
        assert!(agents.resolve("crates").is_err());
        let both = agents.resolve("fix").unwrap_err();
        assert!(both.ambiguous && both.archived);
        let listed: Vec<_> = both.candidates.iter().map(|c| c.0.as_str()).collect();
        assert_eq!(listed, [address(&agents, C), address(&agents, A)]);

        // A live agent takes the name, and a worktree without one is still
        // what `remove` removes.
        rows.push(worktree("p2", "/trees/done"));
        let agents = Agents::of(&rows);
        assert_eq!(agents.removal_worktree("done").unwrap().path, "/trees/done");
        rows.push(Row::Session(session(B, "p2", "/trees/done", 9)));
        assert_eq!(resolved(&Agents::of(&rows), "done"), B);
    }

    #[test]
    fn an_automations_run_goes_by_its_id_and_changes_no_other_address() {
        let path = "/code/chasm__worktrees/agent-cli";
        let agents = Agents::of(&[
            project("p1", "chasm"),
            worktree("p1", path),
            Row::Session(SessionSummary {
                role: SessionRole::AutomationRun {},
                ..session(C, "p1", path, 1)
            }),
            Row::Session(session(A, "p1", path, 2)),
        ]);
        assert_eq!(address(&agents, A), "agent-cli");
        assert_eq!(resolved(&agents, "agent-cli"), A);
        assert_eq!(address(&agents, C), "01JEB6S0");
        assert_eq!(resolved(&agents, C), C);
        assert!(agents.resolve(&format!("@session:{C}")).is_err());
        let unknown = agents.resolve("nope").unwrap_err();
        assert_eq!(unknown.candidates.len(), 1);
    }

    #[test]
    fn whole_ids_in_a_text_become_addresses() {
        let agents = agents();
        let text = format!(
            "agent {A} (\"x\") has it: `chasm agent send {A} \"hi\"`, not {}",
            &A[..20]
        );
        assert_eq!(agents.named(&text), text.replace(A, "agent-cli/1"));
        assert_eq!(agents.named("no agent"), "no agent");
    }

    #[test]
    fn ambiguous_and_unknown_addresses_list_candidates() {
        let agents = agents();
        let both = agents.resolve("agent-cli").unwrap_err();
        assert!(both.ambiguous);
        assert_eq!(
            both.candidates
                .iter()
                .map(|c| c.0.as_str())
                .collect::<Vec<_>>(),
            ["agent-cli/1", "agent-cli/2"]
        );
        let fix = agents.resolve("fix").unwrap_err();
        assert!(fix.ambiguous);
        assert_eq!(fix.candidates.len(), 2);
        // A prefix of several IDs.
        assert!(agents.resolve("01JEB6R2").unwrap_err().ambiguous);
        let unknown = agents.resolve("nope").unwrap_err();
        assert!(!unknown.ambiguous);
        // The live agents, not the archived one.
        assert_eq!(unknown.candidates.len(), 4);
        assert!(unknown.to_string().contains("agent-cli/1"));
        // Too short to be taken as an ID prefix.
        assert!(agents.resolve("01J").is_err());
        assert!(agents.resolve("agent-cli/3").is_err());
        assert_eq!(
            agents.removal_worktree("agent-cli").unwrap().path,
            "/code/chasm__worktrees/agent-cli"
        );
    }

    #[test]
    fn resolves_published_ownership_with_a_symlink_and_an_unowned_session() {
        let path = "/code/chasm";
        let agents = Agents::of(&[
            project("p1", "chasm"),
            worktree("p1", path),
            Row::Session(SessionSummary {
                cwd: "/links/checkout/crates".into(),
                ..session(A, "p1", path, 1)
            }),
            Row::Session(SessionSummary {
                project: None,
                worktree: None,
                ..session(C, "p1", path, 2)
            }),
        ]);
        assert_eq!(address(&agents, A), "chasm");
        assert_eq!(resolved(&agents, "chasm"), A);
        assert_eq!(address(&agents, C), "01JEB6S0");
        assert_eq!(resolved(&agents, "01JEB6S0"), C);
        assert!(agents.resolve("checkout").is_err());
        assert!(agents.resolve("chasm/2").is_err());
    }

    #[test]
    fn a_published_handle_and_another_agents_id_prefix_are_ambiguous() {
        let path = "/code/01JEB6S0";
        let full_id_path = format!("/code/{D}");
        let agents = Agents::of(&[
            project("p1", "chasm"),
            worktree("p1", path),
            worktree("p1", &full_id_path),
            Row::Session(SessionSummary {
                cwd: "/links/checkout".into(),
                ..session(A, "p1", path, 1)
            }),
            Row::Session(SessionSummary {
                project: None,
                worktree: None,
                ..session(C, "p1", path, 2)
            }),
            Row::Session(session(B, "p1", &full_id_path, 3)),
            Row::Session(SessionSummary {
                project: None,
                worktree: None,
                ..session(D, "p1", path, 4)
            }),
        ]);
        assert!(agents.resolve("01JEB6S0").unwrap_err().ambiguous);
        assert!(agents.removal_worktree("01JEB6S0").is_err());
        assert_eq!(resolved(&agents, &address(&agents, A)), A);
        assert_eq!(resolved(&agents, &address(&agents, C)), C);
        assert_eq!(resolved(&agents, &address(&agents, B)), B);
        assert_eq!(resolved(&agents, D), D);
    }

    #[test]
    fn removal_rejects_an_id_that_names_an_empty_worktree() {
        let owner = "/code/owner";
        let empty = format!("/code/{D}");
        let agents = Agents::of(&[
            project("p1", "chasm"),
            worktree("p1", owner),
            worktree("p1", &empty),
            Row::Session(session(D, "p1", owner, 1)),
        ]);
        assert_eq!(resolved(&agents, D), D);
        assert!(agents.removal_worktree(D).is_err());
        assert_eq!(agents.removal_worktree("01JEB7T0").unwrap().path, owner);
        assert_eq!(agents.removal_worktree(&empty).unwrap().path, empty);
    }

    #[test]
    fn a_colon_in_a_worktree_name_does_not_emit_a_qualified_address() {
        let path = "/code/one/web:fix";
        let agents = Agents::of(&[
            project("p1", "one"),
            project("p2", "web"),
            project("p3", "three"),
            worktree("p1", path),
            worktree("p2", "/code/two/fix"),
            worktree("p3", "/code/three/fix"),
            Row::Session(SessionSummary {
                cwd: "/links/checkout".into(),
                ..session(A, "p1", path, 1)
            }),
            Row::Session(session(C, "p2", "/code/two/fix", 2)),
            Row::Session(session(D, "p3", "/code/three/fix", 3)),
        ]);
        assert_eq!(resolved(&agents, &address(&agents, A)), A);
        assert_eq!(resolved(&agents, "web:fix"), C);
    }

    #[test]
    fn duplicate_project_names_with_the_same_handle_fall_back_to_ids() {
        let agents = Agents::of(&[
            project("p1", "web"),
            project("p2", "web"),
            worktree("p1", "/code/one/fix"),
            worktree("p2", "/code/two/fix"),
            Row::Session(session(A, "p1", "/code/one/fix", 1)),
            Row::Session(session(C, "p2", "/code/two/fix", 2)),
        ]);
        assert!(agents.resolve("web:fix").unwrap_err().ambiguous);
        assert_eq!(resolved(&agents, &address(&agents, A)), A);
        assert_eq!(resolved(&agents, &address(&agents, C)), C);
    }

    #[test]
    fn custom_project_display_name_does_not_change_agent_addressing() {
        let mut p = project("p1", "master");
        if let Row::Project(row) = &mut p {
            row.renamed = Some("app:core".into());
        }
        let agents = Agents::of(&[
            p,
            project("p2", "other"),
            worktree("p1", "/code/app/fix"),
            worktree("p2", "/code/other/fix"),
            Row::Session(session(A, "p1", "/code/app/fix", 1)),
            Row::Session(session(C, "p2", "/code/other/fix", 2)),
        ]);
        assert_eq!(address(&agents, A), "master:fix");
        assert_eq!(resolved(&agents, "master:fix"), A);
        assert!(agents.resolve("app:core:fix").is_err());
    }
}
