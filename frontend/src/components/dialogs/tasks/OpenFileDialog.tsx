import { useEffect, useMemo, useState } from 'react';
import NiceModal, { useModal } from '@ebay/nice-modal-react';
import { useQuery } from '@tanstack/react-query';
import { useTranslation } from 'react-i18next';
import { defineModal } from '@/lib/modals';
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { attemptsApi } from '@/lib/api';
import { cn } from '@/lib/utils';
import { quickOpenItems } from '@/utils/fileViewer';

export interface OpenFileDialogProps {
  attemptId: string;
}

const SEARCH_DELAY_MS = 150;

/**
 * Quick-open: find a file in the attempt's worktree by name and open it in a
 * new tab, rendered if it is Markdown. See docs/design/file-viewer.md.
 */
const OpenFileDialogImpl = NiceModal.create<OpenFileDialogProps>(
  ({ attemptId }) => {
    const modal = useModal();
    const { t } = useTranslation('tasks');
    const [query, setQuery] = useState('');
    const [debounced, setDebounced] = useState('');
    const [selected, setSelected] = useState(0);

    useEffect(() => {
      const timer = setTimeout(() => setDebounced(query), SEARCH_DELAY_MS);
      return () => clearTimeout(timer);
    }, [query]);

    const { data: results = [], isFetching } = useQuery({
      queryKey: ['attemptFileSearch', attemptId, debounced.trim()],
      queryFn: ({ signal }) =>
        attemptsApi.searchFiles(attemptId, debounced.trim(), signal),
      enabled: debounced.trim().length > 0,
      placeholderData: (previous) => previous,
    });

    const items = useMemo(
      () =>
        debounced.trim() ? quickOpenItems(attemptId, debounced, results) : [],
      [attemptId, debounced, results]
    );
    const active = Math.min(selected, Math.max(items.length - 1, 0));

    const close = () => modal.hide();
    const openItem = (url: string) => {
      window.open(url, '_blank', 'noopener,noreferrer');
      close();
    };

    const onKeyDown = (e: React.KeyboardEvent) => {
      if (e.key === 'ArrowDown') {
        e.preventDefault();
        setSelected(Math.min(active + 1, items.length - 1));
      } else if (e.key === 'ArrowUp') {
        e.preventDefault();
        setSelected(Math.max(active - 1, 0));
      } else if (e.key === 'Enter' && items[active]) {
        e.preventDefault();
        openItem(items[active].url);
      }
    };

    return (
      <Dialog open={modal.visible} onOpenChange={(open) => !open && close()}>
        <DialogContent className="max-w-2xl">
          <DialogHeader>
            <DialogTitle>{t('openFileDialog.title')}</DialogTitle>
          </DialogHeader>
          <Input
            autoFocus
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setSelected(0);
            }}
            onKeyDown={onKeyDown}
            placeholder={t('openFileDialog.placeholder')}
            aria-label={t('openFileDialog.placeholder')}
          />
          <ul role="listbox" className="max-h-[50vh] overflow-y-auto text-sm">
            {items.map((item, i) => (
              <li
                key={`${item.typed}:${item.label}`}
                role="option"
                aria-selected={i === active}
              >
                <a
                  href={item.url}
                  target="_blank"
                  rel="noopener noreferrer"
                  onClick={close}
                  onMouseEnter={() => setSelected(i)}
                  className={cn(
                    'block truncate px-2 py-1 font-mono rounded-sm',
                    i === active && 'bg-muted'
                  )}
                >
                  {item.typed
                    ? t('openFileDialog.openTyped', { path: item.label })
                    : item.label}
                </a>
              </li>
            ))}
          </ul>
          {debounced.trim() && !isFetching && items.length === 0 && (
            <p className="text-sm text-muted-foreground">
              {t('openFileDialog.noResults')}
            </p>
          )}
          <p className="text-xs text-muted-foreground">
            {t('openFileDialog.hint')}
          </p>
        </DialogContent>
      </Dialog>
    );
  }
);

export const OpenFileDialog = defineModal<OpenFileDialogProps, void>(
  OpenFileDialogImpl
);
