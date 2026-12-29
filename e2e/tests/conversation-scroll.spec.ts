/**
 * Scroll behaviour of the conversation, which jsdom can't measure. Clicks go
 * through page.mouse at coordinates: locator.click() scrolls its target into
 * view first, which would itself look like the app jumping.
 */
import { test, expect } from '../support/fixtures';
import type { Locator, Page } from '@playwright/test';
import type { Project, LrServer } from '../support/server';

async function longConversation(lr: LrServer, project: Project, TURNS: number) {
  const task = await lr.createTask(project.id, 'Turn 1');
  const attempt = await lr.startAttempt(project, task.id);
  await lr.waitForIdle(project.id, task.id);
  for (let i = 2; i <= TURNS; i++) {
    await lr.followUp(attempt.id, `Turn ${i}`);
    await lr.waitForIdle(project.id, task.id);
  }
  return { task, attempt };
}

const scroller = (page: Page) =>
  page.locator('[data-virtuoso-scroller]').first();

async function metrics(el: Locator) {
  return el.evaluate((e) => ({
    top: e.scrollTop,
    height: e.scrollHeight,
    client: e.clientHeight,
  }));
}

async function distanceFromBottom(el: Locator) {
  const m = await metrics(el);
  return m.height - m.top - m.client;
}

/** Let streaming, measuring and any scroll correction settle. */
async function settle(page: Page) {
  await page.waitForTimeout(600);
}

/** Scroll to the end, repeating until row measurement stops moving it. */
async function scrollToEnd(page: Page, list: Locator) {
  for (let i = 0; i < 10; i++) {
    await list.evaluate((e) => (e.scrollTop = e.scrollHeight));
    await page.waitForTimeout(150);
    if ((await distanceFromBottom(list)) < 2) return;
  }
}

async function openExpanded(page: Page, lr: LrServer, TURNS = 8) {
  const project = await lr.createProject('scroll');
  const { task, attempt } = await longConversation(lr, project, TURNS);
  await page.goto(
    `${lr.url}/local-projects/${project.id}/tasks/${task.id}/attempts/${attempt.id}`
  );
  await expect(page.getByText(`Original prompt: Turn ${TURNS}`)).toBeVisible();
  await page.getByRole('button', { name: 'Expand all responses' }).click();
  await settle(page);
  const list = scroller(page);
  const m = await metrics(list);
  expect(m.height, 'conversation too short to scroll').toBeGreaterThan(
    m.client * 2
  );
  return { project, task, attempt, list };
}

test.describe('with a slowly streaming agent', () => {
  // Each reply line arrives 0.3s apart, so the reply grows while we watch
  // instead of landing in one burst.
  test.use({ lrEnv: { VK_QA_MOCK_LINE_DELAY_SECS: '0.3' } });
  test.setTimeout(120_000);

  test('stays pinned to the bottom as new output streams in', async ({
    page,
    lr,
  }) => {
    const { attempt, list } = await openExpanded(page, lr, 4);
    await scrollToEnd(page, list);
    expect(await distanceFromBottom(list)).toBeLessThan(5);

    await lr.followUp(attempt.id, 'One more turn');
    // Sample while the reply streams in. Following is animated ('smooth')
    // and a row that grows in place doesn't re-trigger it, so the view may
    // briefly trail the end; it must never fall far behind, and must end up
    // at the bottom once the reply is done.
    const heights = new Set<number>();
    let worstLag = 0;
    let client = 0;
    for (let i = 0; i < 12; i++) {
      await page.waitForTimeout(250);
      const m = await metrics(list);
      heights.add(m.height);
      client = m.client;
      worstLag = Math.max(worstLag, m.height - m.top - m.client);
    }
    expect(heights.size, 'the reply never grew the list').toBeGreaterThan(1);
    expect(worstLag).toBeLessThan(client / 2);
    await expect(
      page.getByText('Original prompt: One more turn')
    ).toBeVisible();
    await settle(page);
    expect(await distanceFromBottom(list)).toBeLessThan(5);
  });
});

test('does not move what you are reading when output arrives below', async ({
  page,
  lr,
}) => {
  const { project, task, attempt, list } = await openExpanded(page, lr);
  // Read somewhere in the middle.
  await list.evaluate((e) => (e.scrollTop = e.scrollHeight / 3));
  await settle(page);
  const anchor = page.getByText('Original prompt: Turn 3');
  await expect(anchor).toBeInViewport();
  const before = (await anchor.boundingBox())!.y;
  const topBefore = (await metrics(list)).top;

  await lr.followUp(attempt.id, 'Arrives below');
  await lr.waitForIdle(project.id, task.id);
  await settle(page);

  expect(Math.abs((await anchor.boundingBox())!.y - before)).toBeLessThan(3);
  expect(Math.abs((await metrics(list)).top - topBefore)).toBeLessThan(3);
});

// Guards the outcome, not one mechanism: the list keeps a toggled row in
// place by swapping rows in place, re-anchoring on content, and a final
// hold-item check, and disabling any one of them alone still passes.
test('collapsing a turn keeps its header where it was', async ({
  page,
  lr,
}) => {
  const { list } = await openExpanded(page, lr);
  await list.evaluate((e) => (e.scrollTop = e.scrollHeight / 3));
  await settle(page);

  // The first turn toggle fully on screen.
  const listBox = (await list.boundingBox())!;
  const toggles = page.locator(
    '[data-virtuoso-scroller] button[aria-expanded="true"]'
  );
  let target: Locator | null = null;
  for (let i = 0; i < (await toggles.count()); i++) {
    const box = await toggles.nth(i).boundingBox();
    if (
      box &&
      box.y > listBox.y + 20 &&
      box.y < listBox.y + listBox.height - 60
    ) {
      target = toggles.nth(i);
      break;
    }
  }
  expect(target, 'no expanded turn toggle on screen').not.toBeNull();
  const before = (await target!.boundingBox())!;
  const x = before.x + before.width / 2;
  const y = before.y + before.height / 2;

  await page.mouse.click(x, y);
  await settle(page);

  // Whatever toggle is now under the pointer must be the one just collapsed,
  // in the same place.
  const under = await page.evaluate(
    ([px, py]) => {
      const el = document
        .elementFromPoint(px, py)
        ?.closest('button[aria-expanded]');
      if (!el) return null;
      return {
        expanded: el.getAttribute('aria-expanded'),
        top: el.getBoundingClientRect().top,
      };
    },
    [x, y]
  );
  expect(
    under,
    'no turn toggle under the pointer after collapsing'
  ).not.toBeNull();
  expect(under!.expanded).toBe('false');
  expect(Math.abs(under!.top - before.y)).toBeLessThan(3);
});
