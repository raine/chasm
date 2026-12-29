# Working on the UI

For the GPUI crates: `chasm-app`, `chasm-app-base`, `chasm-app-chat`, `chasm-app-state`, `chasm-editor`, `chasm-markup-view`, `chasm-terminal-view` and `chasm-ui`.

`chasm-app-base` has what the app's views share: icons, `style`, `sheet`, `tooltip`, `ui` (buttons and keycaps) and the keymap. chasm-app reaches them under the same names, as `crate::icons`. It can't name anything of chasm-app. A view's own keys are bound by its `init`, which `crates/chasm-app/src/bindings.rs` calls: the order there decides which binding wins.

`chasm-app-state` has what the app knows without drawing it: machines (`hosts`), topics (`sync`), drafts and other `actions`, the `workspace`, files and attachments on their way in. It never reaches up into views: what it needs of them it is given as a hook at start (`closing::WindowHooks`, `attachments::PreparePreview`). `App::is_test` tells running code a test from the app; `cfg(test)` is false in a crate built for the tests of another, whose helpers are behind the `test-support` feature.

`chasm-app-chat` has the chat (`chat`), the pickers of a harness, model and mode (`pickers`), and the menus and status bar pieces that the chat shares with the views around it. It never reaches up into the shell: that listens to a chat's events, and installs what only it can do (`chat::AnswerStore`, `chat::device_call::DeviceMoments`).

## Changing what is on screen

- Never clear what is on screen to load it again: keep the old version until the new one is ready. An icon, list or figure whose slot is empty for even a frame blinks.
- When you change how something looks or behaves, find every other place that shows it (ordinary row, worker row, tab, menu, palette) and change those too, or say in the report why not.

## Styling

- `chasm_ui::tokens` (`crates/chasm-ui/src/tokens.rs`) holds the prototype CSS's design tokens: colours, font families, text roles, radii, spacing, heights, icon sizes and timings. chasm-app reaches them through `style`. Take colours, fonts, radii and icon sizes from it rather than writing literals, adding a token when the prototype has a new value; use its spacing and heights where a surface follows the prototype's steps.
- Style text by role with `.ty(style::ty::ROLE)` (`ROLE.mono()` for mono), never `.text_size`, `.font_family` or `.font_features`: a role sets the size, a whole-pixel line height, the family and its figures or ligatures. `scripts/check-text-roles`, part of `just check`, enforces this. Pick the role by what the text is, not by the prototype's pixel size; `tokens::ty` lists the roles and what each is for. Editors take `design_size()` and `design_line()`.
- Text of different roles in a row shares a baseline through `.ty_beside(role, base, cx)` in a row that centres its children, never `.items_baseline()`: GPUI's text reports no baseline, so `items_baseline` lines up the bottoms of the children's lines and smaller text sits low. `scripts/check-text-roles` rejects `items_baseline`.
- One line of text beside another role's in a row takes `.beside(role, base)` last in its chain where the two must meet to the device pixel, such as a verb and the command after it. `.ty_beside`'s move is rounded apart from the text and can leave a pixel between them at some text sizes; `.beside` needs `base` to be the row's tallest text, whose line height it takes.
- Tooltips go through chasm-app's `tooltip` module. A control that does what a command does names it with `tooltip::command(label, cmd, cx)`, which draws the key the keymap in force gives it as caps after the label; don't write a key into the label.
- Key caps (`⇧⌘I`, `⌃F`, `esc`) take a UI role, never `.mono()`: the system font draws ⌘ ⇧ ⌥ ⌃ at its letters' size, while mono fonts draw them small and light or leave them to a fallback, so a cap's modifiers and key look mismatched.
- `chasm_ui::tokens::color` reads the active `ColorScheme` from a main-thread thread-local (zero allocation and zero locking — never read colour tokens from background threads). Adding a new colour token means adding it to `ColorScheme` across all built-in schemes in `crates/chasm-ui/src/scheme/`.
- `chasm_ui::theme::color_revision` increments monotonically only when the resolved theme changes (not on zoom or font updates); cached views, markdown/diff styles, syntax highlighters and `TextSelection` colours must invalidate on `color_revision` (in `chasm-app`, reuse `style::ColorRevision`, `style::observe_theme_colors` and `style::refresh_found_colors`). Never use hardcoded `rgb`, `rgba`, `gpui::black()`, `gpui::white()`, or `Palette::dark()` for UI surfaces — take colours from `style` (or `chasm_ui::theme::palette(cx)` / `Palette::current()`).

