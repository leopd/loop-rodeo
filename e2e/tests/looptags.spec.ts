import { mkdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { test, expect } from '../support/fixtures';

// Looptags (docs/design/looptags.md): attach one from the card, watch the
// looptag agent it starts at the end of the main agent's turn, and open that
// agent's conversation, clearly marked as not the main agent's.
test('attach a looptag, then open the looptag agent it starts', async ({
  page,
  lr,
}) => {
  const info = await lr.api<{ config: Record<string, unknown> }>(
    'GET',
    '/info'
  );
  await lr.api('PUT', '/config', { ...info.config, looptags_enabled: true });
  const dir = path.join(lr.root, 'assets/looptags/checker');
  mkdirSync(dir, { recursive: true });
  writeFileSync(
    path.join(dir, 'LOOPTAG.md'),
    '---\ndescription: Checks the work\nturn_end: {}\n---\nCheck the work on {{task_title}}.\n'
  );

  const project = await lr.createProject('demo');
  const task = await lr.createTask(project.id, 'Add a health check');
  await page.goto(`${lr.url}/local-projects/${project.id}/tasks/${task.id}`);

  // Attach from the card, before any attempt.
  await expect(page.getByText('Looptags', { exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'Add looptag' }).click();
  await page.getByText('Checks the work').click();
  await expect(page.getByText('checker', { exact: true })).toBeVisible();

  const attempt = await lr.startAttempt(project, task.id);
  await lr.waitForIdle(project.id, task.id);
  await page.goto(
    `${lr.url}/local-projects/${project.id}/tasks/${task.id}/attempts/${attempt.id}`
  );

  const agentTab = page.getByRole('tab', { name: 'checker agent' });
  await expect(agentTab).toBeVisible({ timeout: 15_000 });
  await agentTab.click();
  await expect(page.getByText('Looptag agent: checker')).toBeVisible();
  await expect(
    page.getByText('Original prompt: Check the work on Add a health check.')
  ).toBeVisible();
  await page.screenshot({
    path: test.info().outputPath('looptag-agent.png'),
    fullPage: true,
  });

  await page.getByRole('button', { name: 'Back to main agent' }).click();
  await expect(page.getByText('Looptag agent: checker')).toBeHidden();
  await expect(
    page.getByText('Original prompt: Add a health check')
  ).toBeVisible();

  // The record shows the firing.
  await page.getByRole('button', { name: 'Record' }).click();
  await expect(
    page.getByText(
      /checker fired on turn end \(1\/10\): started a looptag agent/
    )
  ).toBeVisible();
});
