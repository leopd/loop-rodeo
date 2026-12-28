import { test, expect } from '../support/fixtures';
import path from 'node:path';
import { writeFileSync } from 'node:fs';
import type { Page } from '@playwright/test';
import type { Project, LrServer } from '../support/server';

async function finishedAttempt(lr: LrServer, title: string) {
  const project = await lr.createProject('demo', { 'data.csv': 'a,b\n1,2\n' });
  const task = await lr.createTask(project.id, title);
  const attempt = await lr.startAttempt(project, task.id);
  await lr.waitForIdle(project.id, task.id);
  return { project, task, attempt };
}

async function openGitActions(
  page: Page,
  lr: LrServer,
  project: Project,
  taskId: string,
  attemptId: string
) {
  await page.goto(
    `${lr.url}/local-projects/${project.id}/tasks/${taskId}/attempts/${attemptId}`
  );
  await page.getByRole('button', { name: 'Git Actions' }).click();
  await expect(
    page.getByRole('heading', { name: 'Git Actions' })
  ).toBeVisible();
}

test('merging from the UI lands the change on main and moves the card to Done', async ({
  page,
  lr,
}) => {
  const { project, task, attempt } = await finishedAttempt(lr, 'Ship it');
  await openGitActions(page, lr, project, task.id, attempt.id);
  const merge = page.getByRole('button', { name: 'Merge' });
  await expect(merge).toContainText('↑1');

  await merge.click();

  await expect(
    page.locator('[data-column-id="done"]').getByText('Ship it')
  ).toBeVisible();
  const log = lr.git(project.repoPath, 'log', '--format=%s', 'main');
  expect(log.split('\n')[0]).toMatch(/^Ship it/);
});

test('a conflicting change on main: merge is locked until a rebase, and main is untouched', async ({
  page,
  lr,
}) => {
  const { project, task, attempt } = await finishedAttempt(lr, 'Edit the data');
  const ws = await lr.workspace(attempt.id);
  const checkout = path.join(ws.container_ref, 'demo');
  writeFileSync(path.join(checkout, 'data.csv'), 'a,b\n1,attempt\n');
  lr.git(checkout, 'commit', '-qam', 'attempt edit');
  writeFileSync(path.join(project.repoPath, 'data.csv'), 'a,b\n1,main\n');
  lr.git(project.repoPath, 'commit', '-qam', 'main edit');
  const mainBefore = lr.git(project.repoPath, 'rev-parse', 'main');

  await openGitActions(page, lr, project, task.id, attempt.id);
  // The server would refuse this merge, so the button doesn't offer it, and
  // says why.
  const merge = page.getByRole('button', { name: 'Merge' });
  await expect(merge).toBeDisabled();
  await expect(merge).toHaveAccessibleDescription(
    'main has 1 new commit: rebase first'
  );

  const rebase = page.getByRole('button', { name: 'Rebase' });
  await expect(rebase).toContainText('↓1');
  await rebase.click();

  // The rebase stops on the conflict: the panel says so and names the file,
  // and merging is off until it is resolved or aborted.
  const status = page
    .getByRole('status')
    .filter({ hasText: 'Rebase in progress' });
  await expect(status).toBeVisible();
  await expect(status).toContainText(/Conflicted files \(1\):\s*data\.csv/);
  await expect(page.getByRole('button', { name: 'Merge' })).toBeDisabled();

  await page.getByRole('button', { name: 'Close' }).last().click();
  await status.getByRole('button', { name: 'Abort Rebase' }).click();
  await expect(status).toBeHidden();
  await page.getByRole('button', { name: 'Git Actions' }).click();
  await expect(page.getByRole('button', { name: 'Rebase' })).toBeEnabled();
  expect(lr.git(checkout, 'status', '--porcelain')).toBe('');

  expect(lr.git(project.repoPath, 'rev-parse', 'main')).toBe(mainBefore);
  expect(lr.git(project.repoPath, 'status', '--porcelain')).toBe('');
});

test('diffs open collapsed, and a rebase says when it is done', async ({
  page,
  lr,
}) => {
  const { project, task, attempt } = await finishedAttempt(lr, 'Edit the data');
  writeFileSync(path.join(project.repoPath, 'other.csv'), 'x\n');
  lr.git(project.repoPath, 'add', '-A');
  lr.git(project.repoPath, 'commit', '-qm', 'main moved');

  await page.goto(
    `${lr.url}/local-projects/${project.id}/tasks/${task.id}/attempts/${attempt.id}?view=diffs`
  );

  // The file is listed with its counts, but its contents are not rendered
  // until it is opened.
  const file = page.getByText(/qa_created_.*\.txt/);
  await expect(file).toBeVisible();
  await expect(page.getByText('QA mode created this file')).toHaveCount(0);
  await file.click();
  await expect(page.getByText('QA mode created this file')).toBeVisible();

  // The count is on the button, where the layout can't squeeze it out.
  const rebase = page.getByRole('button', { name: 'Rebase', exact: true });
  await expect(rebase).toContainText('↓1');
  await expect(rebase).toBeInViewport({ ratio: 1 });
  await rebase.click();

  await expect(page.getByRole('button', { name: 'Rebased!' })).toBeVisible();
  // ...then, now that there is nothing to rebase, it stays off and says so.
  await expect(rebase).toBeDisabled();
  await expect(rebase).not.toContainText('↓');
  await expect(rebase).toHaveAccessibleDescription('Up to date with main');
});
