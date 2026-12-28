import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { GitBranch } from 'shared/types';

import BranchSelector from './BranchSelector';

// Radix's menu never opens on a synthetic click in jsdom, and Virtuoso renders
// no rows at jsdom's zero height (see CLAUDE.md). Stub both with plain DOM that
// still honours `open`/`onOpenChange`, so open/close behaviour stays visible.
vi.mock('@/components/ui/dropdown-menu', async () => {
  const { createContext, useContext } = await import('react');
  const Ctx = createContext<{ open: boolean; set: (o: boolean) => void }>({
    open: false,
    set: () => {},
  });
  return {
    DropdownMenu: ({ open, onOpenChange, children }: any) => (
      <Ctx.Provider value={{ open, set: onOpenChange }}>
        {children}
      </Ctx.Provider>
    ),
    DropdownMenuTrigger: ({ children }: any) => {
      const { open, set } = useContext(Ctx);
      return <div onClick={() => set(!open)}>{children}</div>;
    },
    DropdownMenuContent: ({ children }: any) => {
      const { open } = useContext(Ctx);
      return open ? <div data-testid="menu">{children}</div> : null;
    },
    DropdownMenuItem: ({
      children,
      onSelect,
      onMouseEnter,
      className,
      disabled,
    }: any) => (
      <div
        role="menuitem"
        aria-disabled={disabled ? 'true' : undefined}
        className={className}
        onMouseEnter={onMouseEnter}
        onClick={() => !disabled && onSelect?.()}
      >
        {children}
      </div>
    ),
    DropdownMenuSeparator: () => <hr />,
  };
});

vi.mock('react-virtuoso', () => ({
  Virtuoso: ({ totalCount, itemContent }: any) => (
    <div>
      {Array.from({ length: totalCount }, (_, i) => (
        <div key={i}>{itemContent(i)}</div>
      ))}
    </div>
  ),
}));

afterEach(cleanup);

function branch(name: string, extra: Partial<GitBranch> = {}): GitBranch {
  return {
    name,
    is_current: false,
    is_remote: false,
    last_commit_date: new Date(0),
    ...extra,
  };
}

const BRANCHES = [
  branch('main', { is_current: true }),
  branch('feature/login'),
  branch('origin/feature/login', { is_remote: true }),
  branch('fix/typo'),
];

function setup(
  props: Partial<React.ComponentProps<typeof BranchSelector>> = {}
) {
  const onBranchSelect = vi.fn();
  render(
    <BranchSelector
      branches={BRANCHES}
      selectedBranch={null}
      onBranchSelect={onBranchSelect}
      {...props}
    />
  );
  return { onBranchSelect };
}

function open() {
  fireEvent.click(screen.getByRole('button'));
}

function search(): HTMLInputElement {
  return screen.getByPlaceholderText(
    'branchSelector.searchPlaceholder'
  ) as HTMLInputElement;
}

function rows() {
  return screen.queryAllByRole('menuitem');
}

function rowNames() {
  return rows().map((r) => r.querySelector('span')?.textContent);
}

function highlighted() {
  return rows()
    .filter((r) => r.className.includes('ring-2'))
    .map((r) => r.querySelector('span')?.textContent);
}

function key(k: string) {
  fireEvent.keyDown(search(), { key: k });
}

