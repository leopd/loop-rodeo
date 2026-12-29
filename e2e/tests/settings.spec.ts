import { test, expect } from '../support/fixtures';

// The settings sidebar links are relative to the /settings route. Checks they
// keep resolving to /settings/<section> from any section, not to
// /settings/<current>/<section> (react-router 7 changed how relative links
// resolve inside splat routes).
test('the settings sidebar moves between sections', async ({ page, lr }) => {
  await page.goto(`${lr.url}/settings`);
  await expect(page).toHaveURL(/\/settings\/general$/);

  const nav = page.getByRole('navigation');
  for (const [name, path, heading] of [
    ['Agents', 'agents', 'Coding Agent Configurations'],
    ['MCP Servers', 'mcp', 'MCP Server Configuration'],
    ['General', 'general', 'Configure git branch naming preferences'],
  ]) {
    await nav.getByRole('link', { name: new RegExp(`^${name}`) }).click();
    await expect(page).toHaveURL(new RegExp(`/settings/${path}$`));
    await expect(page.getByText(heading).first()).toBeVisible();
  }
});
