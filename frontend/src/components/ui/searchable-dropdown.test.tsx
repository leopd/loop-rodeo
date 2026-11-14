import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { SearchableDropdown } from './searchable-dropdown';

// Radix's menu and Virtuoso both need real layout: in jsdom the menu never
// opens on a synthetic click and Virtuoso measures zero height, so no rows
// render. Stub both down to plain DOM — what's under test here is this
// module's own filtering, selection and keyboard logic.
vi.mock('@/components/ui/dropdown-menu', () => ({
  DropdownMenu: ({ children }: any) => <div>{children}</div>,
  DropdownMenuTrigger: ({ children }: any) => <div>{children}</div>,
  DropdownMenuContent: ({ children, className }: any) => (
    <div data-testid="content" className={className}>
      {children}
    </div>
  ),
  DropdownMenuItem: ({ children, onSelect, onMouseEnter, className }: any) => (
    <div
      role="menuitem"
      className={className}
      onMouseEnter={onMouseEnter}
      onClick={() => onSelect?.()}
    >
      {children}
    </div>
  ),
  DropdownMenuSeparator: () => <hr />,
}));

vi.mock('react-virtuoso', () => ({
  Virtuoso: ({ totalCount, itemContent }: any) => (
    <div>
      {Array.from({ length: totalCount }, (_, i) => (
        <div key={i}>{itemContent(i)}</div>
      ))}
    </div>
  ),
}));

type Item = { id: string; name: string; group?: string };

const items: Item[] = [
  { id: 'a', name: 'Alpha', group: 'first' },
  { id: 'b', name: 'Beta', group: 'second' },
  { id: 'c', name: 'Gamma' },
];

function setup(overrides: Partial<Parameters<typeof renderIt>[0]> = {}) {
  return renderIt({ onSelect: vi.fn(), ...overrides });
}

function renderIt(props: {
  onSelect: (item: Item) => void;
  filterItem?: (item: Item, query: string) => boolean;
  getItemBadge?: (item: Item) => string | undefined;
  selectedValue?: string | null;
}) {
  const { onSelect, filterItem, getItemBadge, selectedValue = null } = props;
  render(
    <SearchableDropdown<Item>
      items={items}
      selectedValue={selectedValue}
      getItemKey={(item) => item.id}
      getItemLabel={(item) => item.name}
      filterItem={filterItem}
      getItemBadge={getItemBadge}
      onSelect={onSelect}
      trigger={<button>open</button>}
      placeholder="Search things"
      emptyMessage="Nothing here"
    />
  );
  return { onSelect };
}

function rows() {
  return screen.queryAllByRole('menuitem').map((el) => el.textContent);
}

function search() {
  return screen.getByPlaceholderText('Search things');
}

afterEach(cleanup);

describe('SearchableDropdown', () => {
  it('renders every item on a solid popover surface', () => {
    setup();
    expect(rows()).toEqual(['Alpha', 'Beta', 'Gamma']);
    // The legacy dropdown content supplies the background; assert the content
    // element is the legacy one rather than a new-design `bg-panel` surface.
    expect(screen.getByTestId('content').className ?? '').not.toContain(
      'bg-panel'
    );
  });

  it('filters on the label by default', () => {
    setup();
    fireEvent.change(search(), { target: { value: 'ta' } });
    expect(rows()).toEqual(['Beta']);
  });

  it('uses a custom filter predicate when given one', () => {
    setup({
      filterItem: (item, query) => item.group?.includes(query) ?? false,
    });
    fireEvent.change(search(), { target: { value: 'second' } });
    expect(rows()).toEqual(['Beta']);
  });

  it('lowercases the query before handing it to the predicate', () => {
    const filterItem = vi.fn().mockReturnValue(true);
    setup({ filterItem });
    fireEvent.change(search(), { target: { value: '  SeCond ' } });
    expect(filterItem).toHaveBeenCalledWith(items[0], 'second');
  });

  it('shows the empty message when nothing matches', () => {
    setup();
    fireEvent.change(search(), { target: { value: 'zzz' } });
    expect(rows()).toEqual([]);
    expect(screen.getByText('Nothing here')).toBeTruthy();
  });

  it('reports the clicked item', () => {
    const { onSelect } = setup();
    fireEvent.click(screen.getAllByRole('menuitem')[1]);
    expect(onSelect).toHaveBeenCalledWith(items[1]);
  });

  it('selects the highlighted item on Enter', () => {
    const { onSelect } = setup();
    fireEvent.keyDown(search(), { key: 'ArrowDown' });
    fireEvent.keyDown(search(), { key: 'ArrowDown' });
    fireEvent.keyDown(search(), { key: 'Enter' });
    expect(onSelect).toHaveBeenCalledWith(items[1]);
  });

  it('wraps the highlight backwards from the top', () => {
    const { onSelect } = setup();
    fireEvent.keyDown(search(), { key: 'ArrowUp' });
    fireEvent.keyDown(search(), { key: 'Enter' });
    expect(onSelect).toHaveBeenCalledWith(items[2]);
  });

  it('ignores Enter while nothing is highlighted', () => {
    const { onSelect } = setup();
    fireEvent.keyDown(search(), { key: 'Enter' });
    expect(onSelect).not.toHaveBeenCalled();
  });

  it('clears the highlight when the query changes', () => {
    const { onSelect } = setup();
    fireEvent.keyDown(search(), { key: 'ArrowDown' });
    fireEvent.keyDown(search(), { key: 'ArrowDown' });
    fireEvent.keyDown(search(), { key: 'ArrowDown' }); // Gamma
    fireEvent.change(search(), { target: { value: 'Alpha' } });
    fireEvent.keyDown(search(), { key: 'Enter' });
    expect(onSelect).not.toHaveBeenCalled();
  });

  it('renders badges and marks the selected row', () => {
    setup({ getItemBadge: (item) => item.group, selectedValue: 'b' });
    expect(rows()).toEqual(['Alphafirst', 'Betasecond', 'Gamma']);
    const selected = screen.getAllByRole('menuitem')[1];
    expect(selected.className).toContain('bg-accent');
  });
});
