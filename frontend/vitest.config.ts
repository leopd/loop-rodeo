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
        // Outside ui-new/ but imported only from it (directly or through
        // other files on this list), so unreachable from the classic UI.
        'src/components/agents/AgentIcon.tsx',
        'src/components/dialogs/CreateWorkspaceFromPrDialog.tsx',
        'src/components/dialogs/auth/GhCliSetupDialog.tsx',
        'src/components/dialogs/global/BetaWorkspacesDialog.tsx',
        'src/components/dialogs/shared/ConfirmDialog.tsx',
        'src/components/dialogs/shared/LoginRequiredPrompt.tsx',
        'src/components/dialogs/tasks/CreatePRDialog.tsx',
        'src/components/dialogs/tasks/PrCommentsDialog.tsx',
        'src/components/dialogs/tasks/StartReviewDialog.tsx',
        'src/components/layout/NewDesignLayout.tsx',
        'src/contexts/ApprovalFeedbackContext.tsx',
        'src/contexts/ChangesViewContext.tsx',
        'src/contexts/CreateModeContext.tsx',
        'src/contexts/MessageEditContext.tsx',
        'src/hooks/useApprovalMutation.ts',
        'src/hooks/useCommandBarShortcut.ts',
        'src/hooks/useContextBarPosition.ts',
        'src/hooks/useCreateAttachments.ts',
        'src/hooks/useCreateModeState.ts',
        'src/hooks/useCreateSession.ts',
        'src/hooks/useCreateWorkspace.ts',
        'src/hooks/useExecutorSelection.ts',
        'src/hooks/useKanbanFilters.ts',
        'src/hooks/useKanbanNavigation.ts',
        'src/hooks/useMessageEditRetry.ts',
        'src/hooks/useOrganizationProjects.ts',
        'src/hooks/usePreviewSettings.ts',
        'src/hooks/useScrollSyncStateMachine.ts',
        'src/hooks/useSessionAttachments.ts',
        'src/hooks/useSessionMessageEditor.ts',
        'src/hooks/useSessionQueueInteraction.ts',
        'src/hooks/useSessionSend.ts',
        'src/hooks/useWorkspaceCount.ts',
        'src/hooks/useWorkspaceMutations.ts',
        'src/hooks/useWorkspaceNotes.ts',
        'src/keyboard/SequenceIndicator.tsx',
        'src/keyboard/SequenceTracker.tsx',
        'src/lib/workspaceDefaults.ts',
        'src/utils/TruncatePath.tsx',
        'src/utils/aggregateEntries.ts',
        'src/utils/diffDataAdapter.ts',
        'src/utils/diffHeightEstimate.ts',
        'src/utils/diffStatsParser.ts',
        'src/utils/fileTreeUtils.ts',
        'src/utils/fileTypeIcon.ts',
        'src/utils/platform.ts',
        'src/utils/terminalTheme.ts',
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
