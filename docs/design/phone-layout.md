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

Two CSS hooks complement it (both in the legacy Tailwind config / stylesheet):

- `touch:` variant — `@media (pointer: coarse)`. For tap-target sizes and
  anything that otherwise depends on hover. Independent of width: a tablet is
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
