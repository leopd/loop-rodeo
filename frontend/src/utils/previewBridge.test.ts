import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  ClickToComponentListener,
  listenToClickToComponent,
  type OpenInEditorPayload,
} from './previewBridge';

const listeners: ClickToComponentListener[] = [];
afterEach(() => {
  listeners.splice(0).forEach((l) => l.stop());
});

function make(
  handlers: ConstructorParameters<typeof ClickToComponentListener>[0]
) {
  const l = new ClickToComponentListener(handlers);
  listeners.push(l);
  return l;
}

function receive(data: unknown, source: MessageEventSource | null = null) {
  window.dispatchEvent(new MessageEvent('message', { data, source }));
}

const payload = { selected: { name: 'Button' } } as OpenInEditorPayload;

describe('ClickToComponentListener', () => {
  it('answers ready with enable-button to the sender and reports it', () => {
    const onReady = vi.fn();
    make({ onReady }).start();
    // The iframe's window; jsdom only accepts a real Window as `source`.
    const post = vi.spyOn(window, 'postMessage').mockImplementation(() => {});

    receive(
      { source: 'click-to-component', version: 1, type: 'ready' },
      window
    );

    expect(post).toHaveBeenCalledWith(
      { source: 'click-to-component', version: 1, type: 'enable-button' },
      '*'
    );
    expect(onReady).toHaveBeenCalledTimes(1);
  });

  it('reports ready even when the sender is unknown', () => {
    const onReady = vi.fn();
    make({ onReady }).start();
    receive({ source: 'click-to-component', version: 1, type: 'ready' });
    expect(onReady).toHaveBeenCalledTimes(1);
  });

  it('passes open-in-editor payloads on, and drops ones without a payload', () => {
    const onOpenInEditor = vi.fn();
    make({ onOpenInEditor }).start();

    receive({ source: 'click-to-component', type: 'open-in-editor', payload });
    receive({ source: 'click-to-component', type: 'open-in-editor' });

    expect(onOpenInEditor.mock.calls).toEqual([[payload]]);
  });

  it('ignores messages from anything but click-to-component', () => {
    const handlers = {
      onReady: vi.fn(),
      onOpenInEditor: vi.fn(),
      onUnknownMessage: vi.fn(),
    };
    make(handlers).start();

    receive(null);
    receive('ready');
    receive({ type: 'open-in-editor', payload });
    receive({ source: 'react-devtools', type: 'ready' });

    expect(handlers.onReady).not.toHaveBeenCalled();
    expect(handlers.onOpenInEditor).not.toHaveBeenCalled();
    expect(handlers.onUnknownMessage).not.toHaveBeenCalled();
  });

  it('hands unknown click-to-component messages to onUnknownMessage', () => {
    const onUnknownMessage = vi.fn();
    make({ onUnknownMessage }).start();
    const msg = { source: 'click-to-component', type: 'hover' };
    receive(msg);
    expect(onUnknownMessage).toHaveBeenCalledWith(msg);
  });

  it('listens once however often it is started, and not after stop', () => {
    const onReady = vi.fn();
    const l = make({ onReady });
    l.start();
    l.start();
    receive({ source: 'click-to-component', type: 'ready' });
    expect(onReady).toHaveBeenCalledTimes(1);

    l.stop();
    l.stop();
    receive({ source: 'click-to-component', type: 'ready' });
    expect(onReady).toHaveBeenCalledTimes(1);
  });

  it('setHandlers replaces only the handlers it is given', () => {
    const onReady = vi.fn();
    const first = vi.fn();
    const second = vi.fn();
    const l = make({ onReady, onOpenInEditor: first });
    l.start();
    l.setHandlers({ onOpenInEditor: second });

    receive({ source: 'click-to-component', type: 'ready' });
    receive({ source: 'click-to-component', type: 'open-in-editor', payload });

    expect(onReady).toHaveBeenCalledTimes(1);
    expect(first).not.toHaveBeenCalled();
    expect(second).toHaveBeenCalledWith(payload);
  });

  it('sendToIframe posts to the frame window when it has one', () => {
    const l = make({});
    const post = vi.fn();
    l.sendToIframe(
      { contentWindow: { postMessage: post } } as unknown as HTMLIFrameElement,
      { hi: 1 }
    );
    expect(post).toHaveBeenCalledWith({ hi: 1 }, '*');

    expect(() =>
      l.sendToIframe({ contentWindow: null } as HTMLIFrameElement, {})
    ).not.toThrow();
  });

  it('listenToClickToComponent returns a started listener', () => {
    const onReady = vi.fn();
    const l = listenToClickToComponent({ onReady });
    listeners.push(l);
    receive({ source: 'click-to-component', type: 'ready' });
    expect(onReady).toHaveBeenCalledTimes(1);
  });
});
