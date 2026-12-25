import { Button } from '../ui/button';
import { X } from 'lucide-react';
import type { TaskWithAttemptStatus } from 'shared/types';
import { ActionsDropdown } from '../ui/actions-dropdown';

type Task = TaskWithAttemptStatus;

interface TaskPanelHeaderActionsProps {
  task: Task;
  onClose: () => void;
  /** Phone layout: just the menu; the phone header has its own way back. */
  compact?: boolean;
}

export const TaskPanelHeaderActions = ({
  task,
  onClose,
  compact = false,
}: TaskPanelHeaderActionsProps) => {
  if (compact) {
    return (
      <ActionsDropdown
        task={task}
        triggerClassName="h-11 w-11 justify-center"
      />
    );
  }

  return (
    <>
      <ActionsDropdown task={task} />
      <Button variant="icon" aria-label="Close" onClick={onClose}>
        <X size={16} />
      </Button>
    </>
  );
};
