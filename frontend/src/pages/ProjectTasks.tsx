import { useCallback, useEffect, useMemo } from 'react';
import { useNavigate, useParams, useSearchParams } from 'react-router-dom';
import { useQuery } from '@tanstack/react-query';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { Card, CardContent } from '@/components/ui/card';
import {
  AlertTriangle,
  Cloud,
  ExternalLink,
  Plus,
  Sparkles,
} from 'lucide-react';
import { Loader } from '@/components/ui/loader';
import { ApiError, tasksApi } from '@/lib/api';
import type { RepoBranchStatus, Workspace } from 'shared/types';
import { openTaskForm } from '@/lib/openTaskForm';
import { FeatureShowcaseDialog } from '@/components/dialogs/global/FeatureShowcaseDialog';
import { showcases } from '@/config/showcases';
import { useUserSystem } from '@/components/ConfigProvider';
import { usePostHog } from 'posthog-js/react';

import { useSearch } from '@/contexts/SearchContext';
import { useProject } from '@/contexts/ProjectContext';
import { useTaskAttempts } from '@/hooks/useTaskAttempts';
import { useTaskAttemptWithSession } from '@/hooks/useTaskAttempt';
import { useMediaQuery } from '@/hooks/useMediaQuery';
import { useIsPhone } from '@/hooks/useIsPhone';
import { useBranchStatus, useAttemptExecution } from '@/hooks';
import { paths } from '@/lib/paths';
import { ExecutionProcessesProvider } from '@/contexts/ExecutionProcessesContext';
import { ClickedElementsProvider } from '@/contexts/ClickedElementsProvider';
import { ReviewProvider } from '@/contexts/ReviewProvider';
import { ConversationScrollProvider } from '@/contexts/ConversationScrollContext';
import {
  GitOperationsProvider,
  useGitOperationsError,
} from '@/contexts/GitOperationsContext';
import {
  useKeyCreate,
  useKeyExit,
  useKeyFocusSearch,
  useKeyNavUp,
  useKeyNavDown,
  useKeyNavLeft,
  useKeyNavRight,
  useKeyOpenDetails,
  Scope,
  useKeyDeleteTask,
  useKeyCycleViewBackward,
} from '@/keyboard';

import TaskKanbanBoard from '@/components/tasks/TaskKanbanBoard';
import TaskStatusList from '@/components/tasks/TaskStatusList';
import { useProjectTasks } from '@/hooks/useProjectTasks';
import { buildKanbanColumns } from '@/utils/kanbanBoard';
import {
  TASK_STATUSES,
  cycleLayoutMode,
  latestAttemptId as pickLatestAttemptId,
  parseLayoutMode,
  taskToSelect,
  truncateTitle,
  type BoardMove,
} from '@/utils/taskNavigation';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { useHotkeysContext } from 'react-hotkeys-hook';
import { TasksLayout, type LayoutMode } from '@/components/layout/TasksLayout';
import { PreviewPanel } from '@/components/panels/PreviewPanel';
import { DiffsPanel } from '@/components/panels/DiffsPanel';
import TaskAttemptPanel from '@/components/panels/TaskAttemptPanel';
import TaskPanel from '@/components/panels/TaskPanel';
import TodoPanel from '@/components/tasks/TodoPanel';
import { NewCard, NewCardHeader } from '@/components/ui/new-card';
import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbList,
  BreadcrumbLink,
  BreadcrumbPage,
  BreadcrumbSeparator,
} from '@/components/ui/breadcrumb';
import { AttemptHeaderActions } from '@/components/panels/AttemptHeaderActions';
import { CopyBranchNameButton } from '@/components/panels/CopyBranchNameButton';
import { TaskPanelHeaderActions } from '@/components/panels/TaskPanelHeaderActions';
import { PhoneTaskHeader } from '@/components/panels/PhoneTaskHeader';
import { ScrollToBottomButton } from '@/components/panels/ScrollToBottomButton';
import { useSelectedOrgId } from '@/stores/useOrganizationStore';

