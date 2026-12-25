/**
 * Before/after screenshots of the classic UI, for checking a styling change
 * (the Tailwind 4 migration) by eye.
 *
 * Each test builds its data once in a sandboxed server, then shoots every
 * scene once per frontend build: page.route serves the build's static files
 * and lets /api through to the same server, so two shots of a scene differ
 * only by the frontend. The clock is frozen, but the app measures its offset
 * from the server's on each load, so a relative time ("just now", "1m ago")
 * can still tick over between two shots.
 *
 *   VISUAL_BUILDS=before=/path/to/dist,after=/path/to/dist
 *   VISUAL_OUT=/path/to/output     (default: e2e/visual-out)
 *
 * Then `node visual/report.mjs <VISUAL_OUT>` writes index.html with each
 * scene side by side and a diff image. `pnpm run test:visual` does both.
 */
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import type { Page, TestInfo } from '@playwright/test';
import { test, expect } from '../support/fixtures';
import { REPO_ROOT, type Project, type VkServer } from '../support/server';

const builds: { name: string; dir: string }[] = (
  process.env.VISUAL_BUILDS ??
  `current=${path.join(REPO_ROOT, 'frontend/dist')}`
)
  .split(',')
  .map((spec) => {
    const [name, dir] = spec.split('=');
    return { name, dir: path.resolve(dir) };
  });
const OUT = path.resolve(
  process.env.VISUAL_OUT ?? path.join(REPO_ROOT, 'e2e/visual-out')
);

const TYPES: Record<string, string> = {
  '.html': 'text/html',
  '.js': 'text/javascript',
  '.css': 'text/css',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.ico': 'image/x-icon',
  '.json': 'application/json',
  '.woff2': 'font/woff2',
  '.wasm': 'application/wasm',
};

/** Serves `current.dir` for every same-origin request outside /api. */
async function serveBuild(page: Page, vk: VkServer) {
  const current = { dir: builds[0].dir };
  await page.route(
    (url) => url.origin === vk.url && !url.pathname.startsWith('/api'),
    async (route) => {
      const { pathname } = new URL(route.request().url());
      let file = path.join(current.dir, decodeURIComponent(pathname));
      if (
        !file.startsWith(current.dir) ||
        !existsSync(file) ||
        pathname === '/'
      )
        file = path.join(current.dir, 'index.html');
      else if (!path.extname(file)) file = path.join(current.dir, 'index.html');
      await route.fulfill({
        body: readFileSync(file),
        contentType: TYPES[path.extname(file)] ?? 'application/octet-stream',
      });
    }
  );
  return current;
}

interface Shooter {
  (name: string, go: () => Promise<void>): Promise<void>;
}

async function shooter(
  page: Page,
  vk: VkServer,
  testInfo: TestInfo
): Promise<Shooter> {
  const current = await serveBuild(page, vk);
  await page.clock.setFixedTime(Date.now() + 60_000);
  const dir = path.join(OUT, testInfo.project.name);
  mkdirSync(dir, { recursive: true });
  return async (name, go) => {
    for (const build of builds) {
      current.dir = build.dir;
      await go();
      await page.evaluate(() => document.fonts.ready);
      // Let popovers, lazy chunks and layout effects settle.
      await page.waitForTimeout(700);
      await page.screenshot({
        path: path.join(dir, `${name}.${build.name}.png`),
        animations: 'disabled',
        caret: 'hide',
      });
      if (process.env.VISUAL_STYLES) {
        // Every element's computed style, in DOM order, for working out
        // which element and property a pixel difference comes from.
        const styles = await page.evaluate(() =>
          Array.from(document.querySelectorAll('body *')).map((el) => {
            const cs = getComputedStyle(el);
            const props: Record<string, string> = {};
            for (let i = 0; i < cs.length; i++) {
              const k = cs[i];
              if (!k.startsWith('--')) props[k] = cs.getPropertyValue(k);
            }
            const cls = el.getAttribute('class') ?? '';
            return { tag: el.tagName, cls, props };
          })
        );
        writeFileSync(
          path.join(dir, `${name}.${build.name}.styles.json`),
          JSON.stringify(styles)
        );
      }
    }
    writeFileSync(
      path.join(dir, `${name}.json`),
      JSON.stringify({
        project: testInfo.project.name,
        name,
        builds: builds.map((b) => b.name),
      })
    );
  };
}

