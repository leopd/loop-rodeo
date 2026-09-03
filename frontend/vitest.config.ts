/// <reference types="vitest" />
import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import path from 'path';

// Deliberately separate from vite.config.ts: the app config pulls in the
// Sentry plugin and the React compiler babel pass, neither of which we want
// slowing down (or phoning home from) a unit test run.
export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: {
      '@': path.resolve(__dirname, './src'),
      shared: path.resolve(__dirname, '../shared'),
      'virtual:executor-schemas': path.resolve(
        __dirname,
        './src/test/executorSchemasStub.ts'
      ),
    },
  },
  test: {
    environment: 'jsdom',
    include: ['src/**/*.test.{ts,tsx}'],
    restoreMocks: true,
  },
});
