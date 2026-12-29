import { test as base, expect } from '@playwright/test';
import { LrServer } from './server';

export const test = base.extend<{
  lr: LrServer;
  /** Extra environment for the server, e.g. a slower mock agent. */
  lrEnv: Record<string, string>;
}>({
  lrEnv: [{}, { option: true }],
  lr: async ({ lrEnv }, use, testInfo) => {
    const server = await LrServer.start(lrEnv);
    await use(server);
    const failed = testInfo.status !== testInfo.expectedStatus;
    if (failed) {
      await testInfo.attach('server.log', {
        body: server.log(),
        contentType: 'text/plain',
      });
    }
    await server.dispose();
  },
});

export { expect };
