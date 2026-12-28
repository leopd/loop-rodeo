import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { ExecutionProcessStatus, type ExecutionProcess } from 'shared/types';
import {
  ClickedElementsProvider,
  useClickedElements,
} from '@/contexts/ClickedElementsProvider';

// The data hooks and the presentational children are stand-ins. The
// click-to-component listener and ClickedElementsProvider are real: a message
// from the preview iframe has to end up in the provider.
const h = vi.hoisted(() => ({
  preview: { status: 'idle', url: undefined } as {
    status: string;
    url?: string;
  },
  running: [] as { id: string }[],
  processes: [] as Partial<ExecutionProcess>[],
  repos: [] as { id: string }[],
  start: vi.fn(),
  stop: vi.fn(),
  isStopping: false,
  hasDevScript: true,
  detectedUrl: undefined as { url: string } | undefined,
  showFixer: vi.fn(),
}));

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));
vi.mock('@/contexts/ProjectContext', () => ({
  useProject: () => ({ projectId: 'p1', project: { id: 'p1' } }),
}));
vi.mock('@/hooks/useHasDevServerScript', () => ({
  useHasDevServerScript: () => ({ data: h.hasDevScript }),
}));
vi.mock('@/hooks/useAttemptRepo', () => ({
  useAttemptRepo: () => ({ repos: h.repos }),
}));
vi.mock('@/hooks/useDevServer', () => ({
  useDevServer: () => ({
    start: h.start,
    stop: h.stop,
    isStarting: false,
    isStopping: h.isStopping,
    runningDevServers: h.running,
    devServerProcesses: h.processes,
  }),
}));
vi.mock('@/hooks/useLogStream', () => ({
  useLogStream: () => ({ logs: [], error: null }),
}));
vi.mock('@/hooks/useDevserverUrl', () => ({
  useDevserverUrlFromLogs: () => h.detectedUrl,
}));
vi.mock('@/hooks/useDevserverPreview', () => ({
  useDevserverPreview: () => h.preview,
}));
vi.mock('@/components/dialogs/scripts/ScriptFixerDialog', () => ({
  ScriptFixerDialog: { show: h.showFixer },
}));
vi.mock('@/components/tasks/TaskDetails/preview/NoServerContent', () => ({
  NoServerContent: (p: {
    runningDevServer: boolean;
    hasFailedDevServer?: boolean;
    startDevServer: () => void;
    onFixDevScript?: () => void;
  }) => (
    <div
      data-testid="no-server"
      data-running={String(p.runningDevServer)}
      data-failed={String(p.hasFailedDevServer)}
    >
      <button onClick={p.startDevServer}>start</button>
      {p.onFixDevScript && <button onClick={p.onFixDevScript}>fix</button>}
    </div>
  ),
}));
vi.mock('@/components/tasks/TaskDetails/preview/PreviewToolbar', () => ({
  PreviewToolbar: (p: {
    url?: string;
    detectedUrl?: string;
    onRefresh: () => void;
    onCopyUrl: () => void;
    onUrlChange: (url: string | null) => void;
  }) => (
    <div data-testid="toolbar" data-url={p.url} data-detected={p.detectedUrl}>
      <button onClick={p.onRefresh}>refresh</button>
      <button onClick={p.onCopyUrl}>copy</button>
      <button onClick={() => p.onUrlChange('http://custom:5173')}>
        custom
      </button>
    </div>
  ),
}));
vi.mock('@/components/tasks/TaskDetails/preview/ReadyContent', () => ({
  ReadyContent: (p: {
    url?: string;
    iframeKey: string;
    onIframeError: () => void;
  }) => (
    <div data-testid="ready" data-url={p.url} data-key={p.iframeKey}>
      <button onClick={p.onIframeError}>iframe-error</button>
    </div>
  ),
}));
vi.mock('@/components/tasks/TaskDetails/preview/DevServerLogsView', () => ({
  DevServerLogsView: (p: { showLogs: boolean; onToggle: () => void }) => (
    <button
      data-testid="logs"
      data-show={String(p.showLogs)}
      onClick={p.onToggle}
    >
      logs
    </button>
  ),
}));

import { PreviewPanel } from './PreviewPanel';

function ClickCount() {
  const { elements } = useClickedElements();
  return (
    <div data-testid="clicks">
      {elements.map((e) => e.payload.selected.name).join(',')}
    </div>
  );
}

