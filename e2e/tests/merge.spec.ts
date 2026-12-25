import { test, expect } from '../support/fixtures';
import path from 'node:path';
import { writeFileSync } from 'node:fs';
import type { Page } from '@playwright/test';
import type { Project, VkServer } from '../support/server';

async function finishedAttempt(vk: VkServer, title: string) {
  const project = await vk.createProject('demo', { 'data.csv': 'a,b\n1,2\n' });
  const task = await vk.createTask(project.id, title);
  const attempt = await vk.startAttempt(project, task.id);
  await vk.waitForIdle(project.id, task.id);
  return { project, task, attempt };
}

async function openGitActions(
  page: Page,
  vk: VkServer,
  project: Project,
  taskId: string,
  attemptId: string
) {
  await page.goto(
    `${vk.url}/local-projects/${project.id}/tasks/${taskId}/attempts/${attemptId}`
  );
  await page.getByRole('button', { name: 'Git Actions' }).click();
  await expect(
    page.getByRole('heading', { name: 'Git Actions' })
  ).toBeVisible();
}

test('merging from the UI lands the change on main and moves the card to Done', async ({
  page,
  vk,
}) => {
  const { project, task, attempt } = await finishedAttempt(vk, 'Ship it');
  await openGitActions(page, vk, project, task.id, attempt.id);
  await expect(page.getByText('+1 commit ahead')).toBeVisible();

  await page.getByRole('button', { name: 'Merge' }).click();

  await expect(
    page.locator('[data-column-id="done"]').getByText('Ship it')
  ).toBeVisible();
  const log = vk.git(project.repoPath, 'log', '--format=%s', 'main');
  expect(log.split('\n')[0]).toMatch(/^Ship it/);
});

test('a conflicting change on main: merge is refused and main is untouched', async ({
  page,
  vk,
}) => {
  const { project, task, attempt } = await finishedAttempt(vk, 'Edit the data');
  const ws = await vk.workspace(attempt.id);
  const checkout = path.join(ws.container_ref, 'demo');
  writeFileSync(path.join(checkout, 'data.csv'), 'a,b\n1,attempt\n');
  vk.git(checkout, 'commit', '-qam', 'attempt edit');
  writeFileSync(path.join(project.repoPath, 'data.csv'), 'a,b\n1,main\n');
  vk.git(project.repoPath, 'commit', '-qam', 'main edit');
  const mainBefore = vk.git(project.repoPath, 'rev-parse', 'main');

  await openGitActions(page, vk, project, task.id, attempt.id);
  await expect(page.getByText(/1 commit behind/)).toBeVisible();
  await page.getByRole('button', { name: 'Merge' }).click();
  // Git's own explanation, not "an internal error occurred".
  await expect(
    page.getByText(/base branch 'main' is 1 commits ahead/)
  ).toBeVisible();

  await page.getByRole('button', { name: 'Rebase' }).click();
  await expect(
    page.getByRole('heading', { name: 'Rebase Task Attempt' })
  ).toBeVisible();
  await page.getByRole('button', { name: 'Rebase' }).last().click();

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
  expect(vk.git(checkout, 'status', '--porcelain')).toBe('');

  expect(vk.git(project.repoPath, 'rev-parse', 'main')).toBe(mainBefore);
  expect(vk.git(project.repoPath, 'status', '--porcelain')).toBe('');
});

test('diffs open collapsed, and a rebase says when it is done', async ({
  page,
  vk,
}) => {
  const { project, task, attempt } = await finishedAttempt(vk, 'Edit the data');
  writeFileSync(path.join(project.repoPath, 'other.csv'), 'x\n');
  vk.git(project.repoPath, 'add', '-A');
  vk.git(project.repoPath, 'commit', '-qm', 'main moved');

  await page.goto(
    `${vk.url}/local-projects/${project.id}/tasks/${task.id}/attempts/${attempt.id}?view=diffs`
  );

  // The file is listed with its counts, but its contents are not rendered
  // until it is opened.
  const file = page.getByText(/qa_created_.*\.txt/);
  await expect(file).toBeVisible();
  await expect(page.getByText('QA mode created this file')).toHaveCount(0);
  await file.click();
  await expect(page.getByText('QA mode created this file')).toBeVisible();

  await expect(page.getByText(/1 commit behind/)).toBeVisible();
  await page.getByRole('button', { name: 'Rebase', exact: true }).click();
  // The dialog's own Rebase, next to Cancel; the toolbar's is behind it.
  await page
    .getByRole('button', { name: 'Cancel' })
    .locator('..')
    .getByRole('button', { name: 'Rebase', exact: true })
    .click();

  await expect(page.getByRole('button', { name: 'Rebased!' })).toBeVisible();
  await expect(page.getByText(/1 commit behind/)).toHaveCount(0);
  // ...and the button comes back for next time.
  await expect(
    page.getByRole('button', { name: 'Rebase', exact: true })
  ).toBeEnabled();
});
