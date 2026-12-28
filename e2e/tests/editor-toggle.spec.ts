import { test, expect } from '../support/fixtures';

// "Use an editor" in Settings → General turns every open-in-editor button
// off. Checked end to end: the setting saves, survives a reload, and the
// project navbar loses its IDE button.
test('turning off "Use an editor" hides the IDE button', async ({
  page,
  lr,
}, testInfo) => {
  const project = await lr.createProject('editor-toggle');
  const ideButton = page.getByRole('button', { name: /^Open in / });

  await page.goto(`${lr.url}/local-projects/${project.id}/tasks`);
  await expect(ideButton).toBeVisible();

  await page.goto(`${lr.url}/settings/general`);
  const useEditor = page.getByRole('checkbox', { name: 'Use an editor' });
  await expect(useEditor).toBeChecked();
  await expect(page.getByText('Editor Type')).toBeVisible();

  await useEditor.click();
  await expect(page.getByText('Editor Type')).toBeHidden();
  await page.getByRole('button', { name: 'Save Settings' }).click();
  await expect(
    page.getByRole('button', { name: 'Save Settings' })
  ).toBeDisabled();

  await page.reload();
  await expect(useEditor).not.toBeChecked();
  await page
    .getByText('Use an editor')
    .screenshot({ path: testInfo.outputPath('use-editor-off.png') });
  await page.screenshot({
    path: testInfo.outputPath('settings-general.png'),
    fullPage: true,
  });

  await page.goto(`${lr.url}/local-projects/${project.id}/tasks`);
  await expect(
    page.getByRole('button', { name: 'Create new task' })
  ).toBeVisible();
  await expect(ideButton).toHaveCount(0);
});
