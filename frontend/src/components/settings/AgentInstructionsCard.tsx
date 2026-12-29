import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { isEqual } from 'lodash';
import { Loader2 } from 'lucide-react';
import type { BaseCodingAgent } from 'shared/types';
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import { Label } from '@/components/ui/label';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { useUserSystem } from '@/components/ConfigProvider';
import { compareProfileKeys } from '@/utils/executor';
import {
  type AgentPrompts,
  agentPromptsForSaving,
  lrPromptForEditing,
  lrPromptForSaving,
} from '@/utils/agentInstructions';
import { DEFAULT_LR_SYSTEM_PROMPT } from 'shared/types';
import { PromptEditor } from './PromptEditor';

interface Draft {
  lr: string;
  agents: AgentPrompts;
}

/**
 * The global standing instructions: the LR system prompt, and one prompt per
 * agent that every variant of that agent shares. The project prompt lives in
 * project settings.
 */
export function AgentInstructionsCard() {
  const { t } = useTranslation('settings');
  const { config, profiles, updateAndSaveConfig } = useUserSystem();

  const saved = useMemo<Draft | null>(
    () =>
      config && {
        lr: lrPromptForEditing(config.lr_system_prompt),
        agents: config.agent_prompts ?? {},
      },
    [config]
  );
  // Null until the user edits; until then the card shows what is saved.
  const [edits, setEdits] = useState<Draft | null>(null);
  const draft = edits ?? saved;
  const dirty = !!edits && !!saved && !isEqual(normalise(edits), saved);

  const agents = useMemo(
    () => Object.keys(profiles ?? {}).sort(compareProfileKeys),
    [profiles]
  ) as BaseCodingAgent[];
  const [agent, setAgent] = useState<BaseCodingAgent | null>(null);
  // Start on the agent the user runs by default.
  const defaultAgent = config?.executor_profile?.executor;
  const selectedAgent =
    agent ??
    (defaultAgent && agents.includes(defaultAgent)
      ? defaultAgent
      : agents[0]) ??
    null;

  const [saving, setSaving] = useState(false);
  const [result, setResult] = useState<'saved' | 'error' | null>(null);

  if (!draft) return null;

  const save = async () => {
    setSaving(true);
    setResult(null);
    const ok = await updateAndSaveConfig({
      lr_system_prompt: lrPromptForSaving(draft.lr),
      agent_prompts: agentPromptsForSaving(draft.agents),
    });
    setSaving(false);
    setResult(ok ? 'saved' : 'error');
    if (ok) setEdits(null);
  };

  return (
    <Card>
      <CardHeader>
        <CardTitle>{t('settings.prompts.instructions.title')}</CardTitle>
        <CardDescription>
          {t('settings.prompts.instructions.description')}
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-6">
        {result && (
          <Alert variant={result === 'saved' ? 'success' : 'destructive'}>
            <AlertDescription>
              {t(`settings.prompts.instructions.${result}`)}
            </AlertDescription>
          </Alert>
        )}

        <PromptEditor
          id="lr-system-prompt"
          label={t('settings.prompts.lrSystemPrompt.label')}
          helper={t('settings.prompts.lrSystemPrompt.helper')}
          value={draft.lr}
          defaultValue={DEFAULT_LR_SYSTEM_PROMPT}
          onChange={(lr) => setEdits({ ...draft, lr })}
          rows={10}
        />

        {selectedAgent && (
          <div className="space-y-4">
            <div className="space-y-2">
              <Label htmlFor="agent-prompt-agent">
                {t('settings.prompts.agentPrompt.agentLabel')}
              </Label>
              <Select
                value={selectedAgent}
                onValueChange={(value) => setAgent(value as BaseCodingAgent)}
              >
                <SelectTrigger id="agent-prompt-agent" className="w-64">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {agents.map((key) => (
                    <SelectItem key={key} value={key}>
                      {key}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
            <PromptEditor
              // Remount per agent so each keeps its own cursor and scroll.
              key={selectedAgent}
              id="agent-prompt"
              label={t('settings.prompts.agentPrompt.label', {
                agent: selectedAgent,
              })}
              helper={t('settings.prompts.agentPrompt.helper', {
                agent: selectedAgent,
              })}
              value={draft.agents[selectedAgent] ?? ''}
              onChange={(text) =>
                setEdits({
                  ...draft,
                  agents: { ...draft.agents, [selectedAgent]: text },
                })
              }
            />
          </div>
        )}

        <div className="flex items-center justify-between border-t pt-4">
          <span className="text-sm text-muted-foreground">
            {dirty && t('settings.prompts.instructions.unsavedChanges')}
          </span>
          <div className="flex gap-2">
            <Button
              variant="outline"
              onClick={() => setEdits(null)}
              disabled={saving || !dirty}
            >
              {t('settings.prompts.instructions.discard')}
            </Button>
            <Button onClick={save} disabled={saving || !dirty}>
              {saving && <Loader2 className="mr-2 h-4 w-4 animate-spin" />}
              {t('settings.prompts.instructions.save')}
            </Button>
          </div>
        </div>
      </CardContent>
    </Card>
  );
}

/** Compare as saved: blank agent prompts are the same as none. */
function normalise(draft: Draft): Draft {
  return { ...draft, agents: agentPromptsForSaving(draft.agents) };
}