## Terminal font

`terminal.font_family` in Chasm's `config.yaml` takes precedence, including
lists and channel overrides. If no configured family is installed, Chasm
looks for an installed monospaced family in Ghostty, then Alacritty. This
also works without a Chasm config. The fallback stays JetBrains Mono, SF
Mono, then Menlo. Only the family is inherited. It applies to terminals,
code, diffs and tool output. Interface text, font sizes and line heights
keep their own settings.

With `$XDG_CONFIG_HOME` defaulting to `~/.config`, Chasm checks these files
in order.

- Ghostty appends `font-family` entries from `$XDG_CONFIG_HOME/ghostty/config`
  and `config.ghostty`, then on macOS the same two names under
  `~/Library/Application Support/com.mitchellh.ghostty/`. An empty
  assignment clears earlier entries. The first usable family wins.
- Alacritty supplies `font.normal.family` from the first existing file among
  `$XDG_CONFIG_HOME/alacritty/alacritty.toml`, `$XDG_CONFIG_HOME/alacritty.toml`,
  `~/.config/alacritty/alacritty.toml` and `~/.alacritty.toml`.

Only direct settings in regular files up to 256 KiB count. Chasm skips
Ghostty includes, Alacritty imports and legacy YAML. Inheritance requires
installed font enumeration, currently available on macOS.

chasmd checks at startup and whenever it reloads Chasm's config. It watches
only the Chasm file. After editing a terminal config, save Chasm's config or
restart chasmd to refresh open terminals. `chasm config show` reads the files
afresh and labels an inherited family `ghostty` or `alacritty`.

## Linux desktop actions

**Reveal in File Manager** asks the desktop's FileManager1 service to
select the worktree or file. If that fails, Chasm tries the desktop
portal's OpenDirectory request, then desktop launchers such as `xdg-open`
and `gio open` to open the worktree or the file's parent folder. The
keymap command is `reveal-in-finder` on both platforms.

Set `editor` in config.yaml to a command such as `code --new-window`.
Quote executable paths containing spaces. A broken setting gives an
error. With no setting, Chasm tries known editors in `VISUAL`, then
`EDITOR`. Terminal editors open in a worktree tab. For other commands
such as custom wrappers, use the explicit setting.

Automatic discovery checks `zed`, `zeditor`, `cursor`, `code`, `codium`,
`subl`, `kate`, `kwrite`, `gedit` and `gnome-text-editor` in order. It
searches absolute PATH entries, then `~/.local/bin`, `/usr/local/bin`,
`/usr/bin` and `/snap/bin`. Editors vary in support for opening folders.

Chasm hands browser links to desktop launchers and falls back to the
OpenURI portal. When all handlers fail, Chasm shows a banner. On Wayland,
the new window may open in the background because these requests have no
activation token. The project picker runs inside Chasm. Pasting an image
or dropping an image file into the composer attaches it. Dropping other
files inserts escaped paths. For clipboard offers containing both text
and an image, GPUI prefers text on Wayland and images on X11.

### Linux release checks

On virtual KWin with Wayland and Xwayland, a GPUI probe exercised text
and PNG clipboard offers, a mixed file drop from GTK, fake file manager,
editor and browser handlers, and file chooser selection, cancellation
and a missing portal. The chooser test covered GPUI directly. Controlled
demos suppress external launches and use synthetic input.

Before release, check both a real Wayland session and native X11. Verify
file selection, folder fallback, browser focus, the configured editor's
line position, and composer paste and drop from the installed desktop
apps. Include mixed clipboard formats and large file lists. GPUI reads
only the first 4 KiB of X11 drop data.

## Agent banner content

An agent's banner is titled with its session's title. The subtitle names
the project and branch, and the profile when several are configured and
it isn't the default. The body says what happened: the start of the final
reply for a finished turn, `Approve Bash: <command>` for an approval, the
question asked, or why the turn failed or the agent stopped. Text is cut
to about two lines. Banners of one project share a notification thread,
so macOS stacks them together. Clicking one opens its agent. The content
is built in `crates/chasm-app/src/notifications/content.rs`.

## Which alerts show

`notifications.banners` is `everything` or `needs_you`. The second leaves
out finished turns and shell notifications, and goes by the attention's
rank, as the needs-you count does. It says nothing about sounds.