describe('BranchSelector', () => {
  it('shows the selected branch or the placeholder on the trigger', () => {
    setup({ placeholder: 'Pick one' });
    expect(screen.getByRole('button').textContent).toContain('Pick one');
    cleanup();
    setup({ selectedBranch: 'fix/typo' });
    expect(screen.getByRole('button').textContent).toContain('fix/typo');
  });

  it('filters case-insensitively by substring and shows an empty state', () => {
    setup();
    open();
    expect(rowNames()).toEqual([
      'main',
      'feature/login',
      'origin/feature/login',
      'fix/typo',
    ]);

    fireEvent.change(search(), { target: { value: 'LOGIN' } });
    expect(rowNames()).toEqual(['feature/login', 'origin/feature/login']);

    fireEvent.change(search(), { target: { value: '   ' } });
    expect(rows()).toHaveLength(4);

    fireEvent.change(search(), { target: { value: 'nope' } });
    expect(rows()).toHaveLength(0);
    expect(screen.getByTestId('menu').textContent).toContain(
      'branchSelector.empty'
    );
  });

  it('badges the current and remote branches', () => {
    setup();
    open();
    const [main, , remote] = rows();
    expect(main.textContent).toContain('branchSelector.badges.current');
    expect(remote.textContent).toContain('branchSelector.badges.remote');
  });

  it('arrow keys move the highlight and wrap around', () => {
    setup();
    open();
    key('ArrowDown');
    expect(highlighted()).toEqual(['main']);
    key('ArrowUp');
    expect(highlighted()).toEqual(['fix/typo']);
    key('ArrowDown');
    expect(highlighted()).toEqual(['main']);
    key('ArrowDown');
    expect(highlighted()).toEqual(['feature/login']);
  });

  it('Enter selects the highlighted branch, closes and resets the search', () => {
    const { onBranchSelect } = setup();
    open();
    fireEvent.change(search(), { target: { value: 'fix' } });
    key('Enter'); // nothing highlighted yet
    expect(onBranchSelect).not.toHaveBeenCalled();

    key('ArrowDown');
    key('Enter');
    expect(onBranchSelect).toHaveBeenCalledWith('fix/typo');
    expect(screen.queryByTestId('menu')).toBeNull();

    open();
    expect(search().value).toBe('');
    expect(highlighted()).toEqual([]);
  });

  it('skips the current branch when it is excluded', () => {
    const { onBranchSelect } = setup({ excludeCurrentBranch: true });
    open();
    expect(rows()[0].getAttribute('aria-disabled')).toBe('true');

    key('ArrowDown');
    expect(highlighted()).toEqual(['feature/login']);
    key('ArrowUp');
    // Wraps past 'main' to the end rather than landing on it.
    expect(highlighted()).toEqual(['fix/typo']);

    // Hovering onto it and pressing Enter still does not select it.
    fireEvent.mouseEnter(rows()[0]);
    key('Enter');
    fireEvent.click(rows()[0]);
    expect(onBranchSelect).not.toHaveBeenCalled();
  });

  it('highlights nothing when every visible branch is disabled', () => {
    setup({ excludeCurrentBranch: true });
    open();
    fireEvent.change(search(), { target: { value: 'main' } });
    key('ArrowDown');
    expect(highlighted()).toEqual([]);
  });

  it('wraps only the excluded branch in a tooltip trigger', () => {
    setup({ excludeCurrentBranch: true, disabledTooltip: 'Not this one' });
    open();
    // Radix tooltip content mounts on hover only, which jsdom can't drive;
    // the trigger wraps the disabled row in a span an enabled row lacks.
    expect(rows()[0].parentElement?.tagName).toBe('SPAN');
    expect(rows()[1].parentElement?.tagName).toBe('DIV');
  });

  it('clicking a row selects it', () => {
    const { onBranchSelect } = setup();
    open();
    fireEvent.click(rows()[3]);
    expect(onBranchSelect).toHaveBeenCalledWith('fix/typo');
  });

  it('marks the selected branch and hover moves the highlight', () => {
    setup({ selectedBranch: 'feature/login' });
    open();
    expect(rows()[1].className).toContain('bg-accent text-accent-foreground');
    fireEvent.mouseEnter(rows()[3]);
    expect(highlighted()).toEqual(['fix/typo']);
  });

  it('typing resets the highlight', () => {
    setup();
    open();
    key('ArrowDown');
    key('ArrowDown');
    expect(highlighted()).toEqual(['feature/login']);
    fireEvent.change(search(), { target: { value: 'f' } });
    expect(highlighted()).toEqual([]);
  });

  it('Escape closes the menu', () => {
    setup();
    open();
    key('Escape');
    expect(screen.queryByTestId('menu')).toBeNull();
  });
});
