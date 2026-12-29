---
title: Profiles & history
description: Isolate work and personal accounts with profiles, track plan usage across accounts, and search past sessions from Chasm and external CLIs.
---

Chasm keeps your accounts cleanly separated with **profiles** and keeps every conversation searchable and easy to resume with **local session history**.

## Profiles

If you use separate accounts for work and personal projects, or work across multiple clients, profiles let you isolate them inside a single Chasm installation. Each profile gets its own:

- **Harness config directories** (`claude_dir`, `codex_dir`, `pi_dir`, and optionally `gh_config_dir`)
- **Credentials and environment variables** (`env`)
- **Project roots** (`roots`) that automatically assign repositories to the right profile
- **Sidebar view**, showing only the active profile's projects, worktrees and [automations](/automations/)

Without a `profiles` section in your config, Chasm runs a single default profile using your normal environment and standard harness directories.

### Configuring profiles

Define profiles under `profiles` in `config.yaml` (see [Configuration](/configuration/) for file locations and editing):

```yaml
profiles:
  work:
    label: Work
    color: "#7aa2f7"
    default: true
    roots:
      - ~/work
    claude_dir: ~/.claude-work
    codex_dir: ~/.codex-work
    pi_dir: ~/.pi-work/agent
    gh_config_dir: ~/.config/gh-work
    env:
      GH_HOST: github.example.com

  personal:
    label: Personal
    color: "#9ece6a"
    roots:
      - ~/code
    claude_dir: ~/.claude
    codex_dir: ~/.codex
    pi_dir: ~/.pi/agent
    agy: false
```

`label` and `color` set the name and dot shown in the sidebar (by default, the capitalized ID and a color by position). `default: true` marks the profile shown first and offered first for folders outside every profile's `roots`; without one, the first profile is the default. A harness directory left unset uses the standard one (`~/.claude`, `~/.codex`, `~/.pi/agent`), and without `gh_config_dir` every profile shares gh's own config, where gh picks the login by host.

A few important details about how profile isolation works:

- **No credential bleed**: When profiles are configured, agents, terminals, and hooks only receive credentials from their profile's harness directories and `env`, never ambient credentials from elsewhere on your machine.
- **Directories have their own keys**: `env` can't set `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `PI_CODING_AGENT_DIR`, `GH_CONFIG_DIR`, or `CHASM_` variables; use the profile's directory keys instead.
- **A profile with errors isn't applied**: If any of a profile's keys is wrong (including a misspelled key), Chasm leaves the whole profile out until it's fixed rather than start agents with the wrong account.
- **Sign in once per directory**: Chasm never creates missing harness config directories automatically, so a typo won't quietly look like a signed-out account. Sign in to each custom directory once before starting agents in that profile.
- **Automatic project matching**: Any repository under a profile's `roots` is assigned to that profile automatically (when roots overlap, the deepest match wins). If you open a folder outside every profile's `roots`, Chasm asks which profile it belongs to.
- **Per-profile harness toggles**: Set `codex: false`, `agy: false`, or `opencode: false` on a profile that doesn't have an account for that harness. (Because Antigravity shares a single login across profiles, turning `agy: false` keeps it out of profiles where you don't want it used.)
- **Shell awareness**: Every terminal started in a profile receives `CHASM_PROFILE` set to the profile's ID, so your shell config can adapt prompts or aliases if you want.

### Switching profiles & moving projects

When you have two or more profiles configured, a row at the bottom of the sidebar shows the active profile's color dot and name, and a dot for each other profile. An amber mark on a dot means an agent or automation in that profile needs you.

- **Swipe between profiles** (macOS and Windows): Swipe sideways with two fingers on a trackpad over the sidebar's list to bring in the next or previous profile, in the order of your config. Let go past halfway to switch; on macOS a flick is enough. A sidebar that lists several machines has no swipe.
- **Click a dot**: Switches straight to that profile. Hover over it to see the profile's name.
- **Open the profile switcher**: Click the active profile's name, press `⇧⌘U` (macOS), use `Prefix` + `⌃P`, or run **Switch profile** from the command palette. The switcher shows each profile's roots, live agent count, and whether any agents or automations in another profile need you.
- **Jump back to the previous profile**: Press `⇧⌘J` (macOS) or run **Last profile** from the command palette to flip straight back without opening the switcher.
- **Move a project**: Right-click a project in the sidebar to move it to another profile. Future agents and terminals in that project will use the new profile's accounts, while existing sessions keep the profile they were started in.

## Usage meters

The right side of the bottom status bar shows live plan usage meters for the **active profile's** accounts, covering Claude Code, Codex, and Antigravity. When you switch profiles, the meters switch to that profile's accounts.