A project's **Mute notifications**, in its menu and the palette
(`mute-project`), stops its banners and sounds, those of agents that need
the user too. Unread marks and every count stay. chasmd keeps it with the
project (`projects.muted`, `ProjectRow::muted`), so it survives a restart
and the project being closed and opened again. An agent goes by its own
project, not its lead's, and one without a project is never muted. Muting
takes back the banners showing, and what a muted project raises is spent,
so unmuting brings nothing back. The rules are in
`crates/chasm-app/src/notifications/policy.rs`.

An automation's runs are told by notices, not by their chats' attention:
chasmd writes one with what it tells and sends it with the automation until
the app says that it told (`crates/chasm-daemon/src/automation/notices.rs`).
They show under both values of `notifications.banners`. A run in view, a
muted project or banners turned off count as told. What counts a run among
what needs the user is in `crates/chasm-app-state/src/sidebar/attention.rs`.

## Linux notification banners

Turn on **Notification banners** in Settings → Notifications, or choose
**Turn on notification banners** in the command palette. The choice is
saved per channel and starts off. Turn the setting off, or use **Turn off
notification banners** in the same palette, to stop them.

While Chasm is running, an agent that needs you or finishes an unread turn
can send a banner. An agent visible in the focused window stays quiet, as
do snoozed and archived agents. So does a finish that is reported to the
agent that prompted it: chasmd leaves it out of the session's attention
(`crates/chasm-daemon/src/finish.rs`), so banners, sounds, the unread mark
and every count agree without the app deciding anything. The sidebar shows
such an agent with the finished mark in grey. A banner's summary is the session's
title, and its text is the project and branch line followed by what
happened (see Agent banner content). Shell notifications stay out of
Linux banners. Chasm requests silent delivery and doesn't set a launcher
badge.

The desktop's freedesktop notification service controls delivery. If it's
missing or refuses a banner, Chasm skips that alert and tries again on the
next one. Repeated alerts for a session in the same channel replace its
banner when supported. On desktops with notification actions, clicking
opens that agent and asks the window manager for focus. The window may
only request attention, especially on Wayland without an activation token.
If the agent is gone or archived, Chasm says so. After Chasm quits, clicks
on old banners in desktop history can't launch it or select an agent.

With `ui.keep_running` on, the app outlives its last window
(`background.rs`) and has a tray icon (`tray.rs`), a StatusNotifierItem
served over zbus. Desktops without a watcher or host for these show none,
so a second launch must always reach the app: without its socket, closing
the window quits. A second launch that finds the app without a window and
replaced on disk starts the installed one in its place. An app under dev
control has no icon.

The Linux notification and tray tests require `dbus-daemon`. They start a private
bus without service activation and run a fake notification service there.

## Notification sounds

On macOS, choose **chasm → Turn On Notification Banners…** in the bundled
app. Banners are silent by default. To give each kind its own sound, add
this to `~/.config/chasm/config.yaml` and save it. Changes apply to the
next banner.

```yaml
notifications:
  sound:
    needs_you: Glass
    finished: Ping
    shell: Pop
channels:
  dev-foo:
    notifications:
      sound:
        finished: none
```

`needs_you` includes questions, approvals and failures. `finished` is
for an unread completed turn. `shell` is for notifications from programs
in a terminal (OSC 9 or 777). Use `none` to silence one kind, including
in a channel override.

Use the built-in name without a path or extension. The choices are `Basso`,
`Blow`, `Bottle`, `Frog`, `Funk`, `Glass`, `Hero`, `Morse`, `Ping`, `Pop`,
`Purr`, `Sosumi`, `Submarine` and `Tink`. An invalid choice leaves the
inherited value in effect. Check for errors with `chasm config check` and
see the effective values with `chasm config show`.

