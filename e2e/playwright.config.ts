import { defineConfig, devices } from '@playwright/test';

/**
 * Browser tests against a real, sandboxed server (one per test; see
 * support/server.ts). Run them with `pnpm run test:e2e` from the repo root,
 * which builds the qa-mode server and the frontend first.
 */
export default defineConfig({
  testDir: './tests',
  globalSetup: './support/globalSetup.ts',
  timeout: 60_000,
  expect: { timeout: 10_000 },
  fullyParallel: true,
  workers: process.env.CI ? 2 : 4,
  // One retry in CI, so a flake doesn't block a merge, but it is still
  // reported as "flaky" in the summary rather than hidden.
  retries: process.env.CI ? 1 : 0,
  forbidOnly: !!process.env.CI,
  reporter: process.env.CI
    ? [['list'], ['html', { open: 'never' }]]
    : [['list']],
  use: {
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
    video: 'retain-on-failure',
  },
  projects: [
    {
      name: 'desktop',
      use: {
        ...devices['Desktop Chrome'],
        viewport: { width: 1440, height: 900 },
      },
      testIgnore: /phone\.spec\.ts/,
    },
    {
      name: 'phone',
      // Chromium with an iPhone-sized touch viewport: what the classic UI's
      // phone layout keys off (see docs/design/phone-layout.md). Not Safari.
      use: {
        ...devices['Desktop Chrome'],
        viewport: { width: 390, height: 844 },
        isMobile: true,
        hasTouch: true,
        deviceScaleFactor: 3,
      },
      testMatch: /phone\.spec\.ts/,
    },
  ],
});