async function setTheme(vk: VkServer, theme: 'LIGHT' | 'DARK') {
  const info = await vk.api<{ config: Record<string, unknown> }>(
    'GET',
    '/info'
  );
  await vk.api('PUT', '/config', { ...info.config, theme });
}

const NOTES = Array.from(
  { length: 30 },
  (_, i) => `line ${i + 1}: the quick brown fox jumps over the lazy dog`
).join('\n');

/** A project with tasks in every column and a finished attempt with a diff. */
async function seed(vk: VkServer) {
  const project = await vk.createProject('demo', {
    README: 'hello\n',
    notes: NOTES + '\n',
  });
  const todo = await vk.createTask(project.id, 'Waiting task');
  await vk.api('PUT', `/tasks/${todo.id}`, {
    title: 'Waiting task',
    description:
      'Add a health check endpoint that reports the database status and the uptime.',
    status: null,
    parent_workspace_id: null,
    image_ids: null,
  });
  await vk.createTask(project.id, 'Another thing to do');
  const done = await vk.createTask(project.id, 'Finished task');
  await vk.api('PUT', `/tasks/${done.id}`, {
    title: null,
    description: null,
    status: 'done',
    parent_workspace_id: null,
    image_ids: null,
  });
  const reviewed = await vk.createTask(project.id, 'Reviewed task');
  const attempt = await vk.startAttempt(project, reviewed.id);
  await vk.waitForIdle(project.id, reviewed.id);
  await vk.api('PUT', `/tasks/${reviewed.id}/status-summary`, {
    status_summary: 'Done, **tests pass**; waiting for review.',
  });
  // A diff with additions, deletions and an edit, beyond the mock's new file.
  const ws = await vk.workspace(attempt.id);
  const checkout = path.join(ws.container_ref, 'demo');
  const edited = NOTES.split('\n');
  edited.splice(3, 2);
  edited[10] = 'line 13: the quick brown fox naps beside the lazy dog';
  edited.push('a new line at the end');
  writeFileSync(path.join(checkout, 'notes'), edited.join('\n') + '\n');
  vk.git(checkout, 'commit', '-qam', 'edit notes');
  return { project, todo, reviewed, attempt };
}

function taskUrl(
  vk: VkServer,
  project: Project,
  taskId: string,
  attemptId: string
) {
  return `${vk.url}/local-projects/${project.id}/tasks/${taskId}/attempts/${attemptId}`;
}

test('desktop', async ({ page, vk }, testInfo) => {
  test.skip(testInfo.project.name !== 'desktop');
  const { project, reviewed, attempt } = await seed(vk);
  const shoot = await shooter(page, vk, testInfo);
  const board = `${vk.url}/local-projects/${project.id}/tasks`;
  const attemptUrl = taskUrl(vk, project, reviewed.id, attempt.id);

  const openBoard = async () => {
    await page.goto(board);
    await expect(page.getByText('Waiting task')).toBeVisible();
  };
  const openAttempt = async (query = '') => {
    await page.goto(attemptUrl + query);
    await expect(
      page.getByText('Original prompt: Reviewed task')
    ).toBeVisible();
  };

  for (const theme of ['LIGHT', 'DARK'] as const) {
    await setTheme(vk, theme);
    const t = theme.toLowerCase();

    await shoot(`${t}-projects`, async () => {
      await page.goto(`${vk.url}/local-projects`);
      await expect(page.getByText('demo').first()).toBeVisible();
    });
    await shoot(`${t}-board`, openBoard);
    await shoot(`${t}-board-card-hover`, async () => {
      await openBoard();
      await page.getByText('Waiting task').hover();
    });
    await shoot(`${t}-attempt`, () => openAttempt());
    await shoot(`${t}-attempt-diffs`, async () => {
      await openAttempt('?view=diffs');
      await expect(page.getByText('notes').first()).toBeVisible();
    });
    await shoot(`${t}-attempt-actions-menu`, async () => {
      await openAttempt();
      await page
        .getByRole('button', { name: 'Actions', exact: true })
        .last()
        .click();
      await expect(page.getByRole('menu')).toBeVisible();
    });
    await shoot(`${t}-dialog-create-task`, async () => {
      await openBoard();
      await page.getByRole('button', { name: 'Create new task' }).click();
      await expect(page.getByPlaceholder('Task title...')).toBeVisible();
      await page.getByPlaceholder('Task title...').fill('A new task');
    });
    await shoot(`${t}-dialog-branch-picker`, async () => {
      await openBoard();
      await page.getByRole('button', { name: 'Create new task' }).click();
      await page.getByRole('button', { name: /main/ }).click();
      await page.getByPlaceholder('Search branches...').click();
      // Highlight a branch other than the selected one.
      await page.keyboard.press('ArrowDown');
      await page.keyboard.press('ArrowDown');
    });
    for (const [name, item] of [
      ['view-processes', 'View processes'],
      ['related-tasks', 'View related tasks'],
    ]) {
      await shoot(`${t}-dialog-${name}`, async () => {
        await openAttempt();
        await page
          .getByRole('button', { name: 'Actions', exact: true })
          .last()
          .click();
        await page.getByRole('menuitem', { name: item }).click();
        await expect(page.getByRole('menu')).toBeHidden();
      });
    }
    await shoot(`${t}-dialog-git-actions`, async () => {
      await openAttempt();
      await page.getByRole('button', { name: 'Git Actions' }).click();
      await expect(
        page.getByRole('heading', { name: 'Git Actions' })
      ).toBeVisible();
    });
    await shoot(`${t}-dialog-delete-task`, async () => {
      await openAttempt();
      await page
        .getByRole('button', { name: 'Actions', exact: true })
        .last()
        .click();
      await page.getByRole('menuitem', { name: 'Delete' }).click();
      await expect(
        page.getByText('Are you sure you want to delete')
      ).toBeVisible();
    });
    for (const section of ['general', 'projects', 'repos', 'agents', 'mcp']) {
      await shoot(`${t}-settings-${section}`, async () => {
        await page.goto(`${vk.url}/settings/${section}`);
        await expect(page.getByRole('navigation')).toBeVisible();
        await page.waitForLoadState('load');
      });
    }
  }
});

