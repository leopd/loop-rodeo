import { useEffect, useCallback, useRef } from 'react';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { AlertCircle } from 'lucide-react';
import { CreateProject, Project } from 'shared/types';
import NiceModal, { useModal } from '@ebay/nice-modal-react';
import { useProjectMutations } from '@/hooks/useProjectMutations';
import { defineModal } from '@/lib/modals';
import { RepoPickerDialog } from '@/components/dialogs/shared/RepoPickerDialog';

export interface ProjectFormDialogProps {}

export type ProjectFormDialogResult =
  { status: 'saved'; project: Project } | { status: 'canceled' };

const ProjectFormDialogImpl = NiceModal.create<ProjectFormDialogProps>(() => {
  const modal = useModal();
  const { t } = useTranslation('projects');

  const { createProject } = useProjectMutations({
    onCreateSuccess: (project) => {
      modal.resolve({ status: 'saved', project } as ProjectFormDialogResult);
      modal.hide();
    },
  });
  const createProjectMutate = createProject.mutate;

  const hasStartedCreateRef = useRef(false);

  const handlePickRepo = useCallback(async () => {
    const repo = await RepoPickerDialog.show({
      title: 'Create Project',
      description: 'Select or create a repository for your project',
    });

    if (repo) {
      const projectName = repo.display_name || repo.name;

      const createData: CreateProject = {
        name: projectName,
        repositories: [{ display_name: projectName, git_repo_path: repo.path }],
      };

      createProjectMutate(createData);
    } else {
      modal.resolve({ status: 'canceled' } as ProjectFormDialogResult);
      modal.hide();
    }
  }, [createProjectMutate, modal]);

  useEffect(() => {
    if (!modal.visible) {
      hasStartedCreateRef.current = false;
      return;
    }

    if (hasStartedCreateRef.current) return;
    hasStartedCreateRef.current = true;
    handlePickRepo();
  }, [modal.visible, handlePickRepo]);

  const handleOpenChange = (open: boolean) => {
    if (!open) {
      modal.resolve({ status: 'canceled' } as ProjectFormDialogResult);
      modal.hide();
    }
  };

  // Kept open after a failure so the error can be read; closing it resolves
  // the caller's promise as canceled (no project was created).
  const failed = createProject.isError;

  return (
    <Dialog
      open={modal.visible && (createProject.isPending || failed)}
      onOpenChange={handleOpenChange}
    >
      <DialogContent className="sm:max-w-[400px]">
        <DialogHeader>
          <DialogTitle>
            {failed ? t('errors.createFailed') : 'Creating Project'}
          </DialogTitle>
          {!failed && (
            <DialogDescription>Setting up your project...</DialogDescription>
          )}
        </DialogHeader>

        {failed ? (
          <>
            <Alert variant="destructive">
              <AlertCircle className="h-4 w-4" />
              <AlertDescription>
                {createProject.error instanceof Error
                  ? createProject.error.message
                  : t('errors.createFailed')}
              </AlertDescription>
            </Alert>
            <DialogFooter>
              <Button variant="outline" onClick={() => handleOpenChange(false)}>
                {t('common:buttons.close')}
              </Button>
            </DialogFooter>
          </>
        ) : (
          <div className="flex items-center justify-center py-8">
            <div className="animate-spin h-8 w-8 border-4 border-primary border-t-transparent rounded-full" />
          </div>
        )}
      </DialogContent>
    </Dialog>
  );
});

export const ProjectFormDialog = defineModal<
  ProjectFormDialogProps,
  ProjectFormDialogResult
>(ProjectFormDialogImpl);
