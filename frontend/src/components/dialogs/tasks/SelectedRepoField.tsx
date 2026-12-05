import { FolderGit } from 'lucide-react';
import { useTranslation } from 'react-i18next';

type Props = {
  repoName?: string | null;
};

export function SelectedRepoField({ repoName }: Props) {
  const { t } = useTranslation('tasks');
  if (!repoName) return null;

  return (
    <div className="space-y-2">
      <p className="text-sm font-medium">
        {t('repos.changeRepo.dialog.label')}
      </p>
      <div className="flex min-w-0 items-center gap-1.5 rounded-md border bg-muted px-3 py-2 text-sm">
        <FolderGit className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
        <span className="truncate font-medium">{repoName}</span>
      </div>
    </div>
  );
}
