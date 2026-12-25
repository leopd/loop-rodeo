# Phone layout (classic UI)

How the classic UI arranges itself on a phone in portrait, why, and what has
and has not been checked on real devices. Diffs and preview are out of scope:
they work as before and are not tuned for small screens.

## What "phone" means

`useIsPhone()` (`frontend/src/hooks/useIsPhone.ts`) is `(max-width: 639px)` —
everything below Tailwind's `sm`, so it lines up with `max-sm:` classes.

This is separate from, and narrower than, `isMobile` in `ProjectTasks.tsx`,
which is "below 1280px, no room for side-by-side panels" and also covers
tablets and narrow desktop windows. Phone-only changes must key off
`useIsPhone`, not `isMobile`.

Two CSS hooks complement it (both in `src/styles/legacy/index.css`):

- `touch:` variant — `@media (pointer: coarse)`. For tap-target sizes and
  anything that otherwise depends on hover (Tailwind 4's `hover:` applies
  only where the device can hover, so it never shows on a phone). Independent of width: a tablet is
  `touch` but not a phone.
- `--font-prose` / `font-prose` — running text. Chivo Mono on wide screens,
  the system proportional font under 640px. Applied to `.wysiwyg` content
  (messages, task descriptions, the composer) and card descriptions. UI
  chrome, tool output and code stay monospace.

## What changes on a phone

| Area | Wide | Phone |
| --- | --- | --- |
| Global navbar | Always | Hidden while a task is open (`utils/navbarVisibility.ts`) |
| Task header | Breadcrumb + row of icons | One row: back, title, one menu (`PhoneTaskHeader`) |
| View controls | Header icons | Inside the menu (`AttemptHeaderActions compact`) |
| Scroll to bottom | Header icon | Floating button, only while the end is out of view |
| Follow-up box | Editor above an action bar | One row; tools fold away (`FollowUpComposer compact`) |
| Board | Five columns, drag and drop | One status at a time behind tabs (`TaskStatusList`) |
| Changing status | Drag | "Move to" in the task menu (available everywhere) |

Measured in headless Chromium at 390×844, the conversation went from
340–556px tall to 704px, and from about 170px to 316px with a 344px keyboard
up.

### Decisions worth knowing before changing them

- **Composer tools unfold on focus and only fold from the toggle.** Folding
  on blur looks tidier but breaks on iOS: tapping a button blurs the editor
  first, and the button would be unmounted before the tap reached it.
- **Queue is spelled out; its cancel lives in the "Message queued" notice.**
  As bare icons (a clock, then an X, beside a red stop) nobody could tell
  what they did. Send and Stop stay icons. Two behaviours behind them are
  easy to trip over and are *not* phone-specific: editing the text of a
  queued message cancels the queue, and Stop discards a queued message
  (the text stays in the editor as a draft).
- **A scheduled send pins the tools open.** Its countdown and cancel button
  live there and there is no primary action to show instead.
- **The board tab is remembered per project in `sessionStorage`**, so going
  back from a task returns to the tab it was opened from. With nothing
  remembered it opens on In Review, then In Progress, then To Do.
- **No drag and drop in the phone list.** It fights with scrolling. Reordering
  within a column is therefore not possible on a phone.
- **Message actions (copy/edit) appear on tap on touch screens**
  (`ui/wysiwyg/tap-reveal-actions.tsx`). Always-visible buttons covered the
  first line of text; floating them narrowed the whole message, because the
  editor root is a block formatting context.
- **At-bottom state lives in its own React context**
  (`ConversationScrollContext.tsx`). The conversation list reads the sibling
  context and must not re-render every time that flag flips.

## Diffs and the git toolbar (all screen sizes)

Found while chasing "I press Rebase and nothing happens for many seconds" on
a task with a very large change; none of it is phone-specific, the phone is
just where it hurt most.

