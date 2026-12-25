/**
 * The classic UI on a phone-sized touch screen (Chromium emulating one; not
 * Safari, so the iOS keyboard behaviour in docs/design/phone-layout.md still
 * needs a real device).
 */
import { test, expect } from '../support/fixtures';
import type { Page } from '@playwright/test';

async function noHorizontalOverflow(page: Page) {
  const { scroll, width } = await page.evaluate(() => ({
    scroll: document.documentElement.scrollWidth,
    width: window.innerWidth,
  }));
  expect(scroll, 'page scrolls sideways').toBeLessThanOrEqual(width);
}

test('board, task, follow-up and back, one screen at a time', async ({
  page,
  vk,
}) => {
  const project = await vk.createProject('demo');
  const reviewed = await vk.createTask(project.id, 'Reviewed task');
  await vk.createTask(project.id, 'Waiting task');
  await vk.startAttempt(project, reviewed.id);
  await vk.waitForIdle(project.id, reviewed.id);

  await page.goto(`${vk.url}/local-projects/${project.id}/tasks`);

  // One column at a time, as tabs with counts.
  const tabs = page.getByRole('tablist', { name: 'Task status' });
  await expect(tabs.getByRole('tab', { name: 'To Do 1' })).toBeVisible();
  await expect(tabs.getByRole('tab', { name: 'In Review 1' })).toBeVisible();
  await noHorizontalOverflow(page);

  await tabs.getByRole('tab', { name: 'To Do 1' }).tap();
  await expect(
    page.getByRole('tabpanel').getByText('Waiting task')
  ).toBeVisible();
  await expect(
    page.getByRole('tabpanel').getByText('Reviewed task')
  ).toHaveCount(0);

  await tabs.getByRole('tab', { name: 'In Review 1' }).tap();
  await page.getByRole('tabpanel').getByText('Reviewed task').tap();

  // The task takes the whole screen: the board is gone, the conversation and
  // the composer are on it.
  await expect(page.getByRole('tablist', { name: 'Task status' })).toBeHidden();
  await expect(page.getByText('Original prompt: Reviewed task')).toBeVisible();
  const composer = page.getByRole('textbox', { name: 'Markdown editor' });
  await expect(composer).toBeInViewport();
  await noHorizontalOverflow(page);

  await composer.tap();
  await page.keyboard.type('Make it faster');
  const send = page.getByRole('button', { name: 'Send', exact: true });
  await expect(send).toBeEnabled();
  await send.tap();
  await expect(page.getByText('Original prompt: Make it faster')).toBeVisible();

  await page.getByRole('button', { name: 'Back to board' }).tap();
  await expect(page).toHaveURL(
    new RegExp(`/local-projects/${project.id}/tasks$`)
  );
  await expect(
    page.getByRole('tablist', { name: 'Task status' })
  ).toBeVisible();
});

test('creating a task from the phone', async ({ page, vk }) => {
  const project = await vk.createProject('demo');
  await page.goto(`${vk.url}/local-projects/${project.id}/tasks`);

  await page.getByRole('button', { name: 'Create new task' }).tap();
  const title = page.getByPlaceholder('Task title...');
  await expect(title).toBeInViewport();
  await title.fill('From my phone');
  await page.getByRole('switch', { name: 'Start' }).tap(); // create only
  await page.getByRole('button', { name: /^Create$/ }).tap();

  // The new task opens, with no attempt yet.
  await expect(title).toBeHidden();
  await expect(page.getByText('No attempts yet')).toBeVisible();
  await noHorizontalOverflow(page);

  await page.getByRole('button', { name: 'Back to board' }).tap();
  await expect(page.getByRole('tab', { name: 'To Do 1' })).toBeVisible();
  await expect(
    page.getByRole('tabpanel').getByText('From my phone')
  ).toBeVisible();
});