- **At a glance**: Each provider displays compact bars for its active rate-limit windows (such as 5-hour and weekly windows). Bars stay neutral while you're on pace, turn amber when usage is ahead of the time elapsed in the window, and turn red at 90% or above.
- **Detailed tooltip**: Hover over any meter to see exact percentages, a tick mark showing how much of each window has passed, reset times, and a pace projection (either when you'll run out at your current rate or roughly how much allowance will remain at reset). Under the provider's name it shows the account the usage belongs to, with its plan when the harness records one, as read from the harness's own login files; nothing is shown for an API-key login.
- **Stays current automatically**: Claude Code and Antigravity usage is polled in the background as well as after turns, so meters reflect activity even from sessions outside Chasm.
- **Bar style**: Set `status_bar.usage.style` in `config.yaml` to `columns` (vertical bars, default) or `stacked` (horizontal bars with a percentage readout).

### What used up a plan

Click a provider's meter, or run **Show usage** from the command palette, to see which chats, projects and models used up its weekly limit, day by day. Another tab shows all agents together.

Choose the time from the menu at the top left: the current or last week of Claude Code's limit, the last 7 days for the other agents, and for all of them the last 30 or 90 days or all time. The chart shows days, or weeks for 90 days and months for all time.

- **Tokens**: The bars and the **New** column count uncached input and output. Input read from the cache has a column of its own.
- **Share of the limit**: For Claude Code, each chat shows roughly how much of the weekly limit it took, marked `~`. It is an estimate: Claude only reports the total, so each rise is split between the chats that ran since the last report, by what they cost.
- **Cost**: An estimate at API prices, which isn't what a subscription charges. It is the agent's own where it gives one, and otherwise worked out from the prices on [models.dev](https://models.dev). Chasm ships a copy of them and fetches newer ones at most once a day, while you use the page. A model without a known price shows no cost.
- **Sessions outside Chasm**: Older sessions, and those run in a terminal, are read from the agents' own logs in the background. Clicking one opens it in History.
- **How far back it goes**: As far as the agents' logs do when Chasm first reads them. From then on Chasm keeps the figures itself, on the machine the agents run on and without a time limit, so they stay when an agent cleans up its old logs. Such a chat keeps its title, but can't be opened any more.
- **Deleted sessions**: Deleting one in History erases its title. What it used still counts, for the same project, and it is listed as **Deleted chat**.
- **Servers**: Each connected [server](/servers/) keeps its own figures. The page shows those of the machine in view and names it beside the title. To see another's, go to a chat or project there first.
- **Long lists**: The chats that used the most are listed one by one. The rest are added up by project at the end of the list.
- **Workers**: Agents that a chat started count towards it. You can also list every chat by itself.

## Session history & search

In a terminal multiplexer, keeping past agent chats handy usually means leaving idle agent processes sitting in RAM, or closing them and hunting down session IDs later.

Chasm treats sessions as first-class records instead:

- **Stored locally in SQLite**: Transcripts are kept locally and indexed in a background full-text search index. Harness CLIs only run while you're actively using a session, so you can archive or close tabs freely without losing context or wasting memory.
- **Chasm + external CLI sessions**: History indexes both Chasm sessions and conversations started directly in external CLIs (including Claude Code, Codex, Antigravity, Pi, and OpenCode) across your configured profiles.
- **Scoped to your active profile**: Both Quick Search and the History browser default to the active profile so work and personal history stay separate. Click **All profiles** whenever you want to search across every profile at once.

### Quick search

Press `⌘K` (macOS) or `Ctrl+Shift+S` (Linux and Windows) to search past sessions as you type.

Each result shows the session title, harness, project and branch (or directory path), last active time, and the matching message snippet. Press `Enter` on a result to:

- **Switch to it** if it's already a live Chasm session
- **Restore it** if it was archived in Chasm
- **Continue it in Chasm** if it came from an external CLI, resuming the conversation in its original directory (or opening it read-only if that directory no longer exists)

A session found by one of its messages opens at that message, with find open and the match highlighted. `Enter` goes to the next match and `Esc` closes find. A session found only by its title, project or branch opens as usual, as does one whose message is no longer in the chat, for example after a rewind.

![Quick search overlay filtering past sessions with matching snippets](../../assets/screenshots/quick-search.png)

<p class="media-caption">Search past sessions across harnesses with matching snippets as you type.</p>

### Snoozing sessions

Snoozing sets a session aside under **Snoozed** at the bottom of the sidebar until a time you choose, until it needs you or until you wake it. Right-click the session, click the alarm clock on its row, or run **Snooze session…** from the command palette. With several sessions chosen, all of them are snoozed.

**Another time…** takes a time you type. The line under the field shows the date and time Chasm understood. Press `Enter` to snooze until then, or `Esc` to go back.

| Type | Snoozes until |
| --- | --- |
| `30m`, `2h`, `3d` | That long from now |
| `14:00`, `14.00`, `2pm` | That time today, or tomorrow if it has passed |
| `tomorrow`, `tomorrow 14` | Tomorrow |
| `thu`, `thu 14` | The next Thursday, which is today if it's Thursday and the time hasn't passed |
| `5 jan`, `5 jan 10:00`, `31.12.`, `31/12` | That date, next year if it has passed |

A day without a time means 9:00. Chasm doesn't guess at text that could mean two things: for `5.1.` or `1/5` it asks which date you meant, so type `5 jan` or `1 may`. Times are in your computer's time zone, also for sessions on [servers](/servers/).

### Restoring archived sessions

Click **Archived** at the bottom of the sidebar, or run **Restore an archived session…** from the command palette, to list the 20 sessions you archived last, each with its project and how long ago you archived it. Choose one with the mouse, or with the arrow keys and `Enter`, to restore it.

Type to find a session by title or project among everything you've archived in the active profile. The menu shows the 20 best matches. Sessions archived on [servers](/servers/) you're connected to are listed too, with the server's name. To see the rest, choose **Browse all in History…** at the bottom, which opens History with its **Archived** filter on.

#### Watches and wake-ups

Archiving a session stops its [watches](/watches/), CI watches, and [wake-ups](/agents/#wake-ups). The message with **Undo** says how many it stopped. **Archive finished sessions**, in a project's menu, leaves out sessions that have any of these running.

Undoing the archive, or restoring the session at any time later, brings back what the archive stopped, but nothing that had ended before it:

- Watches and repeating wake-ups go on from their next time. They don't catch up on the ones they missed, and a paused watch stays paused.
- A one-time wake-up that came due while the session was archived starts the agent once, right away.
- What can't go on ends, and the chat says why: for example, when the pull request has been merged or the session's folder is gone.

An [automation](/automations/) goes on when you archive the chat you made it in.

### History browser

For browsing and filtering, open **History** from the sidebar or press `⌘Y` (macOS) / `Ctrl+Shift+Y` (Linux and Windows).

The History view pairs a filterable session list with a side-by-side conversation preview (with folded tool calls and selectable text). It lists the sessions of the [servers](/servers/) you're connected to as well, with the machine's name on each. You can filter by:

- **Machine**, once you've added a server
- **Harness** (Claude Code, Codex, Antigravity, Pi, OpenCode)
- **Time range** (Today, Last 7 days, Last 30 days, or Any time)
- **Project** (a specific project, or sessions outside your listed projects)
- **Worktree state** (on a branch, or has a pull request)
- **Status** (archived sessions only, including those whose worktree or project is gone)

The chats of an [automation's](/automations/) runs aren't in History or in search. They're on the automation's page.

Type to search titles, folders and messages. The best matches come first: rare words count for more than common ones, and a word in the title or a prompt for more than one in passing. You don't need to remember the exact words:

- **A wrong word doesn't hide a session.** One that matches the rest well is still listed, marked with what it lacks, such as `no audit`.
- **Spacing doesn't matter.** `browser mcp` finds `browsermcp`, and the other way round.

The preview shows the message that matched, highlighted. Press `⌘F` (macOS) or `Ctrl+Shift+F` (Linux and Windows) to search the rest of the conversation in the preview, and `Enter` in the search field to open the session at that message.

Choose **Day** to see the same matches by when they were last active, or **Project** to group them. Without a search, History lists every session, newest first.

To see the sessions of one worktree, right-click it in the sidebar and choose **Past sessions**. History lists the sessions that ran in it, newest first, then those that ran elsewhere but mention its path in a prompt or reply, such as the one that created it. The project filter shows the worktree's name; pick another project or click **Clear** to list everything again.

Right-click any session, or use the actions in the preview, to **Continue**, **Fork** into a fresh branch of the conversation (see [Agents](/agents/)), **Open worktree**, copy its session link, ID, or CLI resume command, **Reveal** its transcript file, or **Delete** it (moving the transcript files to the Trash after confirmation; `⌘⌫` on macOS or `Ctrl+Shift+Backspace` on Linux and Windows).

![History browser showing filterable past sessions and a side-by-side conversation preview](../../assets/screenshots/history.png)

<p class="media-caption">Filter past sessions beside a live preview with one-click resume or fork.</p>

:::tip[Hiding automated tool sessions]
Sessions started by background tools like `consult-llm` are hidden from History automatically so they don't clutter your chats. If you use other tools that write session logs, you can list them under `history.hidden_sources` in `config.yaml`, and toggle hidden tool sessions back on anytime from the History harness filter.
:::

## Next steps

- Learn how to launch, fork, and rewind agent sessions in [Agents](/agents/).
- See all `profiles`, `status_bar`, and `history` options in [Configuration](/configuration/).
- New to Chasm? Start with [Getting Started](/getting-started/).
