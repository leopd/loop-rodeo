import {
  CommandExitStatus,
  ExecutionProcess,
  ExecutionProcessStatus,
  NormalizedEntry,
  PatchType,
  ToolStatus,
} from 'shared/types';
import { useExecutionProcessesContext } from '@/contexts/ExecutionProcessesContext';
import { useCallback, useEffect, useMemo, useRef } from 'react';
import { streamJsonPatchEntries } from '@/utils/streamJsonPatchEntries';
import { streamEntriesUntilIdle } from '@/utils/streamEntriesUntilIdle';
import type {
  AddEntryType,
  ExecutionProcessStateStore,
  OnEntriesUpdated,
  PatchTypeWithKey,
  UseConversationHistoryParams,
  UseConversationHistoryResult,
} from './types';
import {
  HISTORIC_LOG_STALL_TIMEOUT_MS,
  makeLoadingPatch,
  MIN_INITIAL_ENTRIES,
  nextActionPatch,
  PARTIAL_EMIT_THROTTLE_MS,
  REMAINING_BATCH_SIZE,
  runningStreamRetryDelayMs,
} from './constants';

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

const logStreamUrl = (executionProcess: ExecutionProcess) =>
  executionProcess.executor_action.typ.type === 'ScriptRequest'
    ? `/api/execution-processes/${executionProcess.id}/raw-logs/ws`
    : `/api/execution-processes/${executionProcess.id}/normalized-logs/ws`;