import type {
  ReorderTask,
  TaskWithAttemptStatus,
  TaskStatus,
} from 'shared/types';

type Task = TaskWithAttemptStatus;

function GitErrorBanner() {
  const { error: gitError } = useGitOperationsError();

  if (!gitError) return null;

  return (
    <div className="mx-4 mt-4 p-3 border border-destructive rounded">
      <div className="text-destructive text-sm">{gitError}</div>
    </div>
  );
}

function DiffsPanelContainer({
  attempt,
  branchStatus,
  branchStatusError,
}: {
  attempt: Workspace | null;
  branchStatus: RepoBranchStatus[] | null;
  branchStatusError?: Error | null;
}) {
  const { isAttemptRunning } = useAttemptExecution(attempt?.id);

  return (
    <DiffsPanel
      key={attempt?.id}
      selectedAttempt={attempt}
      gitOps={
        attempt
          ? {
              branchStatus: branchStatus ?? null,
              branchStatusError,
              isAttemptRunning,
              selectedBranch: branchStatus?.[0]?.target_branch_name ?? null,
            }
          : undefined
      }
    />
  );
}

export function ProjectTasks() {
  const { t } = useTranslation(['tasks', 'common']);
  const { taskId, attemptId } = useParams<{
    projectId: string;
    taskId?: string;
    attemptId?: string;
  }>();
  const navigate = useNavigate();
  const { enableScope, disableScope, activeScopes } = useHotkeysContext();
  const [searchParams, setSearchParams] = useSearchParams();
  const isXL = useMediaQuery('(min-width: 1280px)');
  const isMobile = !isXL;
  // Narrower still: one column, one thing on screen at a time.
  const isPhone = useIsPhone();
  const posthog = usePostHog();

  const {
    projectId,
    project,
    isLoading: projectLoading,
    error: projectError,
  } = useProject();
  const selectedOrgId = useSelectedOrgId();

  useEffect(() => {
    enableScope(Scope.KANBAN);

    return () => {
      disableScope(Scope.KANBAN);
    };
  }, [enableScope, disableScope]);

  const handleCreateTask = useCallback(() => {
    if (projectId) {
      openTaskForm({ mode: 'create', projectId });
    }
  }, [projectId]);
  const { query: searchQuery, focusInput } = useSearch();

  const {
    tasks,
    tasksById,
    isLoading,
    error: streamError,
  } = useProjectTasks(projectId || '');

  const selectedTask = useMemo(
    () => (taskId ? (tasksById[taskId] ?? null) : null),
    [taskId, tasksById]
  );

  const isPanelOpen = Boolean(taskId && selectedTask);

  const { config, updateAndSaveConfig, loading } = useUserSystem();

  const isLoaded = !loading;
  const showcaseId = showcases.taskPanel.id;
  const seenFeatures = useMemo(
    () => config?.showcases?.seen_features ?? [],
    [config?.showcases?.seen_features]
  );
  const seen = isLoaded && seenFeatures.includes(showcaseId);

  useEffect(() => {
    if (!isLoaded || !isPanelOpen || seen) return;

    FeatureShowcaseDialog.show({ config: showcases.taskPanel }).finally(() => {
      FeatureShowcaseDialog.hide();
      if (seenFeatures.includes(showcaseId)) return;
      void updateAndSaveConfig({
        showcases: { seen_features: [...seenFeatures, showcaseId] },
      });
    });
  }, [
    isLoaded,
    isPanelOpen,
    seen,
    showcaseId,
    updateAndSaveConfig,
    seenFeatures,
  ]);

  // The Workspaces beta invitation used to be shown here, prompting users with
  // more than five workspaces to switch to the new UI. That UI is
  // deprecated-on-arrival, so we no longer invite anyone into it: the only way in
  // is the (deprecated) Settings toggle. BetaWorkspacesDialog is left in the tree
  // but is no longer rendered from anywhere.

  // DOA: redirect opted-in beta users from attempt URLs to the workspaces UI.
  // The workspaces UI is deprecated-on-arrival; this only fires for the handful of
  // users who already turned the flag on. Don't build on it.
  useEffect(() => {
    if (!isLoaded) return;
    if (!config?.beta_workspaces) return;
    if (!attemptId || attemptId === 'latest') return;

    navigate(`/workspaces/${attemptId}`, { replace: true });
  }, [isLoaded, config?.beta_workspaces, attemptId, navigate]);

  const isLatest = attemptId === 'latest';
  const { data: attempts = [], isLoading: isAttemptsLoading } = useTaskAttempts(
    taskId,
    {
      enabled: !!taskId && isLatest,
    }
  );

  const latestAttemptId = useMemo(
    () => pickLatestAttemptId(attempts ?? []),
    [attempts]
  );

  const navigateWithSearch = useCallback(
    (pathname: string, options?: { replace?: boolean }) => {
      const search = searchParams.toString();
      navigate({ pathname, search: search ? `?${search}` : '' }, options);
    },
    [navigate, searchParams]
  );

  useEffect(() => {
    if (!projectId || !taskId) return;
    if (!isLatest) return;
    if (isAttemptsLoading) return;

    if (!latestAttemptId) {
      navigateWithSearch(paths.task(projectId, taskId), { replace: true });
      return;
    }

    navigateWithSearch(paths.attempt(projectId, taskId, latestAttemptId), {
      replace: true,
    });
  }, [
    projectId,
    taskId,
    isLatest,
    isAttemptsLoading,
    latestAttemptId,
    navigate,
    navigateWithSearch,
  ]);

  // A task missing from the live list may just not be in it *yet*: creating a
  // task navigates here as soon as the POST returns, and the websocket's
  // "added" message can arrive after that. Ask the server before deciding the
  // task is gone, and only go back to the board if it says so.
  const missingTaskId =
    projectId && taskId && !isLoading && !selectedTask ? taskId : undefined;
  const { error: missingTaskError } = useQuery({
    queryKey: ['project-tasks', 'task-exists', missingTaskId],
    queryFn: () => tasksApi.getById(missingTaskId!),
    enabled: !!missingTaskId,
    retry: false,
    gcTime: 0,
  });
  useEffect(() => {
    if (!projectId || !missingTaskId) return;
    if (
      missingTaskError instanceof ApiError &&
      missingTaskError.status === 404
    ) {
      navigate(`/local-projects/${projectId}/tasks`, { replace: true });
    }
  }, [projectId, missingTaskId, missingTaskError, navigate]);

  const effectiveAttemptId = attemptId === 'latest' ? undefined : attemptId;
  const isTaskView = !!taskId && !effectiveAttemptId;
  const { data: attempt } = useTaskAttemptWithSession(effectiveAttemptId);

  const { data: branchStatus, error: branchStatusError } = useBranchStatus(
    attempt?.id
  );

  const mode: LayoutMode = parseLayoutMode(searchParams.get('view'));

  // TODO: Remove this redirect after v0.1.0 (legacy URL support for bookmarked links)
  // Migrates old `view=logs` to `view=diffs`
  useEffect(() => {
    const view = searchParams.get('view');
    if (view === 'logs') {
      const params = new URLSearchParams(searchParams);
      params.set('view', 'diffs');
      setSearchParams(params, { replace: true });
    }
  }, [searchParams, setSearchParams]);

  const setMode = useCallback(
    (newMode: LayoutMode) => {
      const params = new URLSearchParams(searchParams);
      if (newMode === null) {
        params.delete('view');
      } else {
        params.set('view', newMode);
      }
      setSearchParams(params, { replace: true });
    },
    [searchParams, setSearchParams]
  );

  const handleCreateNewTask = useCallback(() => {
    handleCreateTask();
  }, [handleCreateTask]);

  useKeyCreate(handleCreateNewTask, {
    scope: Scope.KANBAN,
    preventDefault: true,
  });

  useKeyFocusSearch(
    () => {
      focusInput();
    },
    {
      scope: Scope.KANBAN,
      preventDefault: true,
    }
  );

  useKeyExit(
    () => {
      if (isPanelOpen) {
        handleClosePanel();
      } else {
        navigate('/local-projects');
      }
    },
    { scope: Scope.KANBAN }
  );

  const kanbanColumns = useMemo(
    () => buildKanbanColumns(tasks, searchQuery),
    [tasks, searchQuery]
  );

  const visibleTasksByStatus = useMemo(() => {
    const map: Record<TaskStatus, Task[]> = {
      todo: [],
      inprogress: [],
      inreview: [],
      done: [],
      cancelled: [],
    };

    TASK_STATUSES.forEach((status) => {
      map[status] = kanbanColumns[status];
    });

    return map;
  }, [kanbanColumns]);

  const hasVisibleTasks = useMemo(
    () =>
      Object.values(visibleTasksByStatus).some(
        (items) => items && items.length > 0
      ),
    [visibleTasksByStatus]
  );

  useKeyNavUp(
    () => {
      selectPreviousTask();
    },
    {
      scope: Scope.KANBAN,
      preventDefault: true,
    }
  );

  useKeyNavDown(
    () => {
      selectNextTask();
    },
    {
      scope: Scope.KANBAN,
      preventDefault: true,
    }
  );

  useKeyNavLeft(
    () => {
      selectPreviousColumn();
    },
    {
      scope: Scope.KANBAN,
      preventDefault: true,
    }
  );

  useKeyNavRight(
    () => {
      selectNextColumn();
    },
    {
      scope: Scope.KANBAN,
      preventDefault: true,
    }
  );

  /**
   * Cycle the attempt area view.
   * - When panel is closed: opens task details (if a task is selected)
   * - When panel is open: cycles among [attempt, preview, diffs]
   */
  const cycleView = useCallback(
    (direction: 'forward' | 'backward' = 'forward') => {
      setMode(cycleLayoutMode(mode, direction));
    },
    [mode, setMode]
  );

  const cycleViewForward = useCallback(() => cycleView('forward'), [cycleView]);
  const cycleViewBackward = useCallback(
    () => cycleView('backward'),
    [cycleView]
  );

  // meta/ctrl+enter → open details or cycle forward
  const isFollowUpReadyActive = activeScopes.includes(Scope.FOLLOW_UP_READY);

  useKeyOpenDetails(
    () => {
      if (isPanelOpen) {
        // Track keyboard shortcut before cycling view
        const next = cycleLayoutMode(mode, 'forward');

        if (next === 'preview') {
          posthog?.capture('preview_navigated', {
            trigger: 'keyboard',
            direction: 'forward',
            timestamp: new Date().toISOString(),
            source: 'frontend',
          });
        } else if (next === 'diffs') {
          posthog?.capture('diffs_navigated', {
            trigger: 'keyboard',
            direction: 'forward',
            timestamp: new Date().toISOString(),
            source: 'frontend',
          });
        }

        cycleViewForward();
      } else if (selectedTask) {
        handleViewTaskDetails(selectedTask);
      }
    },
    { scope: Scope.KANBAN, when: () => !isFollowUpReadyActive }
  );

  // meta/ctrl+shift+enter → cycle backward
  useKeyCycleViewBackward(
    () => {
      if (isPanelOpen) {
        // Track keyboard shortcut before cycling view
        const next = cycleLayoutMode(mode, 'backward');

        if (next === 'preview') {
          posthog?.capture('preview_navigated', {
            trigger: 'keyboard',
            direction: 'backward',
            timestamp: new Date().toISOString(),
            source: 'frontend',
          });
        } else if (next === 'diffs') {
          posthog?.capture('diffs_navigated', {
            trigger: 'keyboard',
            direction: 'backward',
            timestamp: new Date().toISOString(),
            source: 'frontend',
          });
        }

        cycleViewBackward();
      }
    },
    { scope: Scope.KANBAN, preventDefault: true }
  );

  useKeyDeleteTask(
    () => {
      // Note: Delete is now handled by TaskActionsDropdown
      // This keyboard shortcut could trigger the dropdown action if needed
    },
    {
      scope: Scope.KANBAN,
      preventDefault: true,
    }
  );

  const handleClosePanel = useCallback(() => {
    if (projectId) {
      navigate(`/local-projects/${projectId}/tasks`, { replace: true });
    }
  }, [projectId, navigate]);

  const handleViewTaskDetails = useCallback(
    (task: Task, attemptIdToShow?: string) => {
      if (!projectId) return;

      // If beta_workspaces is enabled, always navigate to task view (not attempt)
      if (config?.beta_workspaces) {
        navigateWithSearch(paths.task(projectId, task.id));
        return;
      }

      if (attemptIdToShow) {
        navigateWithSearch(paths.attempt(projectId, task.id, attemptIdToShow));
      } else {
        navigateWithSearch(`${paths.task(projectId, task.id)}/attempts/latest`);
      }
    },
    [projectId, navigateWithSearch, config?.beta_workspaces]
  );

  const selectOnBoard = useCallback(
    (move: BoardMove) => {
      const next = taskToSelect(selectedTask, visibleTasksByStatus, move);
      if (next) handleViewTaskDetails(next);
    },
    [selectedTask, visibleTasksByStatus, handleViewTaskDetails]
  );
  const selectNextTask = useCallback(
    () => selectOnBoard('down'),
    [selectOnBoard]
  );
  const selectPreviousTask = useCallback(
    () => selectOnBoard('up'),
    [selectOnBoard]
  );
  const selectNextColumn = useCallback(
    () => selectOnBoard('right'),
    [selectOnBoard]
  );
  const selectPreviousColumn = useCallback(
    () => selectOnBoard('left'),
    [selectOnBoard]
  );

  const handleReorder = useCallback(
    (taskId: string, placement: ReorderTask) =>
      tasksApi.reorder(taskId, placement),
    []
  );

  const isInitialTasksLoad = isLoading && tasks.length === 0;

  if (projectError) {
    return (
      <div className="p-4">
        <Alert>
          <AlertTitle className="flex items-center gap-2">
            <AlertTriangle size="16" />
            {t('common:states.error')}
          </AlertTitle>
          <AlertDescription>
            {projectError.message || 'Failed to load project'}
          </AlertDescription>
        </Alert>
      </div>
    );
  }

  if (projectLoading && isInitialTasksLoad) {
    return <Loader message={t('loading')} size={32} className="py-8" />;
  }

  const kanbanContent =
    tasks.length === 0 ? (
      <div className="max-w-7xl mx-auto mt-8">
        <Card>
          <CardContent className="text-center py-8">
            <p className="text-muted-foreground">{t('empty.noTasks')}</p>
            <Button className="mt-4" onClick={handleCreateNewTask}>
              <Plus className="h-4 w-4 mr-2" />
              {t('empty.createFirst')}
            </Button>
          </CardContent>
        </Card>
      </div>
    ) : !hasVisibleTasks ? (
      <div className="max-w-7xl mx-auto mt-8">
        <Card>
          <CardContent className="text-center py-8">
            <p className="text-muted-foreground">
              {t('empty.noSearchResults')}
            </p>
          </CardContent>
        </Card>
      </div>
    ) : isPhone ? (
      <TaskStatusList
        columns={kanbanColumns}
        onViewTaskDetails={handleViewTaskDetails}
        onCreateTask={handleCreateNewTask}
        projectId={projectId!}
      />
    ) : (
      <div className="w-full h-full overflow-x-auto overflow-y-auto overscroll-x-contain">
        <TaskKanbanBoard
          columns={kanbanColumns}
          onReorder={handleReorder}
          onViewTaskDetails={handleViewTaskDetails}
          selectedTaskId={selectedTask?.id}
          onCreateTask={handleCreateNewTask}
          projectId={projectId!}
        />
      </div>
    );

  const closePanel = () =>
    navigate(`/local-projects/${projectId}/tasks`, { replace: true });

  const rightHeader = !selectedTask ? null : isPhone ? (
    <PhoneTaskHeader
      title={selectedTask.title}
      subtitle={isTaskView ? null : attempt?.branch}
      onBack={closePanel}
      onTitleClick={
        isTaskView
          ? undefined
          : () => navigateWithSearch(paths.task(projectId!, taskId!))
      }
      actions={
        isTaskView ? (
          <TaskPanelHeaderActions
            task={selectedTask}
            onClose={closePanel}
            compact
          />
        ) : (
          <AttemptHeaderActions
            mode={mode}
            onModeChange={setMode}
            task={selectedTask}
            attempt={attempt ?? null}
            onClose={closePanel}
            compact
          />
        )
      }
    />
  ) : (
    <NewCardHeader
      className="shrink-0"
      actions={
        isTaskView ? (
          <TaskPanelHeaderActions task={selectedTask} onClose={closePanel} />
        ) : (
          <AttemptHeaderActions
            mode={mode}
            onModeChange={setMode}
            task={selectedTask}
            attempt={attempt ?? null}
            onClose={closePanel}
          />
        )
      }
    >
      <div className="mx-auto w-full">
        <Breadcrumb>
          <BreadcrumbList>
            <BreadcrumbItem>
              {isTaskView ? (
                <BreadcrumbPage>
                  {truncateTitle(selectedTask?.title)}
                </BreadcrumbPage>
              ) : (
                <BreadcrumbLink
                  className="cursor-pointer hover:underline"
                  onClick={() =>
                    navigateWithSearch(paths.task(projectId!, taskId!))
                  }
                >
                  {truncateTitle(selectedTask?.title)}
                </BreadcrumbLink>
              )}
            </BreadcrumbItem>
            {!isTaskView && (
              <>
                <BreadcrumbSeparator />
                <BreadcrumbItem>
                  <BreadcrumbPage>
                    {attempt?.branch || 'Task Attempt'}
                  </BreadcrumbPage>
                  {attempt?.branch && (
                    <CopyBranchNameButton branch={attempt.branch} />
                  )}
                </BreadcrumbItem>
              </>
            )}
          </BreadcrumbList>
        </Breadcrumb>
      </div>
    </NewCardHeader>
  );

  const attemptContent = selectedTask ? (
    <NewCard className="h-full min-h-0 flex flex-col bg-muted border-0">
      {isTaskView ? (
        <TaskPanel task={selectedTask} />
      ) : (
        <TaskAttemptPanel attempt={attempt} task={selectedTask}>
          {({ logs, followUp }) => (
            <>
              <GitErrorBanner />
              <div className="flex-1 min-h-0 flex flex-col">
                <div className="relative flex-1 min-h-0 flex flex-col">
                  {logs}
                  {isPhone && <ScrollToBottomButton />}
                </div>

                <div className="shrink-0 border-t">
                  <div className="mx-auto w-full max-w-[50rem]">
                    <TodoPanel />
                  </div>
                </div>

                <div className="min-h-0 max-h-[50%] border-t overflow-hidden bg-background">
                  <div className="mx-auto w-full max-w-[50rem] h-full min-h-0">
                    {followUp}
                  </div>
                </div>
              </div>
            </>
          )}
        </TaskAttemptPanel>
      )}
    </NewCard>
  ) : null;

  const auxContent =
    selectedTask && attempt ? (
      <div className="relative h-full w-full flex flex-col">
        {/* With one panel on screen the conversation, where this banner
            normally sits, is hidden behind the diffs. */}
        {isMobile && mode === 'diffs' && <GitErrorBanner />}
        <div className="flex-1 min-h-0">
          {mode === 'preview' && <PreviewPanel />}
          {mode === 'diffs' && (
            <DiffsPanelContainer
              attempt={attempt}
              branchStatus={branchStatus ?? null}
              branchStatusError={branchStatusError}
            />
          )}
        </div>
      </div>
    ) : (
      <div className="relative h-full w-full" />
    );

  const attemptArea = (
    <ConversationScrollProvider>
      <GitOperationsProvider attemptId={attempt?.id}>
        <ClickedElementsProvider attempt={attempt}>
          <ReviewProvider attemptId={attempt?.id}>
            <ExecutionProcessesProvider
              attemptId={attempt?.id}
              sessionId={attempt?.session?.id}
            >
              <TasksLayout
                kanban={kanbanContent}
                attempt={attemptContent}
                aux={auxContent}
                isPanelOpen={isPanelOpen}
                // A task without an attempt has no diffs or preview to show;
                // a leftover ?view= would otherwise blank the single-panel
                // layout.
                mode={isTaskView ? null : mode}
                isMobile={isMobile}
                rightHeader={rightHeader}
              />
            </ExecutionProcessesProvider>
          </ReviewProvider>
        </ClickedElementsProvider>
      </GitOperationsProvider>
    </ConversationScrollProvider>
  );

  return (
    <div className="h-full flex flex-col">
      {streamError && (
        <Alert className="w-full z-30 xl:sticky xl:top-0">
          <AlertTitle className="flex items-center gap-2">
            <AlertTriangle size="16" />
            {t('common:states.reconnecting')}
          </AlertTitle>
          <AlertDescription>{streamError}</AlertDescription>
        </Alert>
      )}

      {/* DOA: banner pointing beta opt-ins at the deprecated workspaces UI */}
      {config?.beta_workspaces && (
        <div className="mx-4 my-4 flex justify-center">
          <div className="max-w-2xl w-full p-3 border border-orange-500/30 bg-orange-500/5 rounded flex items-center gap-4">
            <div className="flex items-center gap-3 flex-1">
              {project?.remote_project_id ? (
                <Cloud className="h-5 w-5 text-orange-500" />
              ) : (
                <Sparkles className="h-5 w-5 text-orange-500" />
              )}
              <div>
                {project?.remote_project_id ? (
                  <>
                    <p className="text-sm font-medium">
                      Project migrated to Cloud
                    </p>
                    <p className="text-xs text-muted-foreground">
                      Access collaboration, tags, priorities, and more
                    </p>
                  </>
                ) : (
                  <>
                    <p className="text-sm font-medium">
                      Migrate this project to the cloud
                    </p>
                    <p className="text-xs text-muted-foreground">
                      Get collaboration, tags, priorities, sub-issues and more
                    </p>
                  </>
                )}
              </div>
            </div>
            {project?.remote_project_id ? (
              <Button
                variant="outline"
                size="sm"
                onClick={() =>
                  navigate(
                    `/projects/${project.remote_project_id}${selectedOrgId ? `?orgId=${selectedOrgId}` : ''}`
                  )
                }
                className="flex items-center gap-1.5"
              >
                View project
                <ExternalLink className="h-3.5 w-3.5" />
              </Button>
            ) : (
              <Button
                variant="outline"
                size="sm"
                onClick={() => navigate('/migrate')}
              >
                Learn more
              </Button>
            )}
          </div>
        </div>
      )}

      <div className="flex-1 min-h-0">{attemptArea}</div>
    </div>
  );
}
