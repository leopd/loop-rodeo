import { test, expect } from '../support/fixtures';
import type { Page } from '@playwright/test';

const column = (page: Page, status: string) =>
  page.locator(`[data-column-id="${status}"]`);

test('create and start a task, watch the agent finish, follow up', async ({
  page,
  vk,
}) => {
  const project = await vk.createProject('demo');
  await page.goto(`${vk.url}/local-projects/${project.id}/tasks`);
  await expect(
    page.getByText('No tasks found for this project.')
  ).toBeVisible();

  await page.getByRole('button', { name: 'Create new task' }).click();
  await page.getByPlaceholder('Task title...').fill('Add a health check');
  await expect(page.getByRole('switch', { name: 'Start' })).toBeChecked();
  await page.getByRole('button', { name: /^(Create|Start)$/ }).click();
  await expect(page.getByPlaceholder('Task title...')).toBeHidden();

  // The agent (the QA mock) runs and finishes; its reply is in the panel and
  // the card has moved to In Review.
  await expect(
    page.getByText('Original prompt: Add a health check')
  ).toBeVisible();
  await expect(page.getByText('Summary & Actions')).toBeVisible();
  await expect(
    column(page, 'inreview').getByText('Add a health check')
  ).toBeVisible();
  await expect(
    column(page, 'todo').getByText('Add a health check')
  ).toHaveCount(0);

  // Follow up from the composer; the reply streams into the same conversation.
  await page.locator('[contenteditable="true"]').last().click();
  await page.keyboard.type('Now add tests');
  await page.getByRole('button', { name: 'Send', exact: true }).click();
  await expect(page.getByText('Original prompt: Now add tests')).toBeVisible();
  await expect(
    page.getByText('Original prompt: Add a health check')
  ).toBeVisible();
});

test('a task created elsewhere appears on an open board without a reload', async ({
  page,
  vk,
}) => {
  const project = await vk.createProject('demo');
  await page.goto(`${vk.url}/local-projects/${project.id}/tasks`);
  await expect(
    page.getByText('No tasks found for this project.')
  ).toBeVisible();

  const task = await vk.createTask(project.id, 'Made by the API');
  await expect(column(page, 'todo').getByText('Made by the API')).toBeVisible();

  // An agent run started elsewhere moves the card across.
  await vk.startAttempt(project, task.id);
  await vk.waitForIdle(project.id, task.id);
  await expect(
    column(page, 'inreview').getByText('Made by the API')
  ).toBeVisible();
});

test('a new task opens even when the board hears about it late', async ({
  page,
  vk,
}) => {
  // The create request and the board's task stream are separate connections.
  // Hold the stream back so the reply to "create" wins the race, as it can on
  // a busy machine or a slow link.
  await page.routeWebSocket(/\/api\/tasks\/stream\/ws/, (ws) => {
    const server = ws.connectToServer();
    server.onMessage((message) => {
      setTimeout(() => ws.send(message), 1500);
    });
  });

  const project = await vk.createProject('demo');
  await page.goto(`${vk.url}/local-projects/${project.id}/tasks`);
  await page.getByRole('button', { name: 'Create new task' }).click();
  await page.getByPlaceholder('Task title...').fill('Late to the board');
  await page.getByRole('switch', { name: 'Start' }).click(); // create only
  await page.getByRole('button', { name: /^Create$/ }).click();

  await expect(page.getByText('No attempts yet')).toBeVisible();
  await expect(page).toHaveURL(/\/tasks\/[0-9a-f-]{36}$/);
});

test('a link to a task that no longer exists lands on the board', async ({
  page,
  vk,
}) => {
  const project = await vk.createProject('demo');
  await vk.createTask(project.id, 'Still here');

  await page.goto(
    `${vk.url}/local-projects/${project.id}/tasks/00000000-0000-4000-8000-000000000000`
  );

  await expect(page).toHaveURL(
    new RegExp(`/local-projects/${project.id}/tasks$`)
  );
  await expect(page.getByText('Still here')).toBeVisible();
});
