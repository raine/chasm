//! What the window last showed around its panes: the sidebar's rows, the
//! tab strips, the selection and the looks they were drawn with. Kept in
//! [`FILE`] in the channel's data directory, so the next launch can draw
//! them, dimmed, before chasmd answers.
//!
//! It is only ever a picture. [`Stored::neutral`] takes out what goes stale
//! the soonest (what agents do, what they ask, unread marks) and what
//! needn't be written down twice (prompts waiting, commands, reviewers,
//! accounts). It holds the active profile's rows alone.
//!
//! Sessions' titles are in it, so a session that is deleted has to leave it
//! at once: see [`Stored::without_gone`].

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use chasm_client::WorkspaceView;
use chasm_config::{SidebarSort, ThemeId, ThemeSetting};
use chasm_model::SessionId;
use chasm_protocol::layout::{Binding, Node, WorkspaceSelection, WorktreeLayout};
use chasm_protocol::{
    AppConfig, AutomationOutcome, DaemonPhase, DaemonRow, Disposition, ProfileRow, ProjectId,
    PullRequest, ReportKind, Row, SessionStatus,
};
use serde::{Deserialize, Serialize};

use crate::sidebar::folds::Folds;
use crate::sidebar::model::ShellRow;

/// The file, in the channel's data directory.
pub const FILE: &str = "afterimage.json";

/// This file's own version, and that of the rows in it. Another build's
/// file, older or newer, is no afterimage: the launch goes without one and
/// writes its own.
const VERSION: (u32, u32) = (1, chasm_protocol::PROTOCOL as u32);

/// A project's icon as last drawn, for the first frame to have it: see
/// [`crate::sidebar::project_icon::ProjectIcons::preload`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StoredIcon {
    pub path: String,
    pub modified_ms: i64,
    pub pixels: u32,
    pub dark: bool,
}

/// How the config had things drawn.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Look {
    pub theme: ThemeSetting,
    pub light_theme: ThemeId,
    pub dark_theme: ThemeId,
    pub custom_themes: Vec<ThemeId>,
    pub text_size: u8,
    pub project_icons: bool,
    pub project_icon_size: u8,
    pub sidebar_sort: SidebarSort,
    pub hide_project_chevrons: bool,
    #[serde(default)]
    pub compact_worktrees: bool,
}

