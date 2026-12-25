# Viewing worktree files in the browser

Agents write Markdown write-ups, HTML reports, charts. VK can open any file
in an attempt's worktree in a new browser tab, from the same server and port
as the UI, with Markdown rendered. There is deliberately no source browser:
you get to a file in one of three ways.

| Way in | Where | Opens |
|---|---|---|
| A link in the conversation | `[the report](docs/report.md)` or a bare path in inline code, `` `out/index.html` `` | `/view-file?path=` with the path as written |
| Quick-open | the file-search icon in the attempt header (phone: the actions menu) | search results by `/files/` URL; a typed path by `/view-file` |
| The Diffs panel | the eye icon on a changed `.md`/`.html`/image/PDF file | `/files/` URL of the file as it is on disk now |

The Diffs button shows the whole file as it is on disk, not the diff. It is
not offered for deleted files.

## Routes

All under `/api/task-attempts/{id}/`, in
`crates/server/src/routes/task_attempts/files.rs`:

- `files/{*path}`: the file at `path`, relative to the **workspace root**,
  the directory that holds one worktree per repo. So paths start with the
  repo name (`vibe-kanban/docs/x.md`), the same as diff paths. That keeps a
  page's relative links working, including ones that reach a sibling repo.
  - `.md`/`.markdown` is rendered to a page (pulldown-cmark, GFM: tables, task
    lists, footnotes, strikethrough) unless `?raw` is given. Raw HTML in the
    Markdown passes through, inside the same sandbox.
  - Web formats (HTML, CSS, JS, JSON, images, fonts, PDF, media) are served
    with their own type. Anything else that looks like text is `text/plain`,
    so source files show instead of downloading. Binary files download.
  - A directory redirects to its trailing-slash form and serves its
    `index.html`. There is no directory listing.
  - `Cache-Control: no-cache`, since agents rewrite these files.
  - Refused: `..`, anything whose canonical path (symlinks followed) is
    outside the workspace root, and files over 100 MB.
- `view-file?path=`: a path as an agent writes it, either relative to its
  working directory (`agent_working_dir`, the repo directory for single-repo
  projects) or absolute inside the workspace. It redirects to `files/...`.
  The frontend never has to know the workspace layout.
- `file-search?q=`: up to 50 workspace files whose path contains every word
  of the query, file-name hits first. It walks the worktree live and honours
  `.gitignore`, so new uncommitted files appear but gitignored build output
  doesn't. Quick-open always offers "open the path I typed" for that case.

## Security: same origin, sandboxed

Pages are served from the VK origin, and the VK API has no auth
(`docs/design/mcp-auth.md`). An agent-written page with scripts must not be
able to call it. Every response except PDFs carries

    Content-Security-Policy: sandbox allow-scripts allow-forms allow-modals
        allow-popups allow-popups-to-escape-sandbox allow-downloads

with no `allow-same-origin`, which gives the document an opaque origin. Its
`fetch`/XHR calls carry `Origin: null`, and `validate_origin`
(`crates/server/src/middleware/origin.rs`) refuses those. Navigations and
no-CORS subresource loads (`<img>`, `<link rel=stylesheet>`, classic
`<script src>`) send no Origin and work. Those are read-only GETs.

Consequences for pages:

- **Works:** inline and classic scripts, CSS, images, relative links,
  self-contained reports such as Playwright's HTML report or coverage HTML.
- **Doesn't work:** anything that needs CORS from the page's own origin:
  `<script type="module">`, `fetch()` of a JSON data file next to the page,
  web fonts, `crossorigin` attributes. A Vite `dist/` build is
  module-based and also uses root-absolute `/assets/` paths, so view it through
  the dev-server preview instead. `localStorage` and cookies are unavailable.
- PDFs skip the sandbox because Chrome's PDF viewer refuses to run in a
  sandboxed document. A PDF can't call the API anyway.

Allowing `Origin: null` on the file routes would fix the CORS cases, but any
sandboxed iframe on any website also sends `Origin: null`. It could then read
worktree files from a VK on localhost. A separate port or origin for the file
server would fix that properly; it wasn't worth it for v1.

The API test `crates/server/tests/api/files.rs` checks the sandbox header and
that the API refuses `Origin: null`. If either changes, revisit this section.

## Agent instructions

The default VK system prompt (`DEFAULT_VK_SYSTEM_PROMPT` in
`crates/services/src/services/agent_prompt.rs`) tells agents to link files
by path. Users who have edited their VK system prompt keep their own text and
don't get this line (see `docs/design/agent-prompts.md`).

## Frontend

- `frontend/src/utils/fileViewer.ts`: URL builders, link and inline-code
  path detection, and quick-open entries.
- `ReadOnlyLinkPlugin` makes links to local files open in a new tab when the
  editor has an attempt (`taskAttemptId`). Without one they stay inert, as
  before.
- `wysiwyg.tsx` reuses `ClickableCodePlugin` for inline code naming a
  viewable file type (`.md`, `.html`, `.svg`, `.pdf`, images), with an
  optional `:line` suffix. Other paths in code spans aren't made clickable.
  They usually name source files that are better read in the Diffs panel or
  an editor.
- `OpenFileDialog` is the quick-open box. `DiffCard` has the eye link.