test('phone', async ({ page, vk }, testInfo) => {
  test.skip(testInfo.project.name !== 'phone');
  const { project, reviewed, attempt } = await seed(vk);
  const shoot = await shooter(page, vk, testInfo);
  const board = `${vk.url}/local-projects/${project.id}/tasks`;
  const tabs = () => page.getByRole('tablist', { name: 'Task status' });
  const openAttempt = async () => {
    await page.goto(taskUrl(vk, project, reviewed.id, attempt.id));
    await expect(
      page.getByText('Original prompt: Reviewed task')
    ).toBeVisible();
  };

  for (const theme of ['LIGHT', 'DARK'] as const) {
    await setTheme(vk, theme);
    const t = theme.toLowerCase();

    await shoot(`${t}-projects`, async () => {
      await page.goto(`${vk.url}/local-projects`);
      await expect(page.getByText('demo').first()).toBeVisible();
    });
    await shoot(`${t}-board-todo`, async () => {
      await page.goto(board);
      await tabs().getByRole('tab', { name: 'To Do 2' }).tap();
      await expect(
        page.getByRole('tabpanel').getByText('Waiting task')
      ).toBeVisible();
    });
    await shoot(`${t}-board-in-review-after-tap`, async () => {
      await page.goto(board);
      await tabs().getByRole('tab', { name: 'In Review 1' }).tap();
      await expect(
        page.getByRole('tabpanel').getByText('Reviewed task')
      ).toBeVisible();
    });
    await shoot(`${t}-task`, openAttempt);
    await shoot(`${t}-follow-up`, async () => {
      await openAttempt();
      await page.getByRole('textbox', { name: 'Markdown editor' }).tap();
      // The draft is saved on the server, so the previous shot's text is back.
      await page.keyboard.press('ControlOrMeta+A');
      await page.keyboard.type('Make it faster');
    });
    await shoot(`${t}-task-diffs`, async () => {
      await page.goto(
        taskUrl(vk, project, reviewed.id, attempt.id) + '?view=diffs'
      );
      await expect(page.getByText('notes').first()).toBeVisible();
    });
    await shoot(`${t}-create-task`, async () => {
      await page.goto(board);
      await page.getByRole('button', { name: 'Create new task' }).tap();
      await expect(page.getByPlaceholder('Task title...')).toBeVisible();
    });
    await shoot(`${t}-actions-menu`, async () => {
      await openAttempt();
      await page
        .getByRole('button', { name: 'Actions', exact: true })
        .last()
        .tap();
      await expect(page.getByRole('menu')).toBeVisible();
    });
    for (const section of ['general', 'agents']) {
      await shoot(`${t}-settings-${section}`, async () => {
        await page.goto(`${vk.url}/settings/${section}`);
        await page.waitForLoadState('load');
      });
    }
  }
});