impl Look {
    fn of(c: &AppConfig) -> Self {
        Self {
            theme: c.theme,
            light_theme: c.light_theme,
            dark_theme: c.dark_theme,
            custom_themes: c.custom_themes.clone(),
            text_size: c.text_size,
            project_icons: c.project_icons,
            project_icon_size: c.project_icon_size,
            sidebar_sort: c.sidebar_sort,
            hide_project_chevrons: c.hide_project_chevrons,
            compact_worktrees: c.compact_worktrees,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stored {
    version: (u32, u32),
    pub look: Option<Look>,
    /// The folds alone, in `ui_state`'s form.
    pub folds: Option<String>,
    pub display: Option<String>,
    pub profile: Option<String>,
    pub sidebar_projects: Vec<ProjectId>,
    pub rows: Vec<Row>,
    pub layouts: Vec<WorktreeLayout>,
    pub selection: Option<WorkspaceSelection>,
    /// The line counting who needs the user showed, whose room is kept so
    /// that the rows under it don't move when it comes back.
    pub attention: bool,
    pub icons: BTreeMap<ProjectId, StoredIcon>,
}

/// Just the version, read before the rest, whose form it decides.
#[derive(Deserialize)]
struct Versioned {
    version: (u32, u32),
}

impl Stored {
    pub fn neutral<'a>(
        rows: impl IntoIterator<Item = &'a Row>,
        view: &WorkspaceView,
        folds: &Folds,
        attention: bool,
        icons: BTreeMap<ProjectId, StoredIcon>,
    ) -> Self {
        let mut archived = false;
        let mut rows: Vec<Row> = of_profile(rows, view.profile.as_deref())
            .into_iter()
            .filter_map(|row| neutral(row, &mut archived))
            .collect();
        // The view is a hash map: the same rows make the same file.
        rows.sort_by_cached_key(|r| format!("{:?}", r.key()));
        let listed =
            |id: &ProjectId| (rows.iter()).any(|r| matches!(r, Row::Project(p) if p.id == *id));
        let mut layouts: Vec<_> = (view.layouts.values())
            .filter(|l| listed(&l.worktree.project))
            .cloned()
            .collect();
        layouts.sort_by(|a, b| {
            (&a.worktree.project, &a.worktree.path).cmp(&(&b.worktree.project, &b.worktree.path))
        });
        Self {
            version: VERSION,
            look: view.config.as_ref().map(Look::of),
            folds: folds.patch(None),
            display: view.display.clone(),
            profile: view.profile.clone(),
            sidebar_projects: (view.sidebar_projects.iter())
                .filter(|id| listed(id))
                .cloned()
                .collect(),
            icons: (icons.into_iter()).filter(|(id, _)| listed(id)).collect(),
            rows,
            layouts,
            selection: view.selection.clone(),
            attention,
        }
    }

    /// The sessions it shows.
    fn sessions(&self) -> impl Iterator<Item = SessionId> {
        self.rows.iter().filter_map(|r| match r {
            Row::Session(s) => Some(s.id),
            _ => None,
        })
    }

    /// It without the sessions that aren't among `there`, nor the names
    /// their tabs were given; `None` if it shows no other.
    pub fn without_gone(&self, there: &HashSet<SessionId>) -> Option<Self> {
        let gone: HashSet<_> = self.sessions().filter(|id| !there.contains(id)).collect();
        if gone.is_empty() {
            return None;
        }
        let mut kept = self.clone();
        (kept.rows).retain(|r| !matches!(r, Row::Session(s) if gone.contains(&s.id)));
        for window in kept.layouts.iter_mut().flat_map(|l| &mut l.windows) {
            if unname(&mut window.root, &gone) {
                window.name = None;
            }
        }
        Some(kept)
    }

    pub fn view(&self) -> WorkspaceView {
        WorkspaceView {
            ui_state: None,
            display: self.display.clone(),
            config: None,
            profile: self.profile.clone(),
            sidebar_projects: self.sidebar_projects.clone(),
            layouts: (self.layouts.iter())
                .map(|l| (l.worktree.clone(), l.clone()))
                .collect(),
            selection: self.selection.clone(),
        }
    }

    /// The one in `dir`, if there is one this build reads.
    pub fn read(dir: &Path) -> Option<Self> {
        let bytes = std::fs::read(dir.join(FILE)).ok()?;
        let of: Versioned = serde_json::from_slice(&bytes).ok()?;
        (of.version == VERSION)
            .then(|| serde_json::from_slice(&bytes).ok())
            .flatten()
    }

    pub fn to_bytes(&self) -> Option<Vec<u8>> {
        serde_json::to_vec(self).ok()
    }
}

/// Writes `bytes` as `dir`'s afterimage, for the user alone to read. One lost
/// to a crash is only a launch without it, so nothing waits for the disk.
/// Says whether it was written.
pub fn write(dir: &Path, bytes: &[u8]) -> bool {
    let written = chasm_run::session_dir::write_ephemeral(dir, FILE, bytes);
    if let Err(err) = &written {
        eprintln!("chasm-app: save {FILE}: {err}");
    }
    written.is_ok()
}

/// Takes the names off the panes under `node` that show one of `gone`, and
/// says whether any does.
fn unname(node: &mut Node, gone: &HashSet<SessionId>) -> bool {
    match node {
        Node::Leaf { binding, name, .. } => {
            let shows = matches!(binding, Binding::Agent { session } if gone.contains(session));
            if shows {
                *name = None;
            }
            shows
        }
        Node::Split { first, second, .. } => unname(first, gone) | unname(second, gone),
    }
}

/// Those of `rows` that `active`'s sidebar lists, as
/// [`crate::sidebar::SidebarModel::scoped_with`] has it; all of them
/// without profiles.
fn of_profile<'a>(rows: impl IntoIterator<Item = &'a Row>, active: Option<&str>) -> Vec<&'a Row> {
    let rows: Vec<&Row> = rows.into_iter().collect();
    let Some(active) = active else {
        return rows;
    };
    let others: HashSet<&ProjectId> = (rows.iter())
        .filter_map(|r| match r {
            Row::Project(p) if p.profile.as_deref().is_some_and(|id| id != active) => Some(&p.id),
            _ => None,
        })
        .collect();
    (rows.iter().copied())
        .filter(|r| match r {
            Row::Project(p) => !others.contains(&p.id),
            Row::Worktree(w) => !others.contains(&w.project),
            Row::Terminal(t) => !others.contains(&t.worktree.project),
            Row::Session(s) => s.profile.is_empty() || s.profile == active,
            Row::Automation(a) => a.profile.as_deref().is_none_or(|p| p == active),
            _ => true,
        })
        .collect()
}

