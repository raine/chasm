# Agents and worktrees

Run `chasm agent <command> --help` or `chasm worktree <command> --help` for
every flag.

## List and read

```sh
chasm agent list                  # every live agent, needing you first
chasm agent list --here           # only your worktree's
chasm agent list --children       # the agents you started, wherever they work
chasm agent read feature-x        # status, open requests, last prompt and reply
chasm agent read feature-x --turns 3 --tools
```

Name an agent by the address `list` prints (`feature-x`, `feature-x/2`,
`project:feature-x`), a session ID or its unique prefix. An archived agent
also goes by its worktree's name while no live one does. A prompt can link a
session as `chasm://session/<id>` (or `chasm-<channel>://`) or mention it as
`@session:<id>`: read it with `chasm agent read <id>`. Keep a `#<n>` suffix
to read that turn alone. A `chasm://open?path=<path>` link names a folder,
percent-encoded.

## Message another agent

```sh
chasm agent send feature-x "Rebase on main and rerun the tests."
chasm agent send feature-x --file notes.md
```

- Your prompt goes into the receiver's running turn. `--queue` sends it
  after that turn; `--interrupt` stops the turn first.
- An archived agent is restored first, and its worktree if that was removed.
- Your workers, the agents you started without `--detach`, report back
  automatically: the last reply of the turn that took your prompt, a
  failure, or a question or approval for the user. The user sees the question in that
  agent's chat: don't ask it again. The report joins your running turn or
  starts one. Background work or a wake-up the agent armed can delay it.
- Do independent work, then end your turn. Don't wait or poll. Check
  children only after interruptions, to recover context, for a missing
  report or before wrapping up.
- Other agents report nothing back. Add `--report` when you will act on the
  answer. Leave it out to hand over work or information.
- Answer another agent briefly in your final reply. Don't `chasm agent send`
  a reply or progress report.

When you do need a blocking call, use `send --wait`, `new --wait` or
`chasm agent wait`; their `--help` has the exit codes.

## Start an agent

Start agents only when the user asks for them.

```sh
chasm agent new --branch fix-login --file fix-login.md
chasm agent new --worktree feature-x "Document the new flag and stop before merging."
chasm agent new --harness codex "Review the diff on this branch. Report only."
```

- `--branch` creates a worktree on a new or existing local branch. For a
  remote's branch, use `--branch origin/<branch>`, which fetches it and
  tracks it. `--worktree` uses an existing worktree. With neither, the agent
  starts in yours.
- Without `--harness` or `--agent` it runs your harness, with that harness's
  default model and effort rather than yours.
- When the user asks you to start an agent or session for some work, hand it
  off with `--detach`: the session is theirs to continue and reports nothing
  back to you. Tell them where it runs and leave it to them.
- Leave `--detach` out only when you will act on the result: the user asked
  you to coordinate, follow, wait for or report on the agent, or its work
  feeds your own task. It is then your worker and reports back to you.
- To dispatch implementation workers, read `chasm skill coordinator` first. Its
  prompts tell workers up front whether and how to merge.

## Requests and lifecycle

```sh
chasm agent approve feature-x             # allow the tool call it waits on
chasm agent approve feature-x --always    # also what `read` says it allows for the session
chasm agent deny feature-x --reason "Don't touch the lockfile."
chasm agent answer feature-x 2            # an option's number or label, or free text
chasm agent interrupt feature-x
chasm agent archive feature-x             # --force interrupts its turn first
chasm agent restore feature-x
chasm agent resume feature-x
chasm agent remove feature-x              # remove its whole worktree and branch
chasm agent handoff feature-x --to pi "Continue."  # a new Pi agent, given the conversation
```

`read` numbers open requests; `--request N` picks one when there are
several. `remove` takes every agent and terminal in the worktree with it. It
isn't a dry run: it removes at once unless work would be lost or something
runs there. Then it prints that and needs `-f`: read it before forcing. A
snapshot is kept for 30 days (`chasm worktree restore <snapshot>`).

`handoff` leaves the new agent idle until its first prompt, here or with
`send`. The old one stays unless you add `--archive`.

Approve and archive only what the user asked you to. Remove worktrees that you
or agents you started made once their work is merged or on another branch,
without asking. Ask before removing any other worktree, work that exists
nowhere else, or a prototype the user hasn't seen.

## Worktrees

```sh
chasm worktree list                       # branch, base, changes, ahead/behind, path
chasm worktree path feature-x             # print its path
git -C "$(chasm worktree path feature-x)" log --oneline -5
chasm worktree rebase                     # onto its base; `--onto <rev>` for another
chasm worktree set-base release           # change the base `merge` and `rebase` use
chasm worktree remove feature-x           # as `agent remove`, by the worktree's name
```

Without a name, `rebase`, `set-base` and `remove` act on the worktree you are
in. Before merging, run `chasm skill merge` and follow it: a merged worktree is
removed when your turn ends, and you with it, unless told to keep it. To
rebase with uncommitted changes, follow `chasm skill rebase`.

## Continue in another worktree

When the user asks you to continue this work in a worktree, or in another
one, move your own session there. Don't make a worktree and `cd` to it, and
don't start another agent.

```sh
chasm agent move --branch fix-login       # a new worktree, on a new branch
chasm agent move --worktree feature-x     # one that is there, or the main checkout
chasm agent move feature-x --branch y     # another agent, when the user asks for it
```

You move when your turn ends, then go on there by yourself with the same
conversation. So run it last and end your turn: say in a line where you go,
and don't start work that belongs there. Your background tasks stop when you
move.

Uncommitted changes stay in the old worktree. Only when the user asked to
bring them, add `--with-changes`, which moves all of them, not only yours, to
the new `--branch`. If there are some and they didn't say, mention it.
