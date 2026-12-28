import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from 'vitest';

// The bridge installs its keyboard handlers at import time, and only when it
// thinks it is inside an iframe (`window.self !== window.top`). jsdom is a
// top-level window, so pretend to be framed before importing it. Vitest
// isolates each test file, so this doesn't leak.
let framed = true;
const realTop = window.top;
const fakeTop = {} as Window;

type Bridge = typeof import('./bridge');
let bridge: Bridge;

beforeAll(async () => {
  Object.defineProperty(window, 'top', {
    configurable: true,
    get: () => (framed ? fakeTop : realTop),
  });
  bridge = await import('./bridge');
});

let posted: unknown[];
let clipboard: {
  writeText: ReturnType<typeof vi.fn>;
  readText: ReturnType<typeof vi.fn>;
};
let execCommand: ReturnType<typeof vi.fn>;

beforeEach(() => {
  framed = true;
  posted = [];
  // window.parent is window itself in jsdom; record instead of delivering, so
  // the bridge's own message listener doesn't see its outgoing messages.
  vi.spyOn(window, 'postMessage').mockImplementation((msg: unknown) => {
    posted.push(msg);
  });
  clipboard = {
    writeText: vi.fn().mockResolvedValue(undefined),
    readText: vi.fn().mockResolvedValue(''),
  };
  Object.defineProperty(navigator, 'clipboard', {
    configurable: true,
    value: clipboard,
  });
  execCommand = vi.fn().mockReturnValue(true);
  Object.defineProperty(document, 'execCommand', {
    configurable: true,
    value: execCommand,
  });
});

afterEach(() => {
  document.body.innerHTML = '';
  vi.useRealTimers();
});

const flush = () => new Promise((r) => setTimeout(r, 0));

function receive(data: unknown) {
  window.dispatchEvent(new MessageEvent('message', { data }));
}

function focusedTextarea(value = '', start?: number, end?: number) {
  const ta = document.createElement('textarea');
  document.body.appendChild(ta);
  ta.value = value;
  ta.focus();
  ta.setSelectionRange(start ?? value.length, end ?? start ?? value.length);
  return ta;
}

function keydown(init: KeyboardEventInit, target: EventTarget = window) {
  const e = new KeyboardEvent('keydown', {
    bubbles: true,
    cancelable: true,
    ...init,
  });
  target.dispatchEvent(e);
  return e;
}

const postedOfType = (type: string) =>
  posted.filter((m) => (m as { type: string }).type === type);

describe('inIframe', () => {
  it('compares window.self with window.top', () => {
    expect(bridge.inIframe()).toBe(true);
    framed = false;
    expect(bridge.inIframe()).toBe(false);
  });
});

describe('openFileInVSCode', () => {
  it('asks the extension to open the file, as a diff by default', () => {
    bridge.openFileInVSCode('src/a.ts', { lineNumber: 12 });
    bridge.openFileInVSCode('src/b.ts', { openAsDiff: false });
    expect(posted).toEqual([
      {
        type: 'VIBE_OPEN_FILE',
        filePath: 'src/a.ts',
        lineNumber: 12,
        openAsDiff: true,
      },
      {
        type: 'VIBE_OPEN_FILE',
        filePath: 'src/b.ts',
        lineNumber: undefined,
        openAsDiff: false,
      },
    ]);
  });

  it('does nothing outside VS Code', () => {
    framed = false;
    bridge.openFileInVSCode('src/a.ts');
    expect(posted).toEqual([]);
  });
});

describe('clipboard fallbacks through the parent webview', () => {
  it('writeClipboardViaBridge uses navigator.clipboard when it works', async () => {
    await expect(bridge.writeClipboardViaBridge('hi')).resolves.toBe(true);
    expect(clipboard.writeText).toHaveBeenCalledWith('hi');
    expect(posted).toEqual([]);
  });

  it('writeClipboardViaBridge asks the extension when the clipboard is blocked', async () => {
    clipboard.writeText.mockRejectedValue(new Error('denied'));
    await expect(bridge.writeClipboardViaBridge('hi')).resolves.toBe(false);
    expect(posted).toEqual([
      { type: 'vscode-iframe-clipboard-copy', text: 'hi' },
    ]);
  });

  it('readClipboardViaBridge resolves with the reply that carries its request id', async () => {
    clipboard.readText.mockRejectedValue(new Error('denied'));
    let result: string | undefined;
    const p = bridge.readClipboardViaBridge().then((t) => (result = t));
    await flush();

    const [req] = postedOfType('vscode-iframe-clipboard-paste-request') as {
      requestId: string;
    }[];
    expect(req.requestId).toBeTruthy();

    // Foreign and mismatched messages are ignored.
    receive('not an object');
    receive(null);
    receive({
      type: 'vscode-iframe-clipboard-paste-result',
      requestId: 'someone-else',
      text: 'wrong',
    });
    await flush();
    expect(result).toBeUndefined();

    receive({
      type: 'vscode-iframe-clipboard-paste-result',
      requestId: req.requestId,
      text: 'from vscode',
    });
    await p;
    expect(result).toBe('from vscode');
  });

  it('readClipboardViaBridge prefers navigator.clipboard', async () => {
    clipboard.readText.mockResolvedValue('local');
    await expect(bridge.readClipboardViaBridge()).resolves.toBe('local');
    expect(posted).toEqual([]);
  });
});

