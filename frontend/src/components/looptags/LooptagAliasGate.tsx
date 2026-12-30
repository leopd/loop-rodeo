import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Button } from '@/components/ui/button';
import ExecutorProfileSelector from '@/components/settings/ExecutorProfileSelector';
import { useUserSystem } from '@/components/ConfigProvider';
import { useModelAliases, useSetModelAlias } from '@/hooks/useLooptags';
import type { ExecutorProfileId, NeededAlias } from 'shared/types';

/**
 * When a looptag firing is paused because its model alias is unmapped or
 * broken, ask for a model and don't let the dialog be dismissed without one.
 * The firing resumes once the alias is mapped.
 */
export function LooptagAliasGate() {
  const { config } = useUserSystem();
  const enabled = config?.looptags_enabled ?? false;
  const { data } = useModelAliases(enabled, true);
  const needed = data?.needed[0];

  if (!enabled || !needed) return null;
  // Keyed by alias: each question starts from the operator's default agent.
  return <AliasQuestion key={needed.alias} needed={needed} />;
}

function AliasQuestion({ needed }: { needed: NeededAlias }) {
  const { t } = useTranslation('looptags');
  const { config, profiles } = useUserSystem();
  const setAlias = useSetModelAlias();
  const [profile, setProfile] = useState<ExecutorProfileId | null>(
    config?.executor_profile ?? null
  );

  const vars = {
    alias: needed.alias,
    looptag: needed.looptag,
    task: needed.task_title,
  };
  const description = needed.broken
    ? t('aliasDialog.brokenDescription', vars)
    : t('aliasDialog.description', vars);

  return (
    <Dialog open uncloseable>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>
            {t('aliasDialog.title', { alias: needed.alias })}
          </DialogTitle>
          <DialogDescription>{description}</DialogDescription>
        </DialogHeader>
        <ExecutorProfileSelector
          profiles={profiles}
          selectedProfile={profile}
          onProfileSelect={setProfile}
          disabled={setAlias.isPending}
        />
        <DialogFooter>
          <Button
            disabled={!profile || setAlias.isPending}
            onClick={() =>
              profile && setAlias.mutate({ alias: needed.alias, profile })
            }
          >
            {setAlias.isPending
              ? t('aliasDialog.saving')
              : t('aliasDialog.save')}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
