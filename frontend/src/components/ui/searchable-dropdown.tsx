import { useCallback, useMemo, useRef, useState } from 'react';
import { Virtuoso, VirtuosoHandle } from 'react-virtuoso';
import { Search } from 'lucide-react';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Input } from '@/components/ui/input';
import { cn } from '@/lib/utils';

type Props<T> = {
  /** Items to display, already in display order */
  items: T[];
  /** Currently selected value (matched against getItemKey) */
  selectedValue: string | null;
  /** Extract unique key from item */
  getItemKey: (item: T) => string;
  /** Extract display label from item */
  getItemLabel: (item: T) => string;
  /** Custom filter predicate (omit for `label.includes(query)`) */
  filterItem?: (item: T, query: string) => boolean;
  /** Secondary text shown right-aligned on each row */
  getItemBadge?: (item: T) => string | undefined;
  onSelect: (item: T) => void;
  /** Trigger element (rendered via Radix's asChild) */
  trigger: React.ReactNode;
  contentClassName?: string;
  placeholder: string;
  emptyMessage: string;
};

/**
 * Legacy-design searchable dropdown: a virtualized, filterable list of items
 * behind an arbitrary trigger. Mirrors the search + keyboard behaviour of
 * `BranchSelector`, but generic over the item type.
 *
 * The new-design UI has its own `ui-new/primitives/SearchableDropdown`; its
 * styles are scoped to `.new-design`, so it renders unstyled (notably with a
 * transparent background) inside the classic UI. Classic-UI callers use this.
 */
export function SearchableDropdown<T>({
  items,
  selectedValue,
  getItemKey,
  getItemLabel,
  filterItem,
  getItemBadge,
  onSelect,
  trigger,
  contentClassName,
  placeholder,
  emptyMessage,
}: Props<T>) {
  const [searchTerm, setSearchTerm] = useState('');
  const [highlightedIndex, setHighlightedIndex] = useState<number | null>(null);
  const [open, setOpen] = useState(false);
  const virtuosoRef = useRef<VirtuosoHandle>(null);

  const filteredItems = useMemo(() => {
    const query = searchTerm.trim().toLowerCase();
    if (!query) return items;
    if (filterItem) return items.filter((item) => filterItem(item, query));
    return items.filter((item) =>
      getItemLabel(item).toLowerCase().includes(query)
    );
  }, [items, searchTerm, filterItem, getItemLabel]);

  // Clamp the highlight to the current result set rather than storing a stale index.
  const safeHighlightedIndex =
    highlightedIndex !== null && highlightedIndex < filteredItems.length
      ? highlightedIndex
      : null;

  const moveHighlight = useCallback(
    (delta: 1 | -1) => {
      if (filteredItems.length === 0) return;
      // With nothing highlighted yet, Down starts at the top and Up at the bottom.
      const start = safeHighlightedIndex ?? (delta === 1 ? -1 : 0);
      const next =
        (start + delta + filteredItems.length) % filteredItems.length;
      setHighlightedIndex(next);
      virtuosoRef.current?.scrollIntoView({ index: next, behavior: 'auto' });
    },
    [filteredItems, safeHighlightedIndex]
  );

  const handleSelect = useCallback(
    (item: T) => {
      onSelect(item);
      setOpen(false);
    },
    [onSelect]
  );

  const attemptSelect = useCallback(() => {
    if (safeHighlightedIndex === null) return;
    const item = filteredItems[safeHighlightedIndex];
    if (!item) return;
    handleSelect(item);
  }, [safeHighlightedIndex, filteredItems, handleSelect]);

  const handleKeyDown = useCallback(
    (e: React.KeyboardEvent) => {
      switch (e.key) {
        case 'ArrowDown':
          e.preventDefault();
          e.stopPropagation();
          moveHighlight(1);
          return;
        case 'ArrowUp':
          e.preventDefault();
          e.stopPropagation();
          moveHighlight(-1);
          return;
        case 'Enter':
          e.preventDefault();
          e.stopPropagation();
          attemptSelect();
          return;
        case 'Escape':
          e.preventDefault();
          e.stopPropagation();
          setOpen(false);
          return;
        case 'Tab':
          return;
        default:
          e.stopPropagation(); // Prevents Radix typeahead from stealing focus
      }
    },
    [moveHighlight, attemptSelect]
  );

  const handleOpenChange = useCallback((next: boolean) => {
    setOpen(next);
    if (!next) {
      setSearchTerm('');
      setHighlightedIndex(null);
    }
  }, []);

  return (
    <DropdownMenu open={open} onOpenChange={handleOpenChange}>
      <DropdownMenuTrigger asChild>{trigger}</DropdownMenuTrigger>
      <DropdownMenuContent className={contentClassName}>
        <div className="p-2">
          <div className="relative">
            <Search className="absolute left-2 top-2.5 h-4 w-4 text-muted-foreground" />
            <Input
              placeholder={placeholder}
              value={searchTerm}
              onChange={(e) => {
                setSearchTerm(e.target.value);
                setHighlightedIndex(null);
              }}
              onKeyDown={handleKeyDown}
              className="pl-8"
            />
          </div>
        </div>
        <DropdownMenuSeparator />
        {filteredItems.length === 0 ? (
          <div className="p-2 text-sm text-muted-foreground text-center">
            {emptyMessage}
          </div>
        ) : (
          <Virtuoso
            ref={virtuosoRef}
            style={{ height: '16rem' }}
            totalCount={filteredItems.length}
            computeItemKey={(idx) => getItemKey(filteredItems[idx]) ?? idx}
            itemContent={(idx) => {
              const item = filteredItems[idx];
              const key = getItemKey(item);
              const badge = getItemBadge?.(item);
              const isSelected = selectedValue === key;
              const isHighlighted = idx === safeHighlightedIndex;
              return (
                <DropdownMenuItem
                  onMouseEnter={() => setHighlightedIndex(idx)}
                  onSelect={() => handleSelect(item)}
                  className={cn(
                    'transition-none',
                    isSelected && 'bg-accent text-accent-foreground',
                    !isSelected && isHighlighted && 'bg-accent/70'
                  )}
                >
                  <div className="flex items-center justify-between w-full gap-2">
                    <span className="truncate flex-1 min-w-0">
                      {getItemLabel(item)}
                    </span>
                    {badge && (
                      <span className="text-xs text-muted-foreground flex-shrink-0">
                        {badge}
                      </span>
                    )}
                  </div>
                </DropdownMenuItem>
              );
            }}
          />
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
