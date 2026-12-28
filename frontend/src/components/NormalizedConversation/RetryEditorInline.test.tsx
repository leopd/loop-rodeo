import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ExecutionProcess } from 'shared/types';
import type { WorkspaceWithSession } from '@/types/attempt';

import { RetryEditorInline } from './RetryEditorInline';

vi.mock('react-i18next', async (importOriginal) => ({
  ...(await importOriginal<typeof import('react-i18next')>()),
  useTranslation: () => ({ t: (key: string) => key }),
}));

const h = vi.hoisted(() => ({
  running: false,
  processes: [] as unknown[],
  branchStatus: { ahead: 0 } as unknown,
  mutate: vi.fn(),
  isPending: false,
  retryArgs: null as null | {
    sessionId: string;
    onSuccess: () => void;
    onError: (e: unknown) => void;
  },
  upload: vi.fn(),
  variantSelector: vi.fn(),
  editor: null as null | {
    onCmdEnter?: () => void;
    onPasteFiles?: (f: File[]) => void;
    disabled?: boolean;
  },
}));

vi.mock('@/components/ui/wysiwyg', () => ({
  default: (props: {
    value: string;
    onChange: (v: string) => void;
    onCmdEnter?: () => void;
    onPasteFiles?: (f: File[]) => void;
    disabled?: boolean;
  }) => {
    h.editor = props;
    return (
      <textarea
        aria-label="editor"
        value={props.value}
        disabled={props.disabled}
        onChange={(e) => props.onChange(e.target.value)}
      />
    );
  },
}));
vi.mock('@/contexts/ProjectContext', () => ({
  useProject: () => ({ projectId: 'p1' }),
}));
vi.mock('@/components/tasks/VariantSelector', () => ({
  VariantSelector: (props: {
    selectedVariant: string | null;
    onChange: (v: string | null) => void;
  }) => {
    h.variantSelector(props);
    return (
      <button onClick={() => props.onChange('PLAN')}>
        variant:{String(props.selectedVariant)}
      </button>
    );
  },
}));
vi.mock('@/lib/api', () => ({ imagesApi: { uploadForAttempt: h.upload } }));
vi.mock('@/hooks/useAttemptExecution', () => ({
  useAttemptExecution: () => ({
    isAttemptRunning: h.running,
    attemptData: { processes: h.processes },
  }),
}));
vi.mock('@/hooks/useBranchStatus', () => ({
  useBranchStatus: () => ({ data: h.branchStatus }),
}));
vi.mock('@/components/ConfigProvider', () => ({
  useUserSystem: () => ({ profiles: { CLAUDE_CODE: { DEFAULT: {} } } }),
}));
vi.mock('@/hooks/useRetryProcess', () => ({
  useRetryProcess: (
    sessionId: string,
    onSuccess: () => void,
    onError: (e: unknown) => void
  ) => {
    h.retryArgs = { sessionId, onSuccess, onError };
    return { mutate: h.mutate, isPending: h.isPending };
  },
}));

const agentProcess = (id: string, variant: string | null) =>
  ({
    id,
    executor_action: {
      typ: {
        type: 'CodingAgentFollowUpRequest',
        prompt: 'x',
        executor_profile_id: { executor: 'CLAUDE_CODE', variant },
      },
      next_action: null,
    },
  }) as unknown as ExecutionProcess;

const attempt = (sessionId: string | null = 'sess-1') =>
  ({
    id: 'ws-1',
    session: sessionId ? { id: sessionId, executor: 'CLAUDE_CODE' } : undefined,
  }) as WorkspaceWithSession;

