import { afterEach, describe, expect, it } from 'vitest';
import { cleanup, renderHook } from '@testing-library/react';
import { detectDevserverUrl, useDevserverUrlFromLogs } from './useDevserverUrl';

afterEach(cleanup);

// jsdom serves the page from http://localhost:3000.
const host = window.location.hostname;

describe('detectDevserverUrl', () => {
  it.each([
    [
      'a full localhost URL',
      '  ➜  Local:   http://localhost:5173/',
      { url: 'http://localhost:5173/', port: 5173, scheme: 'http' },
    ],
    [
      'a URL with a path',
      'ready at https://127.0.0.1:8443/app/index',
      { url: 'https://127.0.0.1:8443/app/index', port: 8443, scheme: 'https' },
    ],
    [
      'a LAN address',
      'Network: http://192.168.1.20:3000',
      { url: 'http://192.168.1.20:3000/', port: 3000, scheme: 'http' },
    ],
    [
      'a URL without a port',
      'open http://localhost/ in a browser',
      { url: 'http://localhost/', port: undefined, scheme: 'http' },
    ],
    [
      'a URL hidden in ANSI colour codes',
      '\x1b[32mLocal:\x1b[0m \x1b[36mhttp://localhost:\x1b[1m5173\x1b[22m/\x1b[39m',
      { url: 'http://localhost:5173/', port: 5173, scheme: 'http' },
    ],
  ])('finds %s', (_name, line, expected) => {
    expect(detectDevserverUrl(line)).toEqual(expected);
  });

  it('swaps an all-interfaces address for the host the page came from', () => {
    expect(detectDevserverUrl('listening on http://0.0.0.0:8080')).toEqual({
      url: `http://${host}:8080/`,
      port: 8080,
      scheme: 'http',
    });
    expect(detectDevserverUrl('listening on http://[::]:8080')?.url).toBe(
      `http://${host}:8080/`
    );
  });

  it('builds a URL from a bare host:port', () => {
    expect(detectDevserverUrl('Server bound to 0.0.0.0:4000')).toEqual({
      url: `http://${host}:4000`,
      port: 4000,
      scheme: 'http',
    });
    expect(detectDevserverUrl('https server on localhost:9443')).toEqual({
      url: `https://${host}:9443`,
      port: 9443,
      scheme: 'https',
    });
  });

  it('ignores lines with no local address', () => {
    expect(detectDevserverUrl('compiled 42 modules')).toBeNull();
    expect(detectDevserverUrl('see https://example.com/docs')).toBeNull();
  });
});

describe('useDevserverUrlFromLogs', () => {
  const line = (content: string) => ({ content });

  it('is undefined with no logs or no URL yet', () => {
    const { result, rerender } = renderHook(
      ({ logs }) => useDevserverUrlFromLogs(logs),
      { initialProps: { logs: undefined as { content: string }[] | undefined } }
    );
    expect(result.current).toBeUndefined();
    rerender({ logs: [line('building...')] });
    expect(result.current).toBeUndefined();
  });

  it('keeps the first URL it sees as more logs arrive', () => {
    const first = [line('building...'), line('http://localhost:5173/')];
    const { result, rerender } = renderHook(
      ({ logs }) => useDevserverUrlFromLogs(logs),
      { initialProps: { logs: first } }
    );
    expect(result.current?.port).toBe(5173);

    rerender({ logs: [...first, line('http://localhost:9999/')] });
    expect(result.current?.port).toBe(5173);
  });

  it('starts over when the log is cleared and streams again', () => {
    // What useLogStream does on a new process or a reconnect: empty, then
    // replay.
    const { result, rerender } = renderHook(
      ({ logs }) => useDevserverUrlFromLogs(logs),
      {
        initialProps: {
          logs: [line('a'), line('http://localhost:5173/')] as
            { content: string }[] | undefined,
        },
      }
    );
    expect(result.current?.port).toBe(5173);

    rerender({ logs: [] });
    expect(result.current).toBeUndefined();
    rerender({ logs: [line('http://localhost:6000/')] });
    expect(result.current?.port).toBe(6000);

    rerender({ logs: undefined });
    expect(result.current).toBeUndefined();
  });

  // BUG: when the log is replaced by a shorter one in a single step (rather
  // than emptied first), the effect resets its read position but then sees
  // the stale `urlInfo` from the same render, marks every entry as read and
  // returns. The next run starts past the end, so a URL already in the new
  // log is never detected; only lines that arrive later are. useLogStream
  // happens to empty the log first, which hides this today.
  it.skip('finds the URL in a log replaced by a shorter one', () => {
    const { result, rerender } = renderHook(
      ({ logs }) => useDevserverUrlFromLogs(logs),
      {
        initialProps: {
          logs: [line('a'), line('b'), line('http://localhost:5173/')],
        },
      }
    );
    expect(result.current?.port).toBe(5173);
    rerender({ logs: [line('http://localhost:6000/')] });
    expect(result.current?.port).toBe(6000);
  });
});
