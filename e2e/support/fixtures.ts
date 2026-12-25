import { test as base, expect } from '@playwright/test';
import { VkServer } from './server';

export const test = base.extend<{
  vk: VkServer;
  /** Extra environment for the server, e.g. a slower mock agent. */
  vkEnv: Record<string, string>;
}>({
  vkEnv: [{}, { option: true }],
  vk: async ({ vkEnv }, use, testInfo) => {
    const server = await VkServer.start(vkEnv);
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
