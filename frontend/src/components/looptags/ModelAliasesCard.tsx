import { useTranslation } from 'react-i18next';
import { AlertTriangle } from 'lucide-react';
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card';
import { Button } from '@/components/ui/button';
import ExecutorProfileSelector from '@/components/settings/ExecutorProfileSelector';
import { useUserSystem } from '@/components/ConfigProvider';
import { useModelAliases, useSetModelAlias } from '@/hooks/useLooptags';

/**
 * What the looptag model aliases (`cheap`, `normal`, `strong`) run on. Sits
 * beside the model discovery card, as a reminder to check the aliases when
 * the model list changes.
 */
export function ModelAliasesCard() {
  const { t } = useTranslation('looptags');
  const { config, profiles } = useUserSystem();
  const enabled = config?.looptags_enabled ?? false;
  const { data } = useModelAliases(enabled);
  const setAlias = useSetModelAlias();

  if (!enabled) return null;

  return (
    <Card>
      <CardHeader>
        <CardTitle>{t('settings.aliasesTitle')}</CardTitle>
        <CardDescription>{t('settings.aliasesDescription')}</CardDescription>
      </CardHeader>
      <CardContent className="space-y-4">
        {(data?.aliases ?? []).map((a) => (
          <div key={a.alias} className="space-y-1.5">
            <p className="text-sm font-medium">
              {t(`settings.alias.${a.alias}`, { defaultValue: a.alias })}
            </p>
            {a.broken && (
              <p className="text-sm text-amber-600 flex items-center gap-1">
                <AlertTriangle className="h-4 w-4" />
                {t('settings.broken')}
              </p>
            )}
            {!a.profile && (
              <p className="text-sm text-muted-foreground">
                {t('settings.unmapped')}
              </p>
            )}
            <div className="flex items-end gap-2">
              <ExecutorProfileSelector
                profiles={profiles}
                selectedProfile={a.profile}
                onProfileSelect={(profile) =>
                  setAlias.mutate({ alias: a.alias, profile })
                }
                disabled={setAlias.isPending}
                showLabel={false}
                className="flex-1"
              />
              {a.profile && (
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() =>
                    setAlias.mutate({ alias: a.alias, profile: null })
                  }
                >
                  {t('settings.clear')}
                </Button>
              )}
            </div>
          </div>
        ))}
      </CardContent>
    </Card>
  );
}
