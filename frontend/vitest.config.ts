import { defineConfig } from 'vitest/config';
import react from '@vitejs/plugin-react';
import path from 'path';

// Deliberately separate from vite.config.ts: the app config pulls in the
// React compiler babel pass, which we don't want slowing down a unit test run.
export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: {
      '@': path.resolve(import.meta.dirname, './src'),
      shared: path.resolve(import.meta.dirname, '../shared'),
      'virtual:executor-schemas': path.resolve(
        import.meta.dirname,
        './src/test/executorSchemasStub.ts'
      ),
    },
  },
  test: {
    environment: 'jsdom',
    include: ['src/**/*.test.{ts,tsx}'],
    restoreMocks: true,
    // `pnpm run test:coverage`. Reported, not enforced: there is no
    // threshold on purpose.
    coverage: {
      provider: 'v8',
      include: ['src/**/*.{ts,tsx}'],
      exclude: [
        'src/**/*.test.{ts,tsx}',
        'src/test/**',
        // Deprecated-on-arrival Workspaces UI; see CLAUDE.md.
        'src/components/ui-new/**',
        'src/pages/ui-new/**',
        // Dormant client of the deprecated hosted service (crates/remote):
        // inert unless VK_SHARED_API_BASE is set, which our builds never do.
        'src/lib/remoteApi.ts',
        'src/lib/electric/**',
        'src/contexts/remote/**',
        'src/components/dialogs/org/**',
        'src/components/dialogs/global/OAuthDialog.tsx',
        'src/pages/settings/OrganizationSettings.tsx',
        'src/pages/Migration.tsx',
      ],
      reporter: ['text-summary', 'html', 'json-summary'],
      reportsDirectory: 'coverage',
    },
  },
});