For a custom sound, put a short audio file in `~/Library/Sounds` and set
the value to its filename, for example `finished: chime.wav`. Use a
`.wav`, `.aiff` or `.caf` file under 30 seconds in a
[format supported by macOS notifications](https://developer.apple.com/documentation/usernotifications/unnotificationsound).
To convert an MP3 to a PCM WAV, run
`afconvert chime.mp3 -f WAVE -d LEI16 ~/Library/Sounds/chime.wav`.

The app plays the built-in names from `/System/Library/Sounds`; the
bundle holds no sound files, so the updater can reject every link in a
release archive. A missing file leaves the sound silent. Sounds follow the same
rules as banners, so a visible session gets neither. Focus and System
Settings → Notifications can silence them. Linux accepts the settings
but ignores them.

## Motion

What hover reveals eases in over `motion::FADE` (120 ms) instead of popping: give the hover group (a `.group(name)` that is unique on screen, not shared by every row) a `Hover::probe(name)` child, and its revealed element `Hover::revealed(el, &name)` in place of `.invisible().group_hover(…)` (`chasm_ui::fade`). An element the app mounts on hover state takes `Hover::appearance` and `Hover::appearing`. They fade in and go at once, and ask for frames only while the pointer is on the group and the fade runs. Reduce Motion and the demo's frozen clock turn them off, so tests and screenshots see elements at once. Hover tints are GPUI hover styles and stay instant.

An agent's status glyph, in the sidebar and on its tab, crossfades into the next over `motion::GLYPH`, and the sidebar row of one that was working and now is done, needs the user or has failed takes a tint in that status's colour (20%) that decays over `motion::TINT` (`status_fade.rs`). The shell notes a change when a model it already showed is replaced by one that differs, so first paints, reconnects, re-sorts and scrolling never fire it. The one exception is a launch: the resting glyphs of the last run's rows cross into the live ones (see [Launching](#launching)). Frames are asked for only while a fade or tint runs.

A sidebar row that comes makes its room from the top as it fades in, and one that goes gives its room up as it fades out, over `motion::ROWS` (`sidebar/ease.rs`): an agent or worktree that starts, ends or is archived, and what a project, its quiet worktrees, a lead or the Snoozed group folds. `SidebarView::relist` finds what came and went (`Handover`) and hands it to the rows as a `sidebar::Swap`. Only what the list already showed and carries on with eases: a load, a reconnect, another profile, focus mode, a changed setting and a re-sort show at once. While rows move, a line being revealed is followed, and a row on its way out takes no press. Chevrons of folds are `ease::chevron`, which turns over `motion::CHEVRON` when it is drawn pointing another way than it last was. The sidebar of several machines (`multi_sidebar.rs`) turns its chevrons, but its rows come and go at once. In tests rows are where they end up at once, unless a test sets `EASES`.

A sideways swipe of two fingers over the sidebar's rows switches profile (`sidebar_view/pages.rs`). The page, which is the attention line and the rows, follows the fingers one to one, with the next profile's beside it. `chasm_ui::swipe::Swipe` turns the packets into where the page is and where it goes on release: past half way or with a flick it goes on, else it springs back on the physics of `bounce.rs`, as it does at the first and last profile. A gesture keeps the axis it starts along, moves one page at most, and is a trackpad's, not a wheel's. On macOS momentum moves nothing; on Windows gpui ends a gesture only after its momentum, which moves the page too; Linux has no swipe, as gpui doesn't say there when a gesture starts. The page beside is a picture (`Beside`), built once as it comes into view from the rows of `Shell::all`, and with the folds the profile was left with: the first swipe to a profile since launch shows its projects unfolded until chasmd sends its folds. On release the switch goes to chasmd, and the picture stays until that profile's `Workspace` arrives and the live rows take its place; a rejected switch brings the page back. Frames are asked for only while the page springs. With Reduce Motion the page stays still, and the release alone switches. A switch by click or key shows at once, and the sidebar of several machines has no swipe.

A prompt the user sends in a chat fades in while rising `motion::LAND_RISE` over `motion::LAND`, and the composer's Send and Stop crossfade over `motion::SWAP`. Only what this view saw go out animates (`ChatView::landing`); prompts loaded or scrolled to draw at rest, and the transcript's own jump and row heights stay instant. What a send will add above the prompt is there from the send on, such as the line that says the agent starts again (`RowKey::Restarting`), and the notice that comes later takes its place: nothing is put in above a prompt at rest.

A switch in Settings (`toggle` in `settings.rs`) slides its knob, slightly stretched on the way, and crosses its colours over on `motion::switch_spring` when its value changes on screen, by the user or from outside. It draws at rest when it comes to show, and a second click turns it back halfway.

The steps of a server's install (`servers/progress.rs`) sit on a rail that fills as each ends in a checkmark: its disc pops in slightly past its size, the mark is drawn, and after the last one the list's border glows once over `motion::TINT`. Steps that end together show 180 ms apart. Only the drawing trails: buttons and headings follow the install itself, and a failure shows at once, without the pop.

A file on its way into the composer takes its tile's place and size at once, so the composer changes height once (`chat/attachments/importing.rs`). The tile is empty, in the composer's tone, and shows a spinner only after `motion::SLOW_ANSWER`. Its picture is decoded before the attachment lands and fades in over the empty tile (`chasm_ui::fade::filling`). Files read within two frames show no empty tile at all.

A scroll area with a clipped viewport shows soft shadows at the edges past which it has more content (`chasm_ui::scroll_edges`): add `scroll_edges(&handle)` after an area whose view keeps a `ScrollHandle`, `ListState` or `UniformListScrollHandle`, or wrap a handle-less `Stateful<Div>` in `shaded(…)`. They fade in like hover reveals, and only then ask for frames. The chat transcript uses `skip_initial_fade()` when its timeline loads so switching chats shows the shadow at its current strength immediately.

## Launching

The first frame shows the last run's sidebar, tab strip and theme at half
strength, from `afterimage.json` in the channel's data directory
(`afterimage.rs`), until chasmd's rows and workspace are in (`shell/dimmed.rs`).

- It is a picture. The shell's model stays empty until the live rows come, so
  nothing that acts, saves or looks for what is gone reads the last run's rows.
  They take no clicks, and a click on one isn't kept for later. Search, History
  and Settings work and aren't dimmed.
- What goes stale the soonest isn't in it. Agents are drawn at rest, and pull
  request checks and diff counts are grey.
- The live rows take over in place and brighten over 200 ms, those that are new
  fade in and those that went fade out. Just after chasmd starts they wait, at
  most 800 ms, until projects' worktrees are read. The main area waits at most
  150 ms for its chat, then fades in, or shows at once if the launch was
  quick enough that there was no wait to see.
- There is one thing to look at in the main area. The logo shows after 600 ms,
  or 1 s over a dimmed sidebar, and what the launch waits for shows under it
  600 ms later. The logo is gone before the content fades in. An error page
  takes the place of both.
- Reduce Motion swaps the rows and the content at once, and the logo stands
  still.

The file holds session titles, so only the user can read it. A session that is
deleted leaves it at once, or as soon as the next launch has chasmd's rows. It
holds the active profile's rows, is written at most every 5 s and on quitting,
and is ignored if another version of the app wrote it. Bump `VERSION` in
`afterimage.rs` when its form changes.

`scripts/launch-demo STATE OUT CASE...` records launches at real speed. Builds
with the `demo-capture` feature also read `CHASM_DEMO_LAUNCH_SLOW`, which holds
back the stages of connecting, and `CHASM_DEMO_STILL`, which reduces motion:
see `launch_demo.rs` and, in `chasm-app-state`, `sync/demo.rs`.

## Toasts and banners

Say that a routine action went as asked (removed, merged, rebased, copied) with a toast, `Shell::toast` (`crates/chasm-app/src/toast.rs`): one line at the main area's bottom right, with at most one action, which goes by itself after 5 s, 8 s with an action, and holds while the pointer is on it. It never takes focus. A failure, a refusal or something that needs the user stays a banner (`Notice` in `shell.rs`) until dismissed, as do the connection, config and crash banners.

## The prototype

`prototype/` holds the HTML prototype, the behaviour and look reference for the app. It has no build: `python3 -m http.server 8123 --directory prototype` serves it with live reload. Checks skip it.

`scripts/proto-shot` renders the prototype in headless Chrome to a PNG, for side-by-side comparison with `scripts/demo-app shot`; see its `--help`. `bun scripts/demo/agents/proto.ts HTML OUTDIR [SCENE...]` renders the native subagents prototype, HTML, in the state of each agents scene that `scripts/demo-app shoot` captures.

## Running the app

`just demo-app` runs chasm-app against a demo fixture. A window launched from a background shell opens behind other windows, and GPUI doesn't draw a covered window, so captures show its first frame (an empty window) however far it got. Check the app's stderr instead: it prints `chasm-app: welcomed by chasmd on channel <channel>` and then `chasm-app: ready on channel <channel>`.

Each launch also logs when it reached a stage, on stderr as `chasm-app: launch: <stage> +<ms since the app started> ms` and in the channel's data directory in `launch.log`, whose lines start with the Unix time in milliseconds. The stages are `spawn` (only if no chasmd listened), `socket`, `welcome`, `index`, `workspace` and `timeline` (the first chat's, if one is open). chasmd says in `chasmd.log` when it had its environment, was serving and had recovered: `chasmd: startup: <stage> +<ms since it started> ms`.