describe('VIBE_ADD_TO_INPUT', () => {
  it('inserts text at the caret of the focused input and fires input', () => {
    const ta = focusedTextarea('hello world', 5);
    const onInput = vi.fn();
    ta.addEventListener('input', onInput);

    receive({ type: 'VIBE_ADD_TO_INPUT', text: ', there' });

    expect(ta.value).toBe('hello, there world');
    expect(ta.selectionStart).toBe(12);
    expect(onInput).toHaveBeenCalledTimes(1);
    expect((onInput.mock.calls[0][0] as InputEvent).inputType).toBe(
      'insertFromPaste'
    );
  });

  it('falls back to the first text field when nothing is focused', () => {
    const cb = document.createElement('input');
    cb.type = 'checkbox';
    const input = document.createElement('input');
    input.value = 'a';
    document.body.append(cb, input);

    receive({ type: 'VIBE_ADD_TO_INPUT', text: 'b' });
    expect(input.value).toBe('ab');
  });

  it('ignores messages without string text', () => {
    const ta = focusedTextarea('x');
    receive({ type: 'VIBE_ADD_TO_INPUT', text: 42 });
    receive({ type: 'VIBE_ADD_TO_INPUT' });
    expect(ta.value).toBe('x');
  });

  it('queues text until an input appears, then inserts it in order', () => {
    // Fake only the retry interval: jsdom queues its own timeouts for
    // selection events.
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] });
    const baseline = vi.getTimerCount();
    receive({ type: 'VIBE_ADD_TO_INPUT', text: 'one ' });
    receive({ type: 'VIBE_ADD_TO_INPUT', text: 'two' });
    vi.advanceTimersByTime(300);

    const ta = document.createElement('textarea');
    document.body.appendChild(ta);
    vi.advanceTimersByTime(100);
    expect(ta.value).toBe('one two');

    // The retry timer stopped once the queue drained.
    expect(vi.getTimerCount()).toBe(baseline);
  });

  it('gives up waiting after 15 attempts', () => {
    // Fake only the retry interval: jsdom queues its own timeouts for
    // selection events.
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] });
    const baseline = vi.getTimerCount();
    receive({ type: 'VIBE_ADD_TO_INPUT', text: 'lost?' });
    expect(vi.getTimerCount()).toBe(baseline + 1);
    vi.advanceTimersByTime(1500);
    expect(vi.getTimerCount()).toBe(baseline);

    // The queued text is kept and delivered with the next add once an
    // input exists.
    const ta = focusedTextarea('');
    receive({ type: 'VIBE_ADD_TO_INPUT', text: '!' });
    expect(ta.value).toBe('!');
  });
});