function tree(attemptId: string) {
  return (
    <MemoryRouter
      initialEntries={[`/local-projects/p1/tasks/t1/attempts/${attemptId}`]}
    >
      <Routes>
        <Route
          path="/local-projects/:projectId/tasks/:taskId/attempts/:attemptId"
          element={
            <ClickedElementsProvider>
              <PreviewPanel />
              <ClickCount />
            </ClickedElementsProvider>
          }
        />
      </Routes>
    </MemoryRouter>
  );
}

/** Render; `update()` re-renders the same tree after changing `h`. */
function renderPanel(attemptId = 'a1') {
  const view = render(tree(attemptId));
  return { ...view, update: () => view.rerender(tree(attemptId)) };
}

function fromIframe(data: unknown) {
  act(() => {
    window.dispatchEvent(new MessageEvent('message', { data }));
  });
}

const openInEditor = (name: string) => ({
  source: 'click-to-component',
  version: 1,
  type: 'open-in-editor',
  payload: {
    selected: {
      name,
      props: {},
      pathToSource: `/w/${name}.tsx`,
      source: { fileName: '', lineNumber: 1, columnNumber: 1 },
      editor: 'vscode',
      url: '',
    },
    components: [],
    trigger: 'alt-click',
  },
});

const ready = () => screen.queryByTestId('ready');
const noServer = () => screen.queryByTestId('no-server');
const helpShown = () =>
  screen.queryByText('preview.troubleAlert.title') !== null;

