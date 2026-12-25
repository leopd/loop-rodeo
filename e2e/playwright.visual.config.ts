import { defineConfig } from '@playwright/test';
import base from './playwright.config';

/**
 * Before/after screenshots of the classic UI for two frontend builds, against
 * one sandboxed server per test (see visual/screens.spec.ts). Not part of
 * `pnpm run test:e2e`; run it with `pnpm run test:visual` from the repo root.
 */
export default defineConfig({
  ...base,
  testDir: './visual',
  // Each scene is shot once per build; give the slower scenes room.
  timeout: 180_000,
  retries: 0,
  reporter: [['list']],
  projects: base.projects?.map((p) => ({
    ...p,
    use: {
      ...p.use,
      // Pages served by route.fulfill count as public, and Chromium would
      // then block their websockets to the sandboxed server on 127.0.0.1.
      launchOptions: {
        args: ['--disable-features=LocalNetworkAccessChecks'],
      },
    },
    testIgnore: undefined,
    testMatch: undefined,
  })),
});