describe('keyboard bridge', () => {
  it('forwards ordinary keys to the extension with a serialisable payload', () => {
    keydown({ key: 'p', code: 'KeyP', ctrlKey: true, shiftKey: true });
    window.dispatchEvent(new KeyboardEvent('keyup', { key: 'p' }));
    window.dispatchEvent(new KeyboardEvent('keypress', { key: 'p' }));

    expect(posted).toEqual([
      {
        type: 'vscode-iframe-keydown',
        event: {
          key: 'p',
          code: 'KeyP',
          altKey: false,
          ctrlKey: true,
          shiftKey: true,
          metaKey: false,
          repeat: false,
          isComposing: false,
          location: 0,
        },
      },
      expect.objectContaining({ type: 'vscode-iframe-keyup' }),
      expect.objectContaining({ type: 'vscode-iframe-keypress' }),
    ]);
  });

  // BUG: the handlers are registered in the capture phase on both `window`
  // and `document`. A key pressed in the page targets an element, so its
  // path runs through window *and* document and every forwarded key is
  // posted to the extension twice. Unless the extension dedupes, a toggle
  // shortcut (e.g. Ctrl+B) fires twice and cancels itself out.
  it.skip('forwards a key pressed on an element only once', () => {
    const btn = document.createElement('button');
    document.body.appendChild(btn);
    keydown({ key: 'b', ctrlKey: true }, btn);
    expect(postedOfType('vscode-iframe-keydown')).toHaveLength(1);
  });

  it('copies the input selection itself on Ctrl+C instead of forwarding', async () => {
    focusedTextarea('hello world', 6, 11);
    const e = keydown({ key: 'c', ctrlKey: true });
    await flush();

    expect(e.defaultPrevented).toBe(true);
    expect(clipboard.writeText).toHaveBeenCalledWith('world');
    expect(posted).toEqual([]);
  });

  it('asks the extension to copy when both clipboard paths fail', async () => {
    clipboard.writeText.mockRejectedValue(new Error('denied'));
    execCommand.mockReturnValue(false);
    focusedTextarea('hello world', 0, 5);
    keydown({ key: 'c', ctrlKey: true });
    await flush();

    expect(execCommand).toHaveBeenCalledWith('copy');
    expect(posted).toEqual([
      { type: 'vscode-iframe-clipboard-copy', text: 'hello' },
    ]);
  });

  it('forwards Ctrl+C when nothing is selected', async () => {
    focusedTextarea('hello', 2);
    const e = keydown({ key: 'c', ctrlKey: true });
    await flush();

    expect(e.defaultPrevented).toBe(false);
    expect(clipboard.writeText).not.toHaveBeenCalled();
    expect(postedOfType('vscode-iframe-keydown')).not.toHaveLength(0);
  });

  it('cuts the selection out of the focused input on Ctrl+X', async () => {
    const ta = focusedTextarea('hello world', 5, 11);
    const inputs: string[] = [];
    ta.addEventListener('input', (ev) =>
      inputs.push((ev as InputEvent).inputType)
    );
    const onChange = vi.fn();
    ta.addEventListener('change', onChange);

    keydown({ key: 'x', ctrlKey: true });
    await flush();

    expect(ta.value).toBe('hello');
    expect(clipboard.writeText).toHaveBeenCalledWith(' world');
    expect(inputs).toEqual(['deleteByCut']);
    expect(onChange).toHaveBeenCalledTimes(1);
    expect(posted).toEqual([]);
  });

  it('pastes clipboard text at the caret on Ctrl+V', async () => {
    clipboard.readText.mockResolvedValue('big ');
    const ta = focusedTextarea('a cat', 2);
    keydown({ key: 'v', ctrlKey: true });
    await flush();

    expect(ta.value).toBe('a big cat');
    expect(posted).toEqual([]);
  });

  it('asks the extension for the clipboard when the local read is empty', async () => {
    const ta = focusedTextarea('', 0);
    keydown({ key: 'v', ctrlKey: true });
    await flush();

    const [req] = postedOfType('vscode-iframe-clipboard-paste-request') as {
      requestId: string;
    }[];
    receive({
      type: 'vscode-iframe-clipboard-paste-result',
      requestId: req.requestId,
      text: 'pasted',
    });
    await flush();
    expect(ta.value).toBe('pasted');
  });

  it('forwards Ctrl+V when focus is not in an editable', async () => {
    keydown({ key: 'v', ctrlKey: true });
    await flush();
    expect(clipboard.readText).not.toHaveBeenCalled();
    expect(postedOfType('vscode-iframe-keydown')).toHaveLength(1);
  });

  it('runs undo and redo locally (Ctrl+Z / Ctrl+Y off macOS)', async () => {
    const z = keydown({ key: 'z', ctrlKey: true });
    const y = keydown({ key: 'y', ctrlKey: true });
    // Cmd+Shift+Z is the macOS redo; off macOS it is just forwarded.
    keydown({ key: 'z', ctrlKey: true, shiftKey: true });
    await flush();

    expect(z.defaultPrevented && y.defaultPrevented).toBe(true);
    expect(execCommand.mock.calls).toEqual([['undo'], ['redo']]);
    expect(postedOfType('vscode-iframe-keydown')).toHaveLength(1);
  });

  it('uses Cmd instead of Ctrl on macOS', async () => {
    vi.spyOn(navigator, 'platform', 'get').mockReturnValue('MacIntel');
    keydown({ key: 'z', metaKey: true });
    keydown({ key: 'z', metaKey: true, shiftKey: true });
    // Ctrl+Z on a Mac is not undo.
    keydown({ key: 'z', ctrlKey: true });
    await flush();

    expect(execCommand.mock.calls).toEqual([['undo'], ['redo']]);
    expect(postedOfType('vscode-iframe-keydown')).toHaveLength(1);
  });
});