export const useConversationHistoryOld = ({
  attempt,
  onEntriesUpdated,
}: UseConversationHistoryParams): UseConversationHistoryResult => {
  const { executionProcessesVisible: executionProcessesRaw } =
    useExecutionProcessesContext();
  const executionProcesses = useRef<ExecutionProcess[]>(executionProcessesRaw);
  const displayedExecutionProcesses = useRef<ExecutionProcessStateStore>({});
  const loadedInitialEntries = useRef(false);
  const streamingProcessIdsRef = useRef<Set<string>>(new Set());
  const onEntriesUpdatedRef = useRef<OnEntriesUpdated | null>(null);
  // Which run of the hook the loaders belong to: bumped when the attempt
  // changes or the hook unmounts. Every loader here is asynchronous and
  // outlives the render that started it, so each one remembers the epoch it
  // was started in and stops — without emitting — once that is over.
  const epochRef = useRef(0);
  const activeRef = useRef(false);
  /** Closes the live log stream of each running process, by process id. */
  const runningStreamStops = useRef<Map<string, () => void>>(new Map());
  /** Aborts the historic log streams that are still downloading. */
  const historyAbortRef = useRef<AbortController | null>(null);
  /** The history load in flight, if any, and whether it should go round again. */
  const historyLoadRef = useRef<{ epoch: number; rerun: boolean } | null>(null);

  const mergeIntoDisplayed = (
    mutator: (state: ExecutionProcessStateStore) => void
  ) => {
    const state = displayedExecutionProcesses.current;
    mutator(state);
  };
  useEffect(() => {
    onEntriesUpdatedRef.current = onEntriesUpdated;
  }, [onEntriesUpdated]);

  /** A check that turns true once the current run of the hook is over. */
  const staleCheck = () => {
    const epoch = epochRef.current;
    return () => epochRef.current !== epoch;
  };

  // Keep executionProcesses up to date
  useEffect(() => {
    executionProcesses.current = executionProcessesRaw.filter(
      (ep) =>
        ep.run_reason === 'setupscript' ||
        ep.run_reason === 'cleanupscript' ||
        ep.run_reason === 'archivescript' ||
        ep.run_reason === 'codingagent'
    );
  }, [executionProcessesRaw]);

  const loadEntriesForHistoricExecutionProcess = async (
    executionProcess: ExecutionProcess,
    onPartialEntries?: (entries: PatchType[]) => void
  ) => {
    const { entries, reason } = await streamEntriesUntilIdle<PatchType>({
      url: logStreamUrl(executionProcess),
      stallTimeoutMs: HISTORIC_LOG_STALL_TIMEOUT_MS,
      onEntries: onPartialEntries,
      signal: historyAbortRef.current?.signal,
    });

    if (reason !== 'finished' && reason !== 'aborted') {
      // Whatever arrived is still worth showing — this process is one of many,
      // and the alternative is holding up the whole conversation.
      console.warn(
        `Log stream for execution process ${executionProcess.id} ended early (${reason}); showing the ${entries.length} entries received`
      );
    }

    return entries;
  };

  const getLiveExecutionProcess = (
    executionProcessId: string
  ): ExecutionProcess | undefined => {
    return executionProcesses?.current.find(
      (executionProcess) => executionProcess.id === executionProcessId
    );
  };

  const patchWithKey = (
    patch: PatchType,
    executionProcessId: string,
    index: number | 'user'
  ) => {
    return {
      ...patch,
      patchKey: `${executionProcessId}:${index}`,
      executionProcessId,
    };
  };

  const flattenEntries = (
    executionProcessState: ExecutionProcessStateStore
  ): PatchTypeWithKey[] => {
    return Object.values(executionProcessState)
      .filter(
        (p) =>
          p.executionProcess.executor_action.typ.type ===
            'CodingAgentFollowUpRequest' ||
          p.executionProcess.executor_action.typ.type ===
            'CodingAgentInitialRequest' ||
          p.executionProcess.executor_action.typ.type === 'ReviewRequest'
      )
      .sort(
        (a, b) =>
          new Date(
            a.executionProcess.created_at as unknown as string
          ).getTime() -
          new Date(b.executionProcess.created_at as unknown as string).getTime()
      )
      .flatMap((p) => p.entries);
  };

  const getActiveAgentProcesses = (): ExecutionProcess[] => {
    return (
      executionProcesses?.current.filter(
        (p) =>
          p.status === ExecutionProcessStatus.running &&
          p.run_reason !== 'devserver'
      ) ?? []
    );
  };

  const flattenEntriesForEmit = useCallback(
    (executionProcessState: ExecutionProcessStateStore): PatchTypeWithKey[] => {
      // Flags to control Next Action bar emit
      let hasPendingApproval = false;
      let hasRunningProcess = false;
      let lastProcessFailedOrKilled = false;
      let needsSetup = false;
      let setupHelpText: string | undefined;

      // Create user messages + tool calls for setup/cleanup scripts
      const allEntries = Object.values(executionProcessState)
        .sort(
          (a, b) =>
            new Date(
              a.executionProcess.created_at as unknown as string
            ).getTime() -
            new Date(
              b.executionProcess.created_at as unknown as string
            ).getTime()
        )
        .flatMap((p, index) => {
          const entries: PatchTypeWithKey[] = [];
          if (
            p.executionProcess.executor_action.typ.type ===
              'CodingAgentInitialRequest' ||
            p.executionProcess.executor_action.typ.type ===
              'CodingAgentFollowUpRequest' ||
            p.executionProcess.executor_action.typ.type === 'ReviewRequest'
          ) {
            // New user message
            const actionType = p.executionProcess.executor_action.typ;
            const userNormalizedEntry: NormalizedEntry = {
              entry_type: {
                type: 'user_message',
              },
              content: actionType.prompt,
              timestamp: null,
            };
            const userPatch: PatchType = {
              type: 'NORMALIZED_ENTRY',
              content: userNormalizedEntry,
            };
            const userPatchTypeWithKey = patchWithKey(
              userPatch,
              p.executionProcess.id,
              'user'
            );
            entries.push(userPatchTypeWithKey);

            // Remove user messages (replaced with custom one) and token usage info (displayed separately)
            const filteredEntries = p.entries.filter(
              (e) =>
                e.type !== 'NORMALIZED_ENTRY' ||
                (e.content.entry_type.type !== 'user_message' &&
                  e.content.entry_type.type !== 'token_usage_info')
            );

            const hasPendingApprovalEntry = filteredEntries.some((entry) => {
              if (entry.type !== 'NORMALIZED_ENTRY') return false;
              const entryType = entry.content.entry_type;
              return (
                entryType.type === 'tool_use' &&
                entryType.status.status === 'pending_approval'
              );
            });

            if (hasPendingApprovalEntry) {
              hasPendingApproval = true;
            }

            entries.push(...filteredEntries);

            const liveProcessStatus = getLiveExecutionProcess(
              p.executionProcess.id
            )?.status;
            const isProcessRunning =
              liveProcessStatus === ExecutionProcessStatus.running;
            const processFailedOrKilled =
              liveProcessStatus === ExecutionProcessStatus.failed ||
              liveProcessStatus === ExecutionProcessStatus.killed;

            if (isProcessRunning) {
              hasRunningProcess = true;
            }

            if (
              processFailedOrKilled &&
              index === Object.keys(executionProcessState).length - 1
            ) {
              lastProcessFailedOrKilled = true;

              // Check if this failed process has a SetupRequired entry
              const hasSetupRequired = filteredEntries.some((entry) => {
                if (entry.type !== 'NORMALIZED_ENTRY') return false;
                if (
                  entry.content.entry_type.type === 'error_message' &&
                  entry.content.entry_type.error_type.type === 'setup_required'
                ) {
                  setupHelpText = entry.content.content;
                  return true;
                }
                return false;
              });

              if (hasSetupRequired) {
                needsSetup = true;
              }
            }

            if (isProcessRunning && !hasPendingApprovalEntry) {
              entries.push(makeLoadingPatch(p.executionProcess.id));
            }
          } else if (
            p.executionProcess.executor_action.typ.type === 'ScriptRequest'
          ) {
            // Add setup and cleanup script as a tool call
            let toolName = '';
            switch (p.executionProcess.executor_action.typ.context) {
              case 'SetupScript':
                toolName = 'Setup Script';
                break;
              case 'CleanupScript':
                toolName = 'Cleanup Script';
                break;
              case 'ArchiveScript':
                toolName = 'Archive Script';
                break;
              case 'ToolInstallScript':
                toolName = 'Tool Install Script';
                break;
              default:
                return [];
            }

            const executionProcess = getLiveExecutionProcess(
              p.executionProcess.id
            );

            if (executionProcess?.status === ExecutionProcessStatus.running) {
              hasRunningProcess = true;
            }

            if (
              (executionProcess?.status === ExecutionProcessStatus.failed ||
                executionProcess?.status === ExecutionProcessStatus.killed) &&
              index === Object.keys(executionProcessState).length - 1
            ) {
              lastProcessFailedOrKilled = true;
            }

            const exitCode = Number(executionProcess?.exit_code) || 0;
            const exit_status: CommandExitStatus | null =
              executionProcess?.status === 'running'
                ? null
                : {
                    type: 'exit_code',
                    code: exitCode,
                  };

            const toolStatus: ToolStatus =
              executionProcess?.status === ExecutionProcessStatus.running
                ? { status: 'created' }
                : exitCode === 0
                  ? { status: 'success' }
                  : { status: 'failed' };

            const output = p.entries.map((line) => line.content).join('\n');

            const toolNormalizedEntry: NormalizedEntry = {
              entry_type: {
                type: 'tool_use',
                tool_name: toolName,
                action_type: {
                  action: 'command_run',
                  command: p.executionProcess.executor_action.typ.script,
                  result: {
                    output,
                    exit_status,
                  },
                },
                status: toolStatus,
              },
              content: toolName,
              timestamp: null,
            };
            const toolPatch: PatchType = {
              type: 'NORMALIZED_ENTRY',
              content: toolNormalizedEntry,
            };
            const toolPatchWithKey: PatchTypeWithKey = patchWithKey(
              toolPatch,
              p.executionProcess.id,
              0
            );

            entries.push(toolPatchWithKey);
          }

          return entries;
        });

      // Emit the next action bar if no process running
      if (!hasRunningProcess && !hasPendingApproval) {
        allEntries.push(
          nextActionPatch(
            lastProcessFailedOrKilled,
            Object.keys(executionProcessState).length,
            needsSetup,
            setupHelpText
          )
        );
      }

      return allEntries;
    },
    []
  );

  const emitEntries = useCallback(
    (
      executionProcessState: ExecutionProcessStateStore,
      addEntryType: AddEntryType,
      loading: boolean
    ) => {
      // Nothing is listening once the hook is torn down, and what would be
      // said is about a conversation that is no longer the one on screen.
      if (!activeRef.current) return;
      const entries = flattenEntriesForEmit(executionProcessState);
      let modifiedAddEntryType = addEntryType;

      // Modify so that if add entry type is 'running' and last entry is a plan, emit special plan type
      if (entries.length > 0) {
        const lastEntry = entries[entries.length - 1];
        if (
          lastEntry.type === 'NORMALIZED_ENTRY' &&
          lastEntry.content.entry_type.type === 'tool_use' &&
          lastEntry.content.entry_type.tool_name === 'ExitPlanMode'
        ) {
          modifiedAddEntryType = 'plan';
        }
      }

      onEntriesUpdatedRef.current?.(entries, modifiedAddEntryType, loading);
    },
    [flattenEntriesForEmit]
  );

  // This emits its own events as they are streamed
  const loadRunningAndEmit = useCallback(
    (
      executionProcess: ExecutionProcess,
      isStale: () => boolean
    ): Promise<void> => {
      return new Promise((resolve, reject) => {
        const stops = runningStreamStops.current;
        const controller = streamJsonPatchEntries<PatchType>(
          logStreamUrl(executionProcess),
          {
            onEntries(entries) {
              if (isStale()) return;
              const patchesWithKey = entries.map((entry, index) =>
                patchWithKey(entry, executionProcess.id, index)
              );
              mergeIntoDisplayed((state) => {
                state[executionProcess.id] = {
                  executionProcess,
                  entries: patchesWithKey,
                };
              });
              emitEntries(
                displayedExecutionProcesses.current,
                'running',
                false
              );
            },
            onFinished: () => {
              stops.delete(executionProcess.id);
              if (!isStale()) {
                emitEntries(
                  displayedExecutionProcesses.current,
                  'running',
                  false
                );
              }
              controller.close();
              resolve();
            },
            onError: () => {
              stops.delete(executionProcess.id);
              controller.close();
              reject();
            },
          }
        );
        // The stream of a running process stays open for as long as the agent
        // works — far longer than the conversation may stay on screen.
        stops.set(executionProcess.id, () => {
          controller.close();
          resolve();
        });
      });
    },
    [emitEntries]
  );

  // Follow a running process's log for as long as it runs.
  //
  // The stream may not exist yet: the process row is created before the agent
  // is spawned (which the backend allows 30 seconds for), and only then is its
  // log registered. And an open stream can drop. In both cases the answer is
  // to keep trying while the process is still running — giving up leaves its
  // prompt on screen with no response under it, and nothing that would ever
  // load one.
  const streamRunningProcess = useCallback(
    async (executionProcess: ExecutionProcess, isStale: () => boolean) => {
      for (let attempt = 0; !isStale(); attempt++) {
        try {
          await loadRunningAndEmit(executionProcess, isStale);
          return;
        } catch (_) {
          if (isStale()) return;
          const live = getLiveExecutionProcess(executionProcess.id);
          if (!live) return; // removed while we weren't looking
          if (live.status !== ExecutionProcessStatus.running) break;
          await sleep(runningStreamRetryDelayMs(attempt));
        }
      }
      if (isStale()) return;

      // It finished while we had no stream; what it wrote is history now.
      const entries =
        await loadEntriesForHistoricExecutionProcess(executionProcess);
      if (isStale() || !getLiveExecutionProcess(executionProcess.id)) return;
      mergeIntoDisplayed((state) => {
        state[executionProcess.id] = {
          executionProcess,
          entries: entries.map((e, idx) =>
            patchWithKey(e, executionProcess.id, idx)
          ),
        };
      });
      emitEntries(displayedExecutionProcesses.current, 'running', false);
    },
    [loadRunningAndEmit, emitEntries]
  );

  const loadInitialEntries = useCallback(
    async (
      isCancelled: () => boolean = () => false
    ): Promise<ExecutionProcessStateStore> => {
      const localDisplayedExecutionProcesses: ExecutionProcessStateStore = {};

      if (!executionProcesses?.current) return localDisplayedExecutionProcesses;

      for (const executionProcess of [
        ...executionProcesses.current,
      ].reverse()) {
        if (isCancelled()) break;
        if (executionProcess.status === ExecutionProcessStatus.running)
          continue;

        // Show this process's entries as they arrive rather than only once its
        // stream terminates. The newest process is loaded first, and if it is
        // the one that never terminates, waiting for it would hold back the
        // entire conversation — including every older process behind it.
        let lastEmittedAt = 0;
        const publishPartialEntries = (entries: PatchType[]) => {
          if (isCancelled()) return;
          const now = Date.now();
          if (now - lastEmittedAt < PARTIAL_EMIT_THROTTLE_MS) return;
          lastEmittedAt = now;

          const entriesWithKey = entries.map((e, idx) =>
            patchWithKey(e, executionProcess.id, idx)
          );
          mergeIntoDisplayed((state) => {
            state[executionProcess.id] = {
              executionProcess,
              entries: entriesWithKey,
            };
          });
          emitEntries(displayedExecutionProcesses.current, 'initial', false);
        };

        const entries = await loadEntriesForHistoricExecutionProcess(
          executionProcess,
          publishPartialEntries
        );
        if (isCancelled()) break;
        const entriesWithKey = entries.map((e, idx) =>
          patchWithKey(e, executionProcess.id, idx)
        );

        localDisplayedExecutionProcesses[executionProcess.id] = {
          executionProcess,
          entries: entriesWithKey,
        };
        // The partial emits above are throttled, so what they left on display
        // may stop short of the end. Put the whole process there now rather
        // than once every process in this pass has loaded: anything that
        // emits in the meantime would show it truncated.
        mergeIntoDisplayed((state) => {
          state[executionProcess.id] = {
            executionProcess,
            entries: entriesWithKey,
          };
        });

        if (
          flattenEntries(localDisplayedExecutionProcesses).length >
          MIN_INITIAL_ENTRIES
        ) {
          break;
        }
      }

      return localDisplayedExecutionProcesses;
    },
    [executionProcesses, emitEntries]
  );

  const loadRemainingEntriesInBatches = useCallback(
    async (
      batchSize: number,
      isCancelled: () => boolean = () => false
    ): Promise<boolean> => {
      if (!executionProcesses?.current) return false;

      let anyUpdated = false;
      for (const executionProcess of [
        ...executionProcesses.current,
      ].reverse()) {
        const current = displayedExecutionProcesses.current;
        if (
          current[executionProcess.id] ||
          executionProcess.status === ExecutionProcessStatus.running
        )
          continue;

        const entries =
          await loadEntriesForHistoricExecutionProcess(executionProcess);
        if (isCancelled()) return false;
        const entriesWithKey = entries.map((e, idx) =>
          patchWithKey(e, executionProcess.id, idx)
        );

        mergeIntoDisplayed((state) => {
          state[executionProcess.id] = {
            executionProcess,
            entries: entriesWithKey,
          };
        });

        if (
          flattenEntries(displayedExecutionProcesses.current).length > batchSize
        ) {
          anyUpdated = true;
          break;
        }
        anyUpdated = true;
      }
      return anyUpdated;
    },
    [executionProcesses]
  );

  const ensureProcessVisible = useCallback((p: ExecutionProcess) => {
    mergeIntoDisplayed((state) => {
      if (!state[p.id]) {
        state[p.id] = {
          executionProcess: {
            id: p.id,
            created_at: p.created_at,
            updated_at: p.updated_at,
            executor_action: p.executor_action,
          },
          entries: [],
        };
      }
    });
  }, []);

  const idListKey = useMemo(
    () => executionProcessesRaw?.map((p) => p.id).join(','),
    [executionProcessesRaw]
  );

  const idStatusKey = useMemo(
    () => executionProcessesRaw?.map((p) => `${p.id}:${p.status}`).join(','),
    [executionProcessesRaw]
  );

  // Start afresh when the attempt changes, and shut everything down when it
  // goes away.
  //
  // Declared ahead of the loading effects on purpose. Effects run in order, so
  // on mount this one must clear the state *before* they start filling it — the
  // other way round it wipes out a running process they have just put on
  // display. And its teardown is what keeps a conversation from talking after
  // it has left the screen: a running process's stream stays open until the
  // agent is done, long after the user has clicked over to another task, and
  // every entry it delivers would otherwise still be emitted — into state the
  // other conversation now relies on.
  useEffect(() => {
    const stops = runningStreamStops.current;
    const streaming = streamingProcessIdsRef.current;
    const abort = new AbortController();
    historyAbortRef.current = abort;
    activeRef.current = true;
    displayedExecutionProcesses.current = {};
    loadedInitialEntries.current = false;
    emitEntries(displayedExecutionProcesses.current, 'initial', true);

    return () => {
      activeRef.current = false;
      epochRef.current += 1;
      abort.abort();
      for (const stop of [...stops.values()]) stop();
      stops.clear();
      streaming.clear();
    };
  }, [attempt.id, emitEntries]);

  // Load the history: the newest processes first, so there is something to
  // show quickly, then everything older in batches.
  useEffect(() => {
    // Waiting for execution processes to load
    if (executionProcesses.current.length === 0) return;

    const epoch = epochRef.current;
    const isStale = staleCheck();

    // The process list changes while a long history is still loading — a
    // follow-up is sent, a cleanup script starts. That must not restart the
    // load, and above all must not abandon it: the loop below reads the list
    // afresh on every pass, so it only needs telling to go round once more.
    const inFlight = historyLoadRef.current;
    if (inFlight && inFlight.epoch === epoch) {
      inFlight.rerun = true;
      return;
    }
    const load = { epoch, rerun: false };
    historyLoadRef.current = load;

    (async () => {
      try {
        do {
          load.rerun = false;

          if (!loadedInitialEntries.current) {
            const allInitialEntries = await loadInitialEntries(isStale);
            if (isStale()) return;
            mergeIntoDisplayed((state) => {
              Object.assign(state, allInitialEntries);
            });
            emitEntries(displayedExecutionProcesses.current, 'initial', false);
            loadedInitialEntries.current = true;
          }

          // Then load the remaining in batches
          while (
            !isStale() &&
            (await loadRemainingEntriesInBatches(REMAINING_BATCH_SIZE, isStale))
          ) {
            /* keep going until nothing is left to load */
          }
          if (isStale()) return;
        } while (load.rerun);
      } finally {
        if (historyLoadRef.current === load) historyLoadRef.current = null;
      }

      await sleep(100);
      if (isStale()) return;
      emitEntries(displayedExecutionProcesses.current, 'historic', false);
    })();
  }, [
    attempt.id,
    idListKey,
    loadInitialEntries,
    loadRemainingEntriesInBatches,
    emitEntries,
  ]); // include idListKey so new processes are picked up

  useEffect(() => {
    const activeProcesses = getActiveAgentProcesses();
    if (activeProcesses.length === 0) return;

    const isStale = staleCheck();
    const streaming = streamingProcessIdsRef.current;

    for (const activeProcess of activeProcesses) {
      if (!displayedExecutionProcesses.current[activeProcess.id]) {
        const runningOrInitial =
          Object.keys(displayedExecutionProcesses.current).length > 1
            ? 'running'
            : 'initial';
        ensureProcessVisible(activeProcess);
        emitEntries(
          displayedExecutionProcesses.current,
          runningOrInitial,
          false
        );
      }

      if (
        activeProcess.status === ExecutionProcessStatus.running &&
        !streaming.has(activeProcess.id)
      ) {
        streaming.add(activeProcess.id);
        streamRunningProcess(activeProcess, isStale).finally(() => {
          // A torn-down run has already cleared the set, and by now it may
          // list the streams of the run that replaced it.
          if (!isStale()) streaming.delete(activeProcess.id);
        });
      }
    }
  }, [
    attempt.id,
    idStatusKey,
    emitEntries,
    ensureProcessVisible,
    streamRunningProcess,
  ]);

  // Redraw when a process changes status. The spinner and the next-action
  // card are derived from the statuses, but nothing else here re-emits when
  // one changes: the live log's end is announced on a different socket from
  // the status, and when it wins the race it emits while the process still
  // reads as running — leaving a finished conversation with a spinner and no
  // Summary & Actions until something else happens to redraw it.
  useEffect(() => {
    if (!loadedInitialEntries.current) return; // the history load will emit
    emitEntries(displayedExecutionProcesses.current, 'running', false);
  }, [attempt.id, idStatusKey, emitEntries]);

  // If an execution process is removed, remove it from the state
  useEffect(() => {
    if (!executionProcessesRaw) return;

    const removedProcessIds = Object.keys(
      displayedExecutionProcesses.current
    ).filter((id) => !executionProcessesRaw.some((p) => p.id === id));

    if (removedProcessIds.length > 0) {
      mergeIntoDisplayed((state) => {
        removedProcessIds.forEach((id) => {
          delete state[id];
        });
      });
    }
  }, [attempt.id, idListKey, executionProcessesRaw]);

  return {};
};
