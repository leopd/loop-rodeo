import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: { count?: number }) =>
      opts?.count === undefined ? key : `${key}:${opts.count}`,
  }),
}));

import { BackgroundProcessesNotice } from './BackgroundProcessesNotice';

afterEach(cleanup);

const processes = [
  {
    pid: 300,
    command: `/bin/bash -c source /x.sh && eval 'make e2e' < /dev/null`,
  },
  { pid: 410, command: 'node server.js' },
];

describe('BackgroundProcessesNotice', () => {
  it('renders nothing when no processes are running', () => {
    const { container } = render(
      <BackgroundProcessesNotice
        processes={[]}
        stopping={false}
        onStop={() => {}}
      />
    );
    expect(container.innerHTML).toBe('');
  });

  it('shows the count and lists the commands on demand', () => {
    render(
      <BackgroundProcessesNotice
        processes={processes}
        stopping={false}
        onStop={() => {}}
      />
    );
    const toggle = screen.getByRole('button', {
      name: /followUp.backgroundProcesses:2/,
    });
    expect(screen.queryByText('make e2e')).toBeNull();

    fireEvent.click(toggle);
    expect(toggle.getAttribute('aria-expanded')).toBe('true');
    expect(screen.getByText('make e2e')).toBeTruthy();
    expect(screen.getByText('node server.js')).toBeTruthy();
  });

  it('stops them', () => {
    const onStop = vi.fn();
    render(
      <BackgroundProcessesNotice
        processes={processes}
        stopping={false}
        onStop={onStop}
      />
    );
    fireEvent.click(
      screen.getByRole('button', { name: 'followUp.backgroundProcessesStop' })
    );
    expect(onStop).toHaveBeenCalledTimes(1);
  });

  it('disables Stop while stopping', () => {
    render(
      <BackgroundProcessesNotice
        processes={processes}
        stopping={true}
        onStop={() => {}}
      />
    );
    const button = screen.getByRole('button', {
      name: /followUp.backgroundProcessesStopping/,
    }) as HTMLButtonElement;
    expect(button.disabled).toBe(true);
  });
});