/// `row` as the afterimage keeps it, at rest; `None` for what it doesn't
/// draw. One archived session stands for them all, untitled: the footer
/// only shows that there are some.
fn neutral(row: &Row, archived: &mut bool) -> Option<Row> {
    match row {
        Row::Session(s) => {
            // The sidebar lists only ordinary chats.
            if !s.role.is_ordinary() {
                return None;
            }
            let mut s = s.clone();
            if matches!(s.disposition, Some(Disposition::Archived { .. })) {
                if std::mem::replace(archived, true) {
                    return None;
                }
                s.title = None;
            }
            if s.status != (SessionStatus::New {}) {
                s.status = SessionStatus::Idle {};
            }
            s.clock = None;
            s.effective_attention = None;
            s.usage_limit = None;
            s.unseen = false;
            s.completed = false;
            s.last_turn_failed = false;
            s.stop = None;
            s.draft_preview = None;
            s.queued = 0;
            s.background = None;
            s.subagents = Vec::new();
            s.open_request = None;
            s.open_request_ids = Vec::new();
            s.defaults = None;
            Some(Row::Session(s))
        }
        Row::Terminal(t) => {
            // What its line calls it, without the command it came from.
            let name = ShellRow::new(t).name().to_owned();
            let mut t = t.clone();
            t.foreground = Some(name);
            t.title = None;
            t.cwd = None;
            t.command = None;
            t.last_command = None;
            Some(Row::Terminal(t))
        }
        // What it found and whether it runs may have changed since.
        Row::Automation(a) => {
            let mut a = a.clone();
            a.finding = None;
            a.failing = None;
            for run in a.latest.iter_mut().chain(&mut a.waiting) {
                run.seen = true;
                run.outcome = Some(AutomationOutcome::Reported {
                    kind: ReportKind::Quiet,
                    text: String::new(),
                });
            }
            Some(Row::Automation(a))
        }
        Row::Project(p) => {
            let mut p = p.clone();
            // Counts of what is new there.
            p.github = None;
            Some(Row::Project(p))
        }
        Row::Worktree(w) => {
            let mut w = w.clone();
            w.pr = w.pr.map(|pr| PullRequest {
                number: pr.number,
                state: pr.state,
                checks: pr.checks,
                ..PullRequest::default()
            });
            Some(Row::Worktree(w))
        }
        // Names the profiles, for their indicator.
        Row::Daemon(d) => Some(Row::Daemon(DaemonRow {
            phase: DaemonPhase::Ready {},
            harnesses: Vec::new(),
            usage: Vec::new(),
            plugin_problem: None,
            disk_full: false,
            profiles: (d.profiles.iter())
                .map(|p| ProfileRow {
                    roots: Vec::new(),
                    harnesses: Vec::new(),
                    ..p.clone()
                })
                .collect(),
        })),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use chasm_protocol::WorktreeRef;
    use chasm_protocol::layout::LayoutRev;

    use super::*;
    use crate::fixtures::{id, project, session, worktree};

    fn at(path: &str) -> WorktreeRef {
        WorktreeRef {
            project: ProjectId("p".into()),
            path: path.into(),
        }
    }

    fn titled(n: u8, title: &str) -> Row {
        let working = SessionStatus::Working {};
        let Row::Session(mut s) = session(n, "/p", Some("p"), working) else {
            unreachable!()
        };
        s.title = Some(title.into());
        s.unseen = true;
        s.queued = 2;
        Row::Session(s)
    }

    fn some<T: std::str::FromStr<Err: std::fmt::Debug>>(n: u8) -> T {
        id(n).to_string().parse().unwrap()
    }

    /// Two sessions, each in a tab with a name.
    fn stored() -> Stored {
        let rows = [
            project("p", "One", "/p"),
            worktree("p", "/p", Some("main"), true),
            titled(1, "secret plans"),
            titled(2, "other work"),
        ];
        let mut layout = WorktreeLayout::new(at("/p"), LayoutRev(1));
        for n in [1, 2] {
            let agent = Binding::Agent { session: id(n) };
            layout
                .open_window(some(n), some(n + 10), agent, None, true)
                .unwrap();
            layout.windows.last_mut().unwrap().name = Some(format!("tab of {n}"));
        }
        let view = WorkspaceView {
            layouts: [(at("/p"), layout)].into_iter().collect(),
            ..Default::default()
        };
        Stored::neutral(&rows, &view, &Folds::default(), false, BTreeMap::new())
    }

    #[test]
    fn it_reads_as_written_and_shows_agents_at_rest() {
        let dir = tempfile::tempdir().unwrap();
        let stored = stored();
        assert!(write(dir.path(), &stored.to_bytes().unwrap()));
        assert_eq!(Stored::read(dir.path()), Some(stored.clone()));
        for row in &stored.rows {
            if let Row::Session(s) = row {
                assert_eq!(s.status, SessionStatus::Idle {});
                assert!(!s.unseen && s.queued == 0);
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let meta = std::fs::metadata(dir.path().join(FILE)).unwrap();
            assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        }
        // Nothing is left beside it.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_file_that_isnt_this_builds_is_none() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Stored::read(dir.path()), None, "missing");
        let bytes = stored().to_bytes().unwrap();
        let of = |version: serde_json::Value| {
            let mut json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            json["version"] = version;
            serde_json::to_vec(&json).unwrap()
        };
        let (own, protocol) = VERSION;
        let bad = [
            Vec::new(),
            b"{".to_vec(),
            b"\xff\xfe".to_vec(),
            bytes[..bytes.len() / 2].to_vec(),
            format!("{{\"version\":[{own},{protocol}]}}").into_bytes(),
            of(serde_json::json!([own + 1, protocol])),
            of(serde_json::json!([own, protocol + 1])),
            of(serde_json::json!([own, protocol - 1])),
            of(serde_json::json!("2")),
        ];
        for bytes in bad {
            write(dir.path(), &bytes);
            let text = String::from_utf8_lossy(&bytes[..bytes.len().min(60)]).into_owned();
            assert_eq!(Stored::read(dir.path()), None, "{text}");
        }
        // The next one replaces it.
        write(dir.path(), &bytes);
        assert!(Stored::read(dir.path()).is_some());
    }

    #[test]
    fn a_deleted_session_leaves_no_title_or_tab_name() {
        let stored = stored();
        let all: HashSet<_> = [id(1), id(2)].into();
        assert_eq!(stored.without_gone(&all), None);
        let kept = stored.without_gone(&[id(2)].into()).unwrap();
        let text = String::from_utf8(kept.to_bytes().unwrap()).unwrap();
        assert!(!text.contains("secret plans") && !text.contains("tab of 1"));
        assert!(text.contains("other work") && text.contains("tab of 2"));
        assert_eq!(kept.without_gone(&[id(2)].into()), None);
    }

    #[test]
    fn it_holds_the_active_profiles_rows_alone() {
        let of = |id: &str, profile: &str| {
            let Row::Project(mut p) = project(id, id, &format!("/{id}")) else {
                unreachable!()
            };
            p.profile = Some(profile.into());
            Row::Project(p)
        };
        let mut theirs = titled(1, "their secret");
        if let Row::Session(s) = &mut theirs {
            s.profile = "home".into();
        }
        let rows = [
            of("p", "work"),
            of("q", "home"),
            worktree("q", "/q", Some("hidden-branch"), true),
            theirs,
        ];
        let view = WorkspaceView {
            profile: Some("work".into()),
            ..Default::default()
        };
        let stored = Stored::neutral(&rows, &view, &Folds::default(), false, BTreeMap::new());
        let text = String::from_utf8(stored.to_bytes().unwrap()).unwrap();
        assert!(text.contains("\"p\""), "{text}");
        assert!(!text.contains("their secret") && !text.contains("hidden-branch"));
    }
}
