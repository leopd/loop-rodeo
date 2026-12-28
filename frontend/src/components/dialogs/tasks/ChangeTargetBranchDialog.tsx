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
import { Checkbox } from '@/components/ui/checkbox';
import BranchSelector from '@/components/tasks/BranchSelector';
import type { GitBranch } from 'shared/types';
import NiceModal, { useModal } from '@ebay/nice-modal-react';
import { defineModal } from '@/lib/modals';
import { SelectedRepoField } from './SelectedRepoField';

export interface ChangeTargetBranchDialogProps {
  branches: GitBranch[];
  isChangingTargetBranch?: boolean;
  repoName?: string;
  /**
   * Offer to rebase onto the new branch as well. Leave unset when a rebase
   * couldn't run (uncommitted changes, conflicts, agent running).
   */
  offerRebase?: boolean;
}

export type ChangeTargetBranchDialogResult = {
  action: 'confirmed' | 'canceled';
  branchName?: string;
  /** Rebase onto the new target as well as switching to it. */
  rebase?: boolean;
};

const ChangeTargetBranchDialogImpl =
  NiceModal.create<ChangeTargetBranchDialogProps>(
    ({
      branches,
      isChangingTargetBranch: isChangingTargetBranch = false,
      repoName,
      offerRebase = false,
    }) => {
      const modal = useModal();
      const { t } = useTranslation(['tasks', 'common']);
      const [selectedBranch, setSelectedBranch] = useState<string>('');
      const [rebase, setRebase] = useState(false);

      const handleConfirm = () => {
        if (selectedBranch) {
          modal.resolve({
            action: 'confirmed',
            branchName: selectedBranch,
            rebase: offerRebase && rebase,
          } as ChangeTargetBranchDialogResult);
          modal.hide();
        }
      };

      const handleCancel = () => {
        modal.resolve({ action: 'canceled' } as ChangeTargetBranchDialogResult);
        modal.hide();
      };

      const handleOpenChange = (open: boolean) => {
        if (!open) {
          handleCancel();
        }
      };

      return (
        <Dialog open={modal.visible} onOpenChange={handleOpenChange}>
          <DialogContent className="sm:max-w-md">
            <DialogHeader>
              <DialogTitle>
                {t('branches.changeTarget.dialog.title')}
              </DialogTitle>
              <DialogDescription>
                {repoName
                  ? t('branches.changeTarget.dialog.descriptionWithRepo', {
                      repo: repoName,
                    })
                  : t('branches.changeTarget.dialog.description')}
              </DialogDescription>
            </DialogHeader>

            <div className="space-y-4">
              <SelectedRepoField repoName={repoName} />
              <div className="space-y-2">
                <label htmlFor="base-branch" className="text-sm font-medium">
                  {t('rebase.dialog.targetLabel')}
                </label>
                <BranchSelector
                  branches={branches}
                  selectedBranch={selectedBranch}
                  onBranchSelect={setSelectedBranch}
                  placeholder={t('branches.changeTarget.dialog.placeholder')}
                  excludeCurrentBranch={false}
                />
              </div>
              {offerRebase && (
                <div className="flex items-center gap-2">
                  <Checkbox
                    id="rebase-onto-target"
                    checked={rebase}
                    onCheckedChange={setRebase}
                  />
                  <label htmlFor="rebase-onto-target" className="text-sm">
                    {t('branches.changeTarget.dialog.rebaseNow')}
                  </label>
                </div>
              )}
            </div>

            <DialogFooter>
              <Button
                variant="outline"
                onClick={handleCancel}
                disabled={isChangingTargetBranch}
              >
                {t('common:buttons.cancel')}
              </Button>
              <Button
                onClick={handleConfirm}
                disabled={isChangingTargetBranch || !selectedBranch}
              >
                {isChangingTargetBranch
                  ? t('branches.changeTarget.dialog.inProgress')
                  : t('branches.changeTarget.dialog.action')}
              </Button>
            </DialogFooter>
          </DialogContent>
        </Dialog>
      );
    }
  );

export const ChangeTargetBranchDialog = defineModal<
  ChangeTargetBranchDialogProps,
  ChangeTargetBranchDialogResult
>(ChangeTargetBranchDialogImpl);
