import { useState } from 'react';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Button } from '@/components/ui/button';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Label } from '@/components/ui/label';
import { Input } from '@/components/ui/input';
import { Sparkles, Code, ChevronDown, HandMetal } from 'lucide-react';
import { BaseCodingAgent, EditorType } from 'shared/types';
import type { EditorConfig, ExecutorProfileId } from 'shared/types';
import { useUserSystem } from '@/components/ConfigProvider';

import { toPrettyCase } from '@/utils/string';
import { compareProfileKeys } from '@/utils/executor';
import NiceModal, { useModal } from '@ebay/nice-modal-react';
import { defineModal, type NoProps } from '@/lib/modals';
import { useEditorAvailability } from '@/hooks/useEditorAvailability';
import { EditorAvailabilityIndicator } from '@/components/EditorAvailabilityIndicator';
import { useAgentAvailability } from '@/hooks/useAgentAvailability';
import { AgentAvailabilityIndicator } from '@/components/AgentAvailabilityIndicator';

export type OnboardingResult = {
  profile: ExecutorProfileId;
  useEditor: boolean;
  editor: EditorConfig;
};

const OnboardingDialogImpl = NiceModal.create<NoProps>(() => {
  const modal = useModal();
  const { profiles, config } = useUserSystem();

  const [profile, setProfile] = useState<ExecutorProfileId>(
    config?.executor_profile || {
      executor: BaseCodingAgent.CLAUDE_CODE,
      variant: null,
    }
  );
  const [editorType, setEditorType] = useState<EditorType>(EditorType.VS_CODE);
  const [customCommand, setCustomCommand] = useState<string>('');
  // Unanswered until the user picks Yes or No.
  const [useEditor, setUseEditor] = useState<boolean | null>(null);

  const editorAvailability = useEditorAvailability(
    useEditor ? editorType : null
  );
  const agentAvailability = useAgentAvailability(profile.executor);

  const handleComplete = () => {
    modal.resolve({
      profile,
      useEditor: useEditor === true,
      editor: {
        editor_type: editorType,
        custom_command:
          editorType === EditorType.CUSTOM ? customCommand || null : null,
        remote_ssh_host: null,
        remote_ssh_user: null,
      },
    } as OnboardingResult);
  };

  const isValid =
    useEditor === false ||
    (useEditor === true &&
      (editorType !== EditorType.CUSTOM || customCommand.trim() !== ''));

  return (
    <Dialog open={modal.visible} uncloseable={true}>
      <DialogContent className="sm:max-w-[600px] space-y-4">
        <DialogHeader>
          <div className="flex items-center gap-3">
            <HandMetal className="h-6 w-6 text-primary text-primary-foreground" />
            <DialogTitle>Welcome to Vibe Kanban</DialogTitle>
          </div>
          <DialogDescription className="text-left pt-2">
            Let's set up your coding preferences. You can always change these
            later in Settings.
          </DialogDescription>
        </DialogHeader>
        <div className="space-y-2">
          <h2 className="text-xl flex items-center gap-2">
            <Sparkles className="h-4 w-4" />
            Choose Your Coding Agent
          </h2>
          <div className="space-y-2">
            <Label htmlFor="profile">Default Agent</Label>
            <div className="flex gap-2">
              <Select
                value={profile.executor}
                onValueChange={(v) =>
                  setProfile({ executor: v as BaseCodingAgent, variant: null })
                }
              >
                <SelectTrigger id="profile" className="flex-1">
                  <SelectValue placeholder="Select your preferred coding agent" />
                </SelectTrigger>
                <SelectContent>
                  {profiles &&
                    (Object.keys(profiles) as BaseCodingAgent[])
                      .sort(compareProfileKeys)
                      .map((agent) => (
                        <SelectItem key={agent} value={agent}>
                          {agent}
                        </SelectItem>
                      ))}
                </SelectContent>
              </Select>

              {/* Show variant selector if selected profile has variants */}
              {(() => {
                const selectedProfile = profiles?.[profile.executor];
                const hasVariants =
                  selectedProfile && Object.keys(selectedProfile).length > 0;

                if (hasVariants) {
                  return (
                    <DropdownMenu>
                      <DropdownMenuTrigger asChild>
                        <Button
                          variant="outline"
                          className="w-24 px-2 flex items-center justify-between"
                        >
                          <span className="text-xs truncate flex-1 text-left">
                            {profile.variant || 'DEFAULT'}
                          </span>
                          <ChevronDown className="h-3 w-3 ml-1 shrink-0" />
                        </Button>
                      </DropdownMenuTrigger>
                      <DropdownMenuContent>
                        {Object.keys(selectedProfile)
                          .sort(compareProfileKeys)
                          .map((variant) => (
                            <DropdownMenuItem
                              key={variant}
                              onClick={() =>
                                setProfile({
                                  ...profile,
                                  variant: variant,
                                })
                              }
                              className={
                                profile.variant === variant ? 'bg-accent' : ''
                              }
                            >
                              {variant}
                            </DropdownMenuItem>
                          ))}
                      </DropdownMenuContent>
                    </DropdownMenu>
                  );
                } else if (selectedProfile) {
                  // Show disabled button when profile exists but has no variants
                  return (
                    <Button
                      variant="outline"
                      className="w-24 px-2 flex items-center justify-between"
                      disabled
                    >
                      <span className="text-xs truncate flex-1 text-left">
                        Default
                      </span>
                    </Button>
                  );
                }
                return null;
              })()}
            </div>
            <AgentAvailabilityIndicator availability={agentAvailability} />
          </div>
        </div>

        <div className="space-y-2">
          <h2 className="text-xl flex items-center gap-2">
            <Code className="h-4 w-4" />
            Still using an IDE?
          </h2>
          <p className="text-sm text-muted-foreground">
            Vibe Kanban can open task attempts and project files in an editor
            such as VS Code or Cursor. Note that IDE support may be accumulating
            bugs. If you answer No, those buttons are hidden; you can turn them
            back on in Settings.
          </p>
          <div className="flex gap-2" role="group" aria-label="Use an IDE">
            <Button
              type="button"
              variant={useEditor === true ? 'default' : 'outline'}
              aria-pressed={useEditor === true}
              onClick={() => setUseEditor(true)}
            >
              Yes
            </Button>
            <Button
              type="button"
              variant={useEditor === false ? 'default' : 'outline'}
              aria-pressed={useEditor === false}
              onClick={() => setUseEditor(false)}
            >
              No
            </Button>
          </div>

          {useEditor && (
            <div className="space-y-2">
              <Label htmlFor="editor">Preferred Editor</Label>
              <Select
                value={editorType}
                onValueChange={(value: EditorType) => setEditorType(value)}
              >
                <SelectTrigger id="editor">
                  <SelectValue placeholder="Select your preferred editor" />
                </SelectTrigger>
                <SelectContent>
                  {Object.values(EditorType).map((type) => (
                    <SelectItem key={type} value={type}>
                      {toPrettyCase(type)}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>

              {/* Editor availability status indicator */}
              {editorType !== EditorType.CUSTOM && (
                <EditorAvailabilityIndicator
                  availability={editorAvailability}
                />
              )}

              <p className="text-sm text-muted-foreground">
                This editor will be used to open task attempts and project
                files.
              </p>

              {editorType === EditorType.CUSTOM && (
                <div className="space-y-2">
                  <Label htmlFor="custom-command">Custom Command</Label>
                  <Input
                    id="custom-command"
                    placeholder="e.g., code, subl, vim"
                    value={customCommand}
                    onChange={(e) => setCustomCommand(e.target.value)}
                  />
                  <p className="text-sm text-muted-foreground">
                    Enter the command to run your custom editor. Use spaces for
                    arguments (e.g., "code --wait").
                  </p>
                </div>
              )}
            </div>
          )}
        </div>

        <DialogFooter>
          <Button
            onClick={handleComplete}
            disabled={!isValid}
            className="w-full"
          >
            Continue
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
});

export const OnboardingDialog = defineModal<void, OnboardingResult>(
  OnboardingDialogImpl
);