`scripts/demo-app` needs [Bun](https://bun.sh) 1.5 or later, on PATH or in `~/.bun/bin`. Its code is `scripts/demo/`, which runs without installing anything. `scripts/check-demo-types` type-checks it and `scripts/test-demo-code` runs its unit tests. `scripts/ui_test.py` tests its commands and `just ui` without a demo. `just check` runs all three.

To drive the window offscreen, start it with `scripts/demo-app --control --state DIR` (debug builds only). See `scripts/demo-app --help` for input and capture commands. `scripts/demo-app up --control --scenario showcase --state DIR` (DIR outside `$HOME`) starts a realistic, seeded demo with a frozen clock, and `scripts/demo-app shoot` takes its scenes to PNGs, failing if any of the user's own strings show up in them.

In a hidden debug window, `wait-id` waits up to three seconds for a named control to paint and prints its bounds in points (`x= y= width= height=`). `click-id` waits the same way, moves the pointer to the center and clicks only if the bounds stay the same after hover. Both commands reject duplicate IDs, clipped controls and covered centers immediately.

```sh
scripts/demo-app click-id --state "$state" history
scripts/demo-app wait-id --state "$state" history-close
```

Only controls marked with `dev_control::target` participate. See `scripts/demo-app --help` for the IDs. For example, `search-query` appears when the search field has focus, so a script can wait for it before typing.

For behaviour checks, `scripts/demo-app up --control --state DIR` routes to the Linux worker by default and returns once the app is ready; pass `--local` when you need the Mac (see [routed demos](routed-checks.md#routed-demos)). The safety rules for demos are in `AGENTS.md`.

### Named worktree URLs

Run `scripts/test-demo-urls` on a machine with embedded browser support.
It starts a local hidden showcase, serves three pages from two worktrees,
and reads the process menus with `scripts/demo-app port-menus`. Copy targets
are checked before clipboard dispatch. The palette's Shift+Enter goes to
the controlled app's URL recorder. The browser picker loads a real localhost page.
HTTP and WebSocket clients connect directly to loopback with the advertised
Host, so this doesn't check the system browser's DNS or proxy settings.
The test reassigns a port while a WebSocket is open, moves a live server
outside its checkout and tears down the fixture on exit.

## Offscreen regression tests on Cachy

Run `just ui` from the Mac for the full suite, or select a scenario with
`just ui --scenario terminal`. Each scenario drives a fresh hidden showcase
through `scripts/demo-app`, or the demo its `DEMO` arguments name. The app uses GPUI's headless WGPU renderer and
Cosmic Text on Linux. Keep native coverage for AppKit, window focus,
macOS fonts and performance. Even with the demo clock frozen, the memory
readout can change and a shell title can update asynchronously from
`shell` to `zsh`. Assert painted state and inspect the
images instead of comparing whole-frame hashes across runs.

| Scenario | What to look for |
| --- | --- |
| `browser` | Open a loopback page beside a new fake Claude chat. Drag and reset the divider, resize the window, maximise the page over the chat and put it back, rest on a sidebar row so that its hover card opens beside the page and then over it, mark the card and send a note, then check that the draft survives. Click, type and scroll in the page, cancel Annotate, resize the window while a busy page is being captured, split a second chat's page down and drag it, then get refused navigating away from loopback and annotate the page anyway. The note's picture must have the window's pixels per point and detail finer than a point. Inspect the note popover, the crop in the chat and the warning line. |
| `changes_commit` | Ask the agent to commit by click and by key, with the list open and closed: one idle, one at work, and a new one where the agent is archived. The button is gone once all is committed and while the base has new commits with the list closed. |
| `browser_logins` | Sign in to a local app beside one chat: a chat in another worktree of the project is signed in, one in another project isn't. Clear browser data from the palette signs out both open pages of the project and leaves the other project signed in. |
| `browser_shots` | While another chat shows, an agent takes pictures of its page: signed in though never shown, at the size it has, a phone's and a desktop's, with a fade-in ended, and in light and dark. It waits for text and an element that come and go. The window doesn't change. Another size or theme is refused once the page shows, which is then in its usual theme at the pane's size with its animations running. |
| `changes_discard` | In the lab, with a repository the scenario fills: discard a hunk, a file and everything in the maximised changes panel, and undo each. Git's status and the files' bytes are checked after every step. |
| `changes_live` | The agent edits and commits while the panel is open and scrolled: the line being read stays and Uncommitted becomes the commit. A commit referred to in the chat is what the agent receives. |
| `changes_look` | Everything, Last turn, Uncommitted, a commit, a range, by turn and the base's commits, by click, stepper and key, with the list closed and open, beside the chat and maximised. |
| `changes_push` | Push, replace pushed commits and be refused after someone else pushed, against a local bare remote; create a branch from a detached HEAD; merge into the base. |
| `changes_rebase` | Rebase with uncommitted changes and undo it; one that stops, is resolved by the agent and continues; one aborted; changes set aside that conflict, put back with markers and undone. |
| `diagnostics` | Open from Settings, the config banner and the doctor alias. Check the first and last groups with filters pinned, the broken demo config, report previews, an unavailable demo socket, cancellation and recovery. |
| `merges` | In the lab, with a live clock: a lead's four workers and one agent of its own merge into `main` behind a pre-merge check that the scenario holds open. Check the queue, a failed check while its agent works and once it stopped, the second try, a conflict, a question, a worktree's own heading, and the count of landings on `main`, which goes by itself 30 seconds after the last. |
| `navigation` | Select invoice, open a loaded History preview, return to invoice, then search for passkey and open an untitled agent in that worktree. |
| `review` | Deny a fake approval, expand the folded turn to see the receipt, then switch from source to test and wait for the selected patch to load. |
| `showcase` | Inspect overview, approval, diff review, focus mode, palette and History after the same settling intervals as the screenshot workflow. |
| `terminal` | Open an invoice shell and check the output row and fresh prompt. The typed command has two spaces between arguments and its output has one. |
| `worker_approvals` | In the lab, with a live clock: a lead's three workers wait at once. Allow the oldest above the lead's composer, check that a click as the next takes its place answers nothing, answer one in its own chat, and check that the lead's own request sits below its workers'. |

Use the showcase's generated session IDs for `worktree-agent-<session>`
and `worktree-untitled-selected-<session>`. Wait for `history-preview` for
loaded text and `search-selected-<query>` for an indexed hit. Use a single
public, ID-safe search token. In the paused showcase, `approval-denied`
checks the expanded receipt. `diff-file-N` and `diff-selected-N` use
zero-based indices. Inspect patch content in the shots. For a terminal,
click `new-shell-<worktree basename>` and wait for `terminal-ready`,
`terminal-input` and `terminal-output` in sequence. These targets depend on
the showcase prompt and the specific command in `terminal.py`.

The `changes_*` scenarios share `scripts/ui_git.py`, which fills the
worktree of a lab agent and asks git what was done to it. The panel tells
what it has drawn by `changes-shows-<what>` (`all`, `last`,
`uncommitted`, `commit-N`, `commits-A-to-B`, `turn-N`) and
`changes-files-<count>`, and that it has read the base's new commits by
`changes-base-has-<count>`. A control that can't be used now is named
`<id>-blocked`, so waiting for `<id>` waits until it can.

The `browser` scenario serves its page from the batch on `127.0.0.1` and
needs a worker build with WebKitGTK 4.1 (2.42 or later to build, 2.52 or
later to show pages) and GTK 3's `broadwayd`. Without them the app builds
without the Linux page and the case stops at `browser-ready`. The page reports loads, sizes, clicks,
keys and scrolls back to the scenario, and the scenario decodes the
note's PNG and layout from the fake Claude's `received-*` log. A hidden
window is never active, so after Annotate is cancelled the page doesn't
get the keys back until it is clicked. To reproduce a step by hand, start
a showcase, then use `scripts/demo-app browser --state "$state" URL
SESSION [right|down|left|up]` and `scroll --state "$state" X Y -- DX DY`,
and press Annotate with `keys --state "$state" ctrl-shift-m`, its Linux
key. Wait for `browser-ready`, which shows while the live page can be
annotated, `browser-page`, `browser-divider`,
`browser-frozen`, `browser-note` and `browser-blocked`, which shows with
the "Only local web pages" line. Stop it with `scripts/demo-app down`,
which also ends the page's WebKit processes.

See [routed checks](routed-checks.md#offscreen-ui-batches) for repeats,
private captures, cleanup and adding scenarios.