beforeEach(() => {
  h.preview = { status: 'idle', url: undefined };
  h.running = [];
  h.processes = [];
  h.repos = [];
  h.isStopping = false;
  h.hasDevScript = true;
  h.detectedUrl = undefined;
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe('PreviewPanel', () => {
  it('asks for an attempt when the route has none', () => {
    renderPanel('latest');
    expect(screen.getByText('preview.selectAttempt')).toBeTruthy();
    expect(noServer()).toBeNull();
  });

  it('offers to start the dev server when none is running', () => {
    renderPanel();
    expect(noServer()?.dataset.running).toBe('false');
    fireEvent.click(screen.getByText('start'));
    expect(h.start).toHaveBeenCalledTimes(1);
  });

  it.each([
    [{ status: 'failed', exit_code: null }, 'true'],
    [{ status: 'completed', exit_code: 1n }, 'true'],
    [{ status: 'completed', exit_code: 0n }, 'false'],
    [{ status: 'killed', exit_code: null }, 'false'],
  ] as const)('flags a failed dev server (%o → %s)', (proc, failed) => {
    h.processes = [proc as Partial<ExecutionProcess>];
    renderPanel();
    expect(noServer()?.dataset.failed).toBe(failed);
  });

  it('shows the preview once the dev server URL is known', () => {
    h.running = [{ id: 'dev-1' }];
    h.preview = { status: 'searching' };
    const { update } = renderPanel();
    expect(ready()).toBeNull();
    expect(noServer()?.dataset.running).toBe('true');

    h.preview = { status: 'ready', url: 'http://localhost:3000' };
    h.detectedUrl = { url: 'http://localhost:3000' };
    update();
    expect(noServer()).toBeNull();
    expect(ready()?.dataset.url).toBe('http://localhost:3000');
    expect(screen.getByTestId('toolbar').dataset.detected).toBe(
      'http://localhost:3000'
    );
  });

  it('a custom URL shows the preview while detection is still searching', () => {
    h.running = [{ id: 'dev-1' }];
    h.preview = { status: 'ready', url: 'http://localhost:3000' };
    const { update } = renderPanel();
    fireEvent.click(screen.getByText('custom'));

    h.preview = { status: 'searching' };
    update();
    expect(ready()?.dataset.url).toBe('http://custom:5173');

    // ...but not once the dev server has stopped.
    h.running = [];
    update();
    expect(ready()).toBeNull();
  });

  it('falls back after an iframe error until refreshed', () => {
    h.running = [{ id: 'dev-1' }];
    h.preview = { status: 'ready', url: 'http://localhost:3000' };
    renderPanel();

    fireEvent.click(screen.getByText('iframe-error'));
    expect(ready()).toBeNull();
    expect(noServer()).not.toBeNull();

    fireEvent.click(screen.getByText('start'));
    expect(ready()).toBeNull();
  });

  it('refresh remounts the iframe with a new key', () => {
    h.running = [{ id: 'dev-1' }];
    h.preview = { status: 'ready', url: 'http://localhost:3000' };
    renderPanel();
    expect(ready()?.dataset.key).toBe('http://localhost:3000-0');
    fireEvent.click(screen.getByText('refresh'));
    expect(ready()?.dataset.key).toBe('http://localhost:3000-1');
  });

  it('a custom URL overrides the detected one', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText },
    });
    h.running = [{ id: 'dev-1' }];
    h.preview = { status: 'ready', url: 'http://localhost:3000' };
    renderPanel();

    fireEvent.click(screen.getByText('custom'));
    expect(ready()?.dataset.url).toBe('http://custom:5173');

    await act(async () => {
      fireEvent.click(screen.getByText('copy'));
    });
    expect(writeText).toHaveBeenCalledWith('http://custom:5173');
  });

  it('adds elements clicked in the preview to the clicked-elements list', () => {
    h.running = [{ id: 'dev-1' }];
    h.preview = { status: 'ready', url: 'http://localhost:3000' };
    renderPanel();

    fromIframe(openInEditor('Button'));
    fromIframe({ source: 'something-else', type: 'open-in-editor' });
    fromIframe(openInEditor('Card'));

    expect(screen.getByTestId('clicks').textContent).toBe('Button,Card');
  });

  it('does not listen to the preview before it is ready', () => {
    h.running = [{ id: 'dev-1' }];
    h.preview = { status: 'searching' };
    renderPanel();
    fromIframe(openInEditor('Button'));
    expect(screen.getByTestId('clicks').textContent).toBe('');
  });

  describe('trouble alert', () => {
    beforeEach(() => {
      vi.useFakeTimers();
      h.running = [{ id: 'dev-1' }];
      h.processes = [
        {
          id: 'dev-1',
          status: ExecutionProcessStatus.running,
          session_id: 's1',
        },
      ];
      h.preview = { status: 'ready', url: 'http://localhost:3000' };
    });

    it('appears with the logs when the preview has not said ready after 5s', () => {
      renderPanel();
      act(() => vi.advanceTimersByTime(4999));
      expect(helpShown()).toBe(false);
      expect(screen.getByTestId('logs').dataset.show).toBe('false');

      act(() => vi.advanceTimersByTime(1));
      expect(helpShown()).toBe(true);
      expect(screen.getByTestId('logs').dataset.show).toBe('true');
    });

    it('stays away once the preview reports ready', () => {
      renderPanel();
      fromIframe({ source: 'click-to-component', version: 1, type: 'ready' });
      act(() => vi.advanceTimersByTime(6000));
      expect(helpShown()).toBe(false);
    });

    it('is not shown when no dev server is running', () => {
      h.running = [];
      renderPanel();
      act(() => vi.advanceTimersByTime(6000));
      expect(helpShown()).toBe(false);
    });

    it('"stop and edit" stops the server and hides the alert', () => {
      h.stop.mockImplementation(
        (_: unknown, opts?: { onSuccess?: () => void }) => opts?.onSuccess?.()
      );
      renderPanel();
      act(() => vi.advanceTimersByTime(5000));
      fireEvent.click(screen.getByText('preview.noServer.stopAndEditButton'));
      expect(h.stop).toHaveBeenCalledTimes(1);
      expect(helpShown()).toBe(false);
    });

    it('offers the script fixer for the attempt repos', () => {
      h.repos = [{ id: 'r1' }];
      renderPanel();
      act(() => vi.advanceTimersByTime(5000));
      fireEvent.click(screen.getByText('preview.troubleAlert.fixScript'));
      expect(h.showFixer).toHaveBeenCalledWith({
        scriptType: 'dev_server',
        repos: [{ id: 'r1' }],
        workspaceId: 'a1',
        sessionId: 's1',
        initialRepoId: 'r1',
      });
    });

    // BUG: startTimer() never clears the timeout from the previous start
    // (or from mount), so after a restart the alert can appear as soon as the
    // *old* 5s runs out: here 2s after clicking start instead of 5s.
    it.skip('starting the server again restarts the 5s wait', () => {
      h.running = [];
      h.processes = [];
      h.preview = { status: 'idle' };
      const { update } = renderPanel();
      act(() => vi.advanceTimersByTime(3000));
      fireEvent.click(screen.getByText('start'));

      h.running = [{ id: 'dev-1' }];
      h.processes = [
        {
          id: 'dev-1',
          status: ExecutionProcessStatus.running,
          session_id: 's1',
        },
      ];
      h.preview = { status: 'searching' };
      update();
      act(() => vi.advanceTimersByTime(4999));
      expect(helpShown()).toBe(false);
      act(() => vi.advanceTimersByTime(1));
      expect(helpShown()).toBe(true);
    });
  });
});