- **Every file starts collapsed, and a collapsed file's diff is not built.**
  `DiffCard` used to call `generateDiffFile` (parse and highlight both
  versions, on the main thread) for every card whether open or not, as each
  file arrived on the diff stream. Measured in desktop Chromium on a 60-file,
  90,000-line change: five main-thread stalls of 250-340ms in the first two
  seconds after opening the diffs view, none after the change. A phone is
  several times slower, which stretches that into many seconds of a page
  that doesn't answer taps.
  Each diff is built once. An earlier reading of the same measurement as "a
  stall every second, forever" was wrong: the measuring window had started
  while the stream was still delivering files. With instrumentation, ten idle
  seconds showed two re-renders per card (the 5s branch-status poll) and no
  rebuilds, with files open or not. "Expand all" on a huge change still pays
  for every file at once.
- Line counts in a card's header come from the server (`diff.additions`),
  so they don't need the diff either.
- The whole card header toggles the file, not only the 24px chevron.
- **Rebase reports itself.** While the request runs the status chip says
  "Rebasing..." (it used to keep showing "N commits behind"), and a clean
  rebase leaves "Rebased!" on the button for two seconds. Before, success
  changed nothing on screen but a commit count.
- In the single-panel layout (below 1280px) a git error is shown above the
  diffs; the banner otherwise lives with the conversation, which is hidden
  there.

## Viewport height and the keyboard

`NormalLayout` sizes the app shell with `var(--app-height, 100dvh)`.
`useAppHeight` keeps the variable equal to `visualViewport.height`.

- `h-screen` (100vh) is taller than the visible page on phones whenever the
  browser's toolbars are showing, which put the Send row under the toolbar.
- On iOS the keyboard does not resize the layout viewport at all, only the
  visual one; hence the JS. iOS also scrolls the page to reveal the focused
  field, which after the resize only pushes the header off screen, so the
  hook scrolls back to the top — but only while focus is inside the shell,
  because dialogs are positioned against the full-height page and still need
  that scroll.
- Readings taken while pinch-zoomed (`scale !== 1`) are ignored.
- Android Chrome gets `interactive-widget=resizes-content` in the viewport
  meta, which makes the keyboard resize the layout itself; the hook then
  agrees with it.
- Fields are forced to 16px on coarse pointers, because iOS Safari zooms the
  page on focusing anything smaller and does not zoom back.

## Not verified on real devices

Everything above was checked in Chromium's phone emulation, which does not
emulate Safari's toolbars, the iOS keyboard, focus zoom, or safe-area insets.
The following rest on documented browser behaviour and need a look on an
actual iPhone (and ideally an Android phone):

1. The keyboard: shell shrinks, composer sits directly above the keyboard,
   header stays on screen, no leftover gap after the keyboard closes.
2. No zoom when focusing the composer or a dialog field.
3. Dialogs with text fields (new task, edit branch name) remain usable with
   the keyboard up.
4. Installed to the home screen (the manifest is `standalone`): the composer
   clears the home indicator (`env(safe-area-inset-bottom)` padding).

## Re-measuring

Run the worktree's frontend against a backend and drive it with Playwright
using a phone context (`viewport: 390×844, isMobile: true, hasTouch: true`);
shrink the viewport to ~500px tall to imitate a keyboard. Useful selectors:
`[data-virtuoso-scroller]` (conversation), `[role=tablist]` (board tabs),
`[data-testid=follow-up-tools]` (unfolded composer tools). jsdom cannot
measure any of this — the unit tests cover structure and behaviour, not
pixels.

## A new task that didn't open (all screen sizes)

Creating a task navigates to it from the reply to the create request. The
page used to treat "the board's task stream doesn't list this id" as "no such
task" and go straight back to the board, and the stream is a separate
connection that can be behind the reply. On an idle machine the stream usually
wins; under load it doesn't, and the new task appeared not to open.

`ProjectTasks` now asks the server about a task the board doesn't have, and
only leaves on a 404. (This was fixed on `main` independently while this
branch was open; the branch keeps main's version and adds the browser test.)
`e2e/tests/lifecycle.spec.ts` reproduces the race by holding the
task stream back 1.5s with `page.routeWebSocket`.
