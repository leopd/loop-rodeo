import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';

type Props = {
  name: string;
  onBack: () => void;
};

/**
 * Shown above a looptag agent's conversation, so it is never mistaken for
 * the card's main agent.
 */
export function LooptagSessionBanner({ name, onBack }: Props) {
  const { t } = useTranslation('looptags');
  return (
    <div
      className="border-b border-l-4 border-l-violet-600 bg-violet-50 dark:bg-violet-950 px-3 py-2 flex items-center gap-3"
      role="status"
    >
      <div className="flex-1 min-w-0">
        <p className="text-sm font-semibold text-violet-900 dark:text-violet-100">
          {t('sessions.banner', { name })}
        </p>
        <p className="text-xs text-violet-800/80 dark:text-violet-200/80">
          {t('sessions.bannerHint')}
        </p>
      </div>
      <Button variant="outline" size="sm" onClick={onBack}>
        {t('sessions.backToMain')}
      </Button>
    </div>
  );
}
