import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from 'vitest';
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from '@testing-library/react';
import { WebviewContextMenu } from './ContextMenu';

const bridge = vi.hoisted(() => ({
  readClipboardViaBridge: vi.fn(),
  writeClipboardViaBridge: vi.fn(),
}));
vi.mock('@/vscode/bridge', () => bridge);

// The menu only installs itself inside an iframe (the VS Code webview).
let framed = true;
const realTop = window.top;
beforeAll(() => {
  Object.defineProperty(window, 'top', {
    configurable: true,
    get: () => (framed ? ({} as Window) : realTop),
  });
});

let execCommand: ReturnType<typeof vi.fn>;
beforeEach(() => {
  framed = true;
  bridge.readClipboardViaBridge.mockResolvedValue('');
  bridge.writeClipboardViaBridge.mockResolvedValue(true);
  execCommand = vi.fn().mockReturnValue(true);
  Object.defineProperty(document, 'execCommand', {
    configurable: true,
    value: execCommand,
  });
});

afterEach(() => {
  cleanup();
  document.body.innerHTML = '';
});

function textarea(value: string, start: number, end = start) {
  const ta = document.createElement('textarea');
  ta.value = value;
  document.body.appendChild(ta);
  ta.setSelectionRange(start, end);
  return ta;
}

function openOn(target: Element, x = 10, y = 20) {
  const notCancelled = fireEvent.contextMenu(target, {
    clientX: x,
    clientY: y,
  });
  return { defaultPrevented: !notCancelled };
}

const items = () =>
  screen.queryAllByRole('button').map((b) => b.textContent ?? '');

function menu() {
  return screen.getByText('Copy').parentElement as HTMLDivElement;
}

