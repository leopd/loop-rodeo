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

const now = new Date('2026-12-10T12:00:00Z');
const trainCommand =
  'python train.py --config configs/vit-large.yaml --epochs 300 --batch-size 512 --resume checkpoints/run-17/latest.pt --log-dir runs/vit-large-17';
const processes = [
  {
    pid: 300,
    command: `/bin/bash -c source /x.sh && eval 'make e2e' < /dev/null`,
    started_at: '2026-12-10T11:48:00Z',
  },
  {
    pid: 410,
    command: trainCommand,
    started_at: '2026-12-08T07:30:00Z',
  },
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
        now={now}
      />
    );
    const toggle = screen.getByRole('button', {
      name: /followUp.backgroundProcesses:2/,
    });
    expect(screen.queryByText('make e2e')).toBeNull();

    fireEvent.click(toggle);
    expect(toggle.getAttribute('aria-expanded')).toBe('true');
    expect(screen.getByText('make e2e')).toBeTruthy();
  });

  // A job that should have finished hours ago has to stand out without
  // opening anything.
  it('shows how long the oldest process has been running', () => {
    render(
      <BackgroundProcessesNotice
        processes={processes}
        stopping={false}
        onStop={() => {}}
        now={now}
      />
    );
    expect(screen.getByTestId('background-processes-longest').textContent).toBe(
      '2d 4h'
    );
  });

  it('lists each command in full, with its own running time', () => {
    render(
      <BackgroundProcessesNotice
        processes={processes}
        stopping={false}
        onStop={() => {}}
        now={now}
      />
    );
    fireEvent.click(
      screen.getByRole('button', { name: /followUp.backgroundProcesses:2/ })
    );
    const rows = screen.getAllByRole('listitem').map((li) => li.textContent);
    expect(rows).toEqual(['12mmake e2e', `2d 4h${trainCommand}`]);
  });

  it('stops them', () => {
    const onStop = vi.fn();
    render(
      <BackgroundProcessesNotice
        processes={processes}
        stopping={false}
        onStop={onStop}
        now={now}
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
        now={now}
      />
    );
    const button = screen.getByRole('button', {
      name: /followUp.backgroundProcessesStopping/,
    }) as HTMLButtonElement;
    expect(button.disabled).toBe(true);
  });
});
