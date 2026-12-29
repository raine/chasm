# Vendored code

This crate was copied from draftmux and is maintained here. No shared
repository links them, so draftmux fixes have to be ported by hand. It was
copied with `chasm-markup`, `chasm-markup-view` and `chasm-editor` from the same
commit.

## Source

- Repository: draftmux (`https://github.com/raine/draftmux`), MIT license, same
  author
- Commit: `092b3695ff4fd34ed75c57a6572876e3f20819a8`; the last commit to touch
  `crates/ui` was `556d9acdb1cdad0d3d0064b82b874d5d61ddd1bd`
- Crate: `crates/ui` (`draftmux-ui`)

## Files

| Chasm | draftmux |
| --- | --- |
| `src/lib.rs`, `src/assets.rs`, `src/inline_text.rs`, `src/menu.rs`, `src/selectable.rs`, `src/system.rs`, `src/system_other.rs`, `src/theme.rs` | the same paths |
| `assets/icons/check.svg`, `assets/icons/alert-*.svg` | the same paths |

The alert icons are GitHub's octicons (Primer, MIT).

## Local changes

- The package is `chasm-ui`. `editor` is a dependency key for `chasm-editor`.
- `lib.rs` declares only the copied modules, and its module doc no longer
  calls the crate draftmux's.
- `assets.rs` keeps only the checkbox and alert icons, which the markdown
  renderer draws.
- The `tempfile` dev-dependency is removed with `file_watch`.
- `tokens.rs` is Chasm's own: the prototype's design tokens. `theme.rs` has
  one dark `Palette` built from them, pruned to the fields Chasm's widgets
  read, without draftmux's light palette or Reduce Transparency tints, and
  `menu.rs` reads `tokens::color` directly and adds `MenuItem` builders and
  `anchored_menu`.
- `inline_text.rs` drops review marks (`Segment::mark`, `SegmentMark`,
  `MarkHandlers`, `HunkClick`, `InlineText::marks`) and the drawing and
  hit-testing of tracked ranges. `selectable.rs` drops tracked ranges
  (`set_tracked`, `tracked_rects`, `TrackedClicked`). `system.rs` drops
  `reduce_transparency`.

## Not copied

- `activity.rs`, `file_watch.rs`, `fold.rs`, `scrollbar.rs` and
  `tooltip.rs`: nothing in Chasm uses them yet. `bounce.rs` comes from aven
  instead (below).
- Every other icon, with its constant and `ASSETS` entry: agent logos, tool,
  toast, spinner, Slack and window chrome icons.

## `src/bounce.rs` from aven

The rubber band at the ends of a list is copied from aven, whose own copy
adapts `gpui-base`'s `scroll_bounce` and `overscroll` modules (Apache-2.0).

- Repository: aven (`https://github.com/raine/aven`), same author
- Commit: `8854bb31f895d91c298f543996287a8762bf14e0`
- File: `crates/aven-desktop/src/bounce.rs`

The physics (`Physics`) is unchanged. `Bounce` adds `release`, which lets
go of an edge a gesture caught before a scroller inside the list took the
gesture over, and `returning` and `speed`, with which `swipe.rs` moves a
page sideways on the same physics. `ListBounce` differs:

- Wheel notches and every scroll under Reduce Motion are left to the list,
  so a scroller inside a row still takes notches. aven scrolls them itself.
- At its end a list may report an offset past its range; the end is read
  from `is_following_tail` and `is_scrolled_to_end` instead.
- Leaving the end goes at least a pixel and a half at once: gpui puts an
  offset within a pixel of the end back at the end, which held a slow pull
  up from a tail-following list there. `leave_end` does the same for a list
  that handles its scrolling itself.
- An end reached while rows past it are unmeasured doesn't stretch.
- `ListBounce::on_scroll` tells of the scrolling it took over, which the
  list's own scroll handler doesn't hear of.
- Unit tests for the physics and the scroll range.