beforeEach(() => {
  h.running = false;
  h.isPending = false;
  h.processes = [agentProcess('proc-1', 'OPUS')];
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

const renderEditor = (
  props: Partial<Parameters<typeof RetryEditorInline>[0]> = {}
) =>
  render(
    <RetryEditorInline
      attempt={attempt()}
      executionProcessId="proc-1"
      initialContent="original prompt"
      {...props}
    />
  );

const send = () =>
  screen.getByRole('button', { name: /buttons\.send/ }) as HTMLButtonElement;
const editor = () => screen.getByLabelText('editor') as HTMLTextAreaElement;

describe('RetryEditorInline', () => {
  it('starts with the original prompt and the retried process variant', () => {
    renderEditor();
    expect(editor().value).toBe('original prompt');
    expect(screen.getByText('variant:OPUS')).toBeTruthy();
    expect(h.retryArgs!.sessionId).toBe('sess-1');
  });

  it('sends the edited message with the process executor and variant', () => {
    renderEditor();
    fireEvent.change(editor(), { target: { value: 'better prompt' } });
    fireEvent.click(send());
    expect(h.mutate).toHaveBeenCalledWith({
      message: 'better prompt',
      executor: 'CLAUDE_CODE',
      variant: 'OPUS',
      executionProcessId: 'proc-1',
      branchStatus: h.branchStatus,
      processes: h.processes,
    });
  });

  it('sends the variant the user picked instead', () => {
    renderEditor();
    fireEvent.click(screen.getByText('variant:OPUS'));
    fireEvent.click(send());
    expect(h.mutate.mock.calls[0][0].variant).toBe('PLAN');
  });

  it('sends on Cmd+Enter', () => {
    renderEditor();
    act(() => h.editor!.onCmdEnter!());
    expect(h.mutate).toHaveBeenCalledTimes(1);
  });

  it.each([
    ['the message is blank', () => {}, '   '],
    ['the attempt is running', () => (h.running = true), 'x'],
    [
      'the retried process is not an agent run',
      () =>
        (h.processes = [
          {
            id: 'proc-1',
            executor_action: null,
          } as unknown as ExecutionProcess,
        ]),
      'x',
    ],
    ['the process is not found', () => (h.processes = []), 'x'],
  ])('cannot send when %s', (_, setup, text) => {
    setup();
    renderEditor({ initialContent: text });
    expect(send().disabled).toBe(true);
    act(() => h.editor!.onCmdEnter!());
    expect(h.mutate).not.toHaveBeenCalled();
  });

  it('cannot send without a session', () => {
    renderEditor({ attempt: attempt(null) });
    expect(send().disabled).toBe(true);
  });

  it('locks the editor and buttons while sending', () => {
    h.isPending = true;
    renderEditor();
    expect(editor().disabled).toBe(true);
    expect(send().disabled).toBe(true);
    expect(
      (
        screen.getByRole('button', {
          name: /buttons\.cancel/,
        }) as HTMLButtonElement
      ).disabled
    ).toBe(true);
    act(() => h.editor!.onCmdEnter!());
    expect(h.mutate).not.toHaveBeenCalled();
  });

  it('calls onCancelled on Cancel and when the retry succeeds', () => {
    const onCancelled = vi.fn();
    renderEditor({ onCancelled });
    fireEvent.click(screen.getByRole('button', { name: /buttons\.cancel/ }));
    expect(onCancelled).toHaveBeenCalledTimes(1);
    act(() => h.retryArgs!.onSuccess());
    expect(onCancelled).toHaveBeenCalledTimes(2);
  });

  it('shows the error when the retry fails, and clears it on resend', () => {
    renderEditor();
    act(() => h.retryArgs!.onError(new Error('branch moved')));
    expect(screen.getByText('branch moved')).toBeTruthy();
    fireEvent.click(send());
    expect(screen.queryByText('branch moved')).toBeNull();
  });

  it('falls back to a generic error message', () => {
    renderEditor();
    act(() => h.retryArgs!.onError({}));
    expect(screen.getByText('Failed to send retry')).toBeTruthy();
  });

  it('appends pasted images as markdown after upload', async () => {
    h.upload.mockResolvedValue({
      original_name: 'shot.png',
      file_path: '.vibe-images/abc.png',
    });
    renderEditor();
    const file = new File(['x'], 'shot.png', { type: 'image/png' });
    await act(async () => {
      await h.editor!.onPasteFiles!([file]);
    });
    expect(h.upload).toHaveBeenCalledWith('ws-1', file);
    expect(editor().value).toBe(
      'original prompt\n\n![shot.png](.vibe-images/abc.png)'
    );
  });

  it('uses the image alone when the message is empty, and survives a failed upload', async () => {
    const err = vi.spyOn(console, 'error').mockImplementation(() => {});
    h.upload
      .mockRejectedValueOnce(new Error('too big'))
      .mockResolvedValueOnce({ original_name: 'b.png', file_path: 'p/b.png' });
    renderEditor({ initialContent: '' });
    await act(async () => {
      await h.editor!.onPasteFiles!([
        new File(['a'], 'a.png', { type: 'image/png' }),
        new File(['b'], 'b.png', { type: 'image/png' }),
      ]);
    });
    expect(editor().value).toBe('![b.png](p/b.png)');
    expect(err).toHaveBeenCalled();
    err.mockRestore();
  });

  it('uploads only images chosen through the attach button', async () => {
    h.upload.mockResolvedValue({
      original_name: 'i.png',
      file_path: 'p/i.png',
    });
    const { container } = renderEditor();
    const input = container.querySelector(
      'input[type="file"]'
    ) as HTMLInputElement;
    const click = vi.spyOn(input, 'click');
    fireEvent.click(screen.getByRole('button', { name: 'Attach image' }));
    expect(click).toHaveBeenCalled();

    const img = new File(['i'], 'i.png', { type: 'image/png' });
    const txt = new File(['t'], 't.txt', { type: 'text/plain' });
    await act(async () => {
      fireEvent.change(input, { target: { files: [img, txt] } });
    });
    expect(h.upload).toHaveBeenCalledTimes(1);
    expect(h.upload).toHaveBeenCalledWith('ws-1', img);
  });

  it('ignores an attach selection with no images', async () => {
    const { container } = renderEditor();
    const input = container.querySelector(
      'input[type="file"]'
    ) as HTMLInputElement;
    await act(async () => {
      fireEvent.change(input, {
        target: { files: [new File(['t'], 't.txt', { type: 'text/plain' })] },
      });
    });
    expect(h.upload).not.toHaveBeenCalled();
  });
});
