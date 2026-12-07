import { useState, useCallback } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button.tsx';
import { ChevronsUpDown, FolderGit } from 'lucide-react';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu.tsx';
import type { Repo } from 'shared/types';
import {
  groupReposByEdits,
  type RepoChangeSummary,
} from '@/utils/repoChangeSummary';

type Props = {
  repos: Repo[];
  selectedRepoId: string | null;
  /**
   * Per-repo change stats. When given, each option shows its stats and repos
   * with edits are listed above a divider, unedited ones below it.
   */
  summaries?: Record<string, RepoChangeSummary>;
  onRepoSelect: (repoId: string) => void;
  placeholder?: string;
  className?: string;
  disabled?: boolean;
};

function RepoSelector({
  repos,
  selectedRepoId,
  onRepoSelect,
  summaries,
  placeholder,
  className = '',
  disabled = false,
}: Props) {
  const { t } = useTranslation(['tasks']);
  const [open, setOpen] = useState(false);

  const effectivePlaceholder =
    placeholder ?? t('repos.selector.placeholder', 'Select repository');

  const selectedRepo = repos.find((r) => r.id === selectedRepoId);

  const groups = summaries
    ? groupReposByEdits(repos, summaries)
    : { edited: repos, unedited: [] };

  const handleRepoSelect = useCallback(
    (repoId: string) => {
      onRepoSelect(repoId);
      setOpen(false);
    },
    [onRepoSelect]
  );

  const renderItem = (repo: Repo) => {
    const isSelected = selectedRepoId === repo.id;
    const summary = summaries?.[repo.id];
    return (
      <DropdownMenuItem
        key={repo.id}
        onSelect={() => handleRepoSelect(repo.id)}
        className={isSelected ? 'bg-accent text-accent-foreground' : ''}
      >
        <div className="flex items-start gap-2 w-full min-w-0">
          <FolderGit className="h-3.5 w-3.5 flex-shrink-0 mt-0.5" />
          <div className="flex flex-col min-w-0">
            <span className="truncate">{repo.display_name}</span>
            {summary && <RepoSummaryLine summary={summary} />}
          </div>
        </div>
      </DropdownMenuItem>
    );
  };

  return (
    <DropdownMenu open={open} onOpenChange={setOpen}>
      <DropdownMenuTrigger asChild>
        <Button
          variant="outline"
          size="sm"
          className={`w-full justify-between text-xs ${className}`}
          disabled={disabled}
        >
          <div className="flex items-center gap-1.5 w-full min-w-0">
            <FolderGit className="h-3 w-3 flex-shrink-0" />
            <span className="truncate">
              {selectedRepo?.display_name || effectivePlaceholder}
            </span>
          </div>
          {repos.length > 1 && (
            <ChevronsUpDown className="h-3 w-3 flex-shrink-0 text-muted-foreground" />
          )}
        </Button>
      </DropdownMenuTrigger>

      <DropdownMenuContent className="w-64">
        {repos.length === 0 ? (
          <div className="p-2 text-sm text-muted-foreground text-center">
            {t('repos.selector.empty', 'No repositories available')}
          </div>
        ) : (
          <>
            {groups.edited.map(renderItem)}
            {groups.edited.length > 0 && groups.unedited.length > 0 && (
              <DropdownMenuSeparator />
            )}
            {groups.unedited.map(renderItem)}
          </>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function RepoSummaryLine({ summary }: { summary: RepoChangeSummary }) {
  const { t } = useTranslation(['tasks']);
  const { fileCount, added, deleted, commitsAhead, commitsBehind } = summary;
  return (
    <span className="flex flex-wrap items-center gap-x-2 text-xs text-muted-foreground">
      {fileCount > 0 ? (
        <span>
          {t('diff.filesChanged', { count: fileCount })}{' '}
          <span className="text-green-600 dark:text-green-500">+{added}</span>{' '}
          <span className="text-red-600 dark:text-red-500">-{deleted}</span>
        </span>
      ) : (
        <span>{t('repos.selector.noChanges', 'No changes')}</span>
      )}
      {commitsAhead !== null && commitsBehind !== null && (
        <span>
          {t('repos.selector.aheadBehind', {
            ahead: commitsAhead,
            behind: commitsBehind,
            defaultValue: '{{ahead}} ahead, {{behind}} behind',
          })}
        </span>
      )}
    </span>
  );
}

export default RepoSelector;
