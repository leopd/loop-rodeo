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

test.describe('while the agent is running', () => {
  // Slow enough for a person to queue something behind the first run.
  test.use({ vkEnv: { VK_QA_MOCK_LINE_DELAY_SECS: '1' } });

  test('queueing a message: labelled, cancellable, sent when the run ends', async ({
    page,
    vk,
  }) => {
    const project = await vk.createProject('demo');
    const task = await vk.createTask(project.id, 'First thing');
    const attempt = await vk.startAttempt(project, task.id);
    await page.goto(
      `${vk.url}/local-projects/${project.id}/tasks/${task.id}/attempts/${attempt.id}`
    );

    const composer = page.getByRole('textbox', { name: 'Markdown editor' });
    await composer.tap();
    await page.keyboard.type('Second thing');

    // The button says what it does, in words.
    const queue = page.getByRole('button', { name: 'Queue', exact: true });
    await expect(queue).toHaveText('Queue');
    await queue.tap();

    // The notice explains what happens next and carries its own cancel.
    await expect(page.getByText(/Message queued/)).toBeVisible();
    const cancel = page.getByRole('button', { name: 'Cancel Queue' });
    await expect(cancel).toHaveText('Cancel Queue');
    await expect(queue).toHaveCount(0);
    await noHorizontalOverflow(page);

    // Taking it back leaves the text in the editor, ready to queue again.
    await cancel.tap();
    await expect(page.getByText(/Message queued/)).toHaveCount(0);
    await expect(composer).toHaveText('Second thing');
    await queue.tap();
    await expect(page.getByText(/Message queued/)).toBeVisible();

    // When the first run finishes the queued message goes out by itself and
    // the editor empties.
    await expect(page.getByText('Original prompt: Second thing')).toBeVisible({
      timeout: 40_000,
    });
    await expect(page.getByText(/Message queued/)).toHaveCount(0);
    await expect(composer).toHaveText('');
  });
});

test('the task title in the diffs view leads to the task, not a blank page', async ({
  page,
  vk,
}) => {
  const project = await vk.createProject('demo');
  const task = await vk.createTask(project.id, 'Look at me');
  const attempt = await vk.startAttempt(project, task.id);
  await vk.waitForIdle(project.id, task.id);

  await page.goto(
    `${vk.url}/local-projects/${project.id}/tasks/${task.id}/attempts/${attempt.id}?view=diffs`
  );
  await expect(page.getByText('1 file changed')).toBeVisible();

  await page.getByRole('button', { name: /^Look at me/ }).tap();

  await expect(page.getByText(/Attempts \(1\)/i)).toBeVisible();
});
