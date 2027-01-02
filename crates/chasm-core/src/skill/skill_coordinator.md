# Coordinating agents

Delegate only when authorised. For parallel read-only research, prefer
native subagents sharing your checkout when available. Use Chasm worktree
agents for implementation, isolated experiments, a different harness or a
session the user can watch. Research and prototypes never auto-merge.

## Dispatch

Start independent pieces together. Workers can merge as soon as they're
ready. `chasm worktree merge` queues merges into the same branch. Start
dependent work only once the prerequisite has landed in its base.

Each Chasm worker needs a self-contained prompt. Give the goal, scope,
files to read or leave alone and any stopping point.
Use repo-relative paths in its checkout. For an attachment, pass the
absolute path from `[Image: source: /abs/path]` and ask it to look there.

Give implementation workers merge instructions up front. Unless told to
stop earlier, each worker implements, tests, verifies and commits its own
changes, then immediately runs `chasm skill merge` and follows it. Include
review only when the workflow calls for it. The worker resolves conflicts,
fixes failures and retries. Merging runs the project's `pre_merge` hooks, if
it has any: don't ask workers to run the same checks before it.

```sh
chasm agent new --branch fix-login <<'PROMPT'
Fix the redirect loop in src/login and add a regression test. Leave
session storage alone. Run the login suite, verify the fix and commit.
Then run `chasm skill merge` and follow it.
Resolve conflicts and fix failures. Report briefly if blocked.
PROMPT
```

- A worker's merge removes its worktree. For a standing worktree, which you
  reuse for small fixes, specify `chasm worktree merge --keep` and ask for a
  brief result.
- These workers report to you. For work the user only wants handed off, add
  `--detach`.
- Quote the heredoc delimiter, or your shell runs what is in backticks.
- Use `--base` for another base, or `--worktree` instead of `--branch` for
  an existing worktree.
- Without `--harness` or `--agent` the worker runs your harness. Its model
  and effort are that harness's defaults from the user's settings, not
  yours. Override with `--model` and `--effort` in the harness's own terms
  (e.g. Claude's `opus` or Pi's `<provider>/<model>`).

## Act on reports

Do independent work, then end your turn. Chasm delivers the worker's last
reply, requests for user input and failures into your current turn or starts a new one. Skip routine waits, polling, transcript
reads and status checks after messages.

- Track each worker's outcome, blockers and dependencies. A finished turn
  alone doesn't confirm a merge: look for it in the worker's report. A
  merged worktree is removed after that turn.
- Leave source edits to the owner. No routine coordinator diff review,
  approval turn or repeat checks. Use `chasm agent send <agent> "<text>"`
  for follow-ups. It steers a running turn. Add `--report` when the agent
  isn't one you started, such as a session the user started, or its reply
  won't reach you. `chasm agent interrupt <agent>`
  stops one. Use `chasm agent approve`, `deny` or `answer` only as authorised
  by the user. Otherwise they answer in the worker's own chat: say which
  worker waits, but don't ask its question again.
- Send a follow-up closely related to a finished worker's task to that worker,
  also after it merged and was archived: `send` brings it back with its
  worktree, whose branch may be behind by then. Start a new worker for
  anything else.
- Check `chasm agent list --children` after an interruption, to recover
  context, for a missing report or before final wrap-up. Use
  `chasm agent read <agent>` only for missing details. Interrupted turns
  don't send a final reply. Keep your summary brief.
- The user isn't notified when a worker's finish is reported to you, only when
  you finish. End your turn with what they need to know or do.
- Leave experiments and prototypes until the user has seen them. Remove your
  workers' other worktrees once their work is merged or on another branch,
  without asking, from outside them. If `chasm agent remove <agent>` stops and
  lists what it would discard, pass `-f` only once you know that each item is
  elsewhere or can be made again. Ask before removing a worktree that neither
  you nor your workers made. See `chasm skill agent` for details.
