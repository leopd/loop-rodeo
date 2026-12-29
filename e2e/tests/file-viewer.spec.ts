import { mkdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { test, expect } from '../support/fixtures';

// Worktree files open in a new tab from the same server, Markdown rendered,
// in a sandbox that lets a page's scripts run but not call the API. See
// docs/design/file-viewer.md.

const REPORT = `# Agent report

| check | result |
|---|---|
| lint | ok |

See [the page](page.html).
`;

// Writes what it could do into the page: whether its own script ran, and
// what happened when it tried to read the API.
const PAGE = `<!doctype html>
<p>script: <span id="ran">no</span></p>
<p>api: <span id="api">pending</span></p>
<script>
  document.getElementById('ran').textContent = 'yes';
  fetch('/api/health')
    .then((r) => r.text().then((t) => r.status + ' ' + t))
    .catch(() => 'blocked')
    .then((s) => { document.getElementById('api').textContent = s; });
</script>
`;

test('a worktree report opens rendered in a new tab, sandboxed', async ({
  page,
  context,
  lr,
}) => {
  const project = await lr.createProject('demo');
  const task = await lr.createTask(project.id, 'Write a report');
  const attempt = await lr.startAttempt(project, task.id);
  await lr.waitForIdle(project.id, task.id);

  // The agent links the report in its reply; a follow-up prompt is rendered
  // the same way.
  await lr.followUp(attempt.id, 'Read [the report](docs/report.md) please');
  await lr.waitForIdle(project.id, task.id);

  // Written once the agent is done: the QA mock deletes and edits `.md`
  // files at random when it finds enough of them.
  const { container_ref } = await lr.workspace(attempt.id);
  const docs = path.join(container_ref, 'demo', 'docs');
  mkdirSync(docs, { recursive: true });
  writeFileSync(path.join(docs, 'report.md'), REPORT);
  writeFileSync(path.join(docs, 'page.html'), PAGE);

  await page.goto(
    `${lr.url}/local-projects/${project.id}/tasks/${task.id}/attempts/${attempt.id}`
  );
  const [report] = await Promise.all([
    context.waitForEvent('page'),
    page.getByRole('link', { name: 'the report' }).first().click(),
  ]);
  await expect(
    report.getByRole('heading', { name: 'Agent report' })
  ).toBeVisible();
  await expect(report.getByRole('cell', { name: 'lint' })).toBeVisible();
  expect(new URL(report.url()).pathname).toBe(
    `/api/task-attempts/${attempt.id}/files/demo/docs/report.md`
  );

  // A relative link in the report leads to the HTML page next to it. Its
  // script runs, but its request to the API is refused.
  await report.getByRole('link', { name: 'the page' }).click();
  await expect(report.locator('#ran')).toHaveText('yes');
  await expect(report.locator('#api')).not.toHaveText('pending');
  await expect(report.locator('#api')).not.toContainText('200');

  // Quick-open, from the attempt's actions menu, finds the same file by name.
  await page
    .getByRole('button', { name: 'Actions', exact: true })
    .last()
    .click();
  await page.getByRole('menuitem', { name: 'Open file' }).click();
  await page
    .getByRole('textbox', { name: 'Search files in this attempt' })
    .fill('report');
  const [opened] = await Promise.all([
    context.waitForEvent('page'),
    page.getByRole('link', { name: 'demo/docs/report.md' }).click(),
  ]);
  await expect(
    opened.getByRole('heading', { name: 'Agent report' })
  ).toBeVisible();
});