describe('WebviewContextMenu', () => {
  it('stays out of the way outside VS Code', () => {
    framed = false;
    render(<WebviewContextMenu />);
    const { defaultPrevented } = openOn(document.body);
    expect(defaultPrevented).toBe(false);
    expect(items()).toEqual([]);
  });

  it('replaces the native menu at the click position', () => {
    render(<WebviewContextMenu />);
    const p = document.createElement('p');
    document.body.appendChild(p);

    const { defaultPrevented } = openOn(p, 30, 40);

    expect(defaultPrevented).toBe(true);
    // Read-only content: no Cut or Paste.
    expect(items()).toEqual(['Copy', 'Undo', 'Redo', 'Select All']);
    expect(menu().style.left).toBe('30px');
    expect(menu().style.top).toBe('40px');
  });

  it('offers Cut only with a selection, and neither on a read-only field', () => {
    render(<WebviewContextMenu />);

    openOn(textarea('hello', 1));
    expect(items()).toEqual(['Copy', 'Paste', 'Undo', 'Redo', 'Select All']);

    openOn(textarea('hello', 0, 3));
    expect(items()).toContain('Cut');

    const ro = textarea('hello', 0, 3);
    ro.readOnly = true;
    openOn(ro);
    expect(items()).toEqual(['Copy', 'Undo', 'Redo', 'Select All']);
  });

  it('treats a contentEditable as editable', () => {
    vi.spyOn(window, 'getSelection').mockReturnValue({
      toString: () => 'sel',
    } as Selection);
    render(<WebviewContextMenu />);
    const div = document.createElement('div');
    Object.defineProperty(div, 'isContentEditable', { value: true });
    document.body.appendChild(div);

    openOn(div);
    expect(items()).toEqual([
      'Copy',
      'Cut',
      'Paste',
      'Undo',
      'Redo',
      'Select All',
    ]);
  });

  it('keeps the menu inside the viewport', async () => {
    vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockReturnValue(160);
    vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockReturnValue(200);
    render(<WebviewContextMenu />);
    openOn(document.body, window.innerWidth - 10, window.innerHeight - 10);

    await waitFor(() =>
      expect(menu().style.left).toBe(`${window.innerWidth - 164}px`)
    );
    expect(menu().style.top).toBe(`${window.innerHeight - 204}px`);
  });

  it('closes on an outside click or when the window loses focus', () => {
    render(<WebviewContextMenu />);
    openOn(document.body);
    fireEvent.click(document.body);
    expect(items()).toEqual([]);

    openOn(document.body);
    act(() => {
      window.dispatchEvent(new Event('blur'));
    });
    expect(items()).toEqual([]);
  });

  it('Copy writes the field selection to the clipboard and closes', async () => {
    render(<WebviewContextMenu />);
    openOn(textarea('hello world', 6, 11));
    fireEvent.click(screen.getByText('Copy'));

    await waitFor(() =>
      expect(bridge.writeClipboardViaBridge).toHaveBeenCalledWith('world')
    );
    expect(items()).toEqual([]);
  });

  it('Copy falls back to the page selection, then to execCommand', async () => {
    const sel = vi
      .spyOn(window, 'getSelection')
      .mockReturnValue({ toString: () => 'page text' } as Selection);
    render(<WebviewContextMenu />);
    openOn(document.body);
    fireEvent.click(screen.getByText('Copy'));
    await waitFor(() =>
      expect(bridge.writeClipboardViaBridge).toHaveBeenCalledWith('page text')
    );
    expect(execCommand).not.toHaveBeenCalled();

    sel.mockReturnValue({ toString: () => '' } as Selection);
    openOn(document.body);
    fireEvent.click(screen.getByText('Copy'));
    await waitFor(() => expect(execCommand).toHaveBeenCalledWith('copy'));
  });

  it('Cut removes the selection from a field and copies it', async () => {
    render(<WebviewContextMenu />);
    const ta = textarea('hello world', 5, 11);
    const onInput = vi.fn();
    ta.addEventListener('input', onInput);

    openOn(ta);
    fireEvent.click(screen.getByText('Cut'));

    await waitFor(() => expect(ta.value).toBe('hello'));
    expect(bridge.writeClipboardViaBridge).toHaveBeenCalledWith(' world');
    expect(ta.selectionStart).toBe(5);
    expect(onInput).toHaveBeenCalledTimes(1);
  });

  it('Cut in a contentEditable copies then deletes the selection', async () => {
    vi.spyOn(window, 'getSelection').mockReturnValue({
      toString: () => 'gone',
    } as Selection);
    render(<WebviewContextMenu />);
    const div = document.createElement('div');
    Object.defineProperty(div, 'isContentEditable', { value: true });
    document.body.appendChild(div);

    openOn(div);
    fireEvent.click(screen.getByText('Cut'));

    await waitFor(() => expect(execCommand).toHaveBeenCalledWith('delete'));
    expect(bridge.writeClipboardViaBridge).toHaveBeenCalledWith('gone');
  });

  it('Paste inserts clipboard text at the caret', async () => {
    bridge.readClipboardViaBridge.mockResolvedValue('big ');
    render(<WebviewContextMenu />);
    const ta = textarea('a cat', 2);

    openOn(ta);
    fireEvent.click(screen.getByText('Paste'));

    await waitFor(() => expect(ta.value).toBe('a big cat'));
    expect(ta.selectionStart).toBe(6);
    expect(document.activeElement).toBe(ta);
  });

  it('Paste into a contentEditable goes through insertText', async () => {
    bridge.readClipboardViaBridge.mockResolvedValue('hi');
    render(<WebviewContextMenu />);
    const div = document.createElement('div');
    Object.defineProperty(div, 'isContentEditable', { value: true });
    document.body.appendChild(div);

    openOn(div);
    fireEvent.click(screen.getByText('Paste'));

    await waitFor(() =>
      expect(execCommand).toHaveBeenCalledWith('insertText', false, 'hi')
    );
  });

  it('Undo, Redo and Select All run the matching editing command', () => {
    render(<WebviewContextMenu />);
    for (const label of ['Undo', 'Redo', 'Select All']) {
      openOn(document.body);
      fireEvent.click(screen.getByText(label));
      expect(items()).toEqual([]);
    }
    expect(execCommand.mock.calls).toEqual([['undo'], ['redo'], ['selectAll']]);
  });
});
