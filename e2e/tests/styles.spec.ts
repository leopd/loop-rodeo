import { test, expect } from '../support/fixtures';

// How the classic UI's stylesheet is put together on Tailwind 4 (see the
// header of frontend/src/styles/legacy/index.css). Each of these was a
// visible regression while migrating from Tailwind 3.
test('classic UI styles keep their Tailwind 3 behaviour', async ({
  page,
  lr,
}) => {
  await page.goto(`${lr.url}/settings/general`);
  await expect(page.getByText('Theme').first()).toBeVisible();

  const facts = await page.evaluate(() => {
    const rules: CSSRule[] = [];
    const walk = (list: CSSRuleList) => {
      for (const r of Array.from(list)) {
        rules.push(r);
        if ('cssRules' in r) walk((r as CSSGroupingRule).cssRules);
      }
    };
    for (const sheet of Array.from(document.styleSheets)) {
      try {
        walk(sheet.cssRules);
      } catch {
        // cross-origin (fonts)
      }
    }
    const utility = rules.find(
      (r) =>
        r instanceof CSSStyleRule && r.selectorText === '.legacy-design .p-4'
    );
    const preflights = rules.filter(
      (r) =>
        r instanceof CSSStyleRule &&
        r.style.getPropertyValue('box-sizing') === 'border-box' &&
        r.selectorText.startsWith('*')
    ).length;
    // A field under an inline <label> in a space-y-2 stack.
    const stack = Array.from(document.querySelectorAll('.space-y-2')).find(
      (el) => el.firstElementChild?.tagName === 'LABEL'
    );
    const field = stack?.children[1];
    return {
      utilityFound: !!utility,
      utilityLayered: !!utility?.parentRule,
      preflights,
      fieldMarginTop: field ? getComputedStyle(field).marginTop : null,
      htmlFont: getComputedStyle(document.documentElement).fontFamily,
      rootPrimary: getComputedStyle(document.documentElement)
        .getPropertyValue('--color-primary')
        .trim(),
    };
  });

  // Scoped like Tailwind 3's `important: '.legacy-design'`, and not in a
  // cascade layer, so unlayered CSS (diff viewer, CodeMirror) can't beat it.
  expect(facts.utilityFound).toBe(true);
  expect(facts.utilityLayered).toBe(false);
  // One preflight: a second, later copy undoes space-* and divide-*.
  expect(facts.preflights).toBe(1);
  // space-y-* puts the gap on the field, as in Tailwind 3; Tailwind 4's own
  // margin-bottom on the inline label would do nothing.
  expect(facts.fieldMarginTop).toBe('8px');
  // Tailwind 3's sans stack, not Tailwind 4's.
  expect(facts.htmlFont).toMatch(/^ui-sans-serif/);
  // Theme values are inlined; the Workspaces theme can't leak in via :root.
  expect(facts.rootPrimary).toBe('');
});
