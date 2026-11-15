import type { ComponentProps, KeyboardEvent, PointerEvent } from 'react';
import { useSortable } from '@dnd-kit/sortable';
import { CSS } from '@dnd-kit/utilities';
import ProjectCard from '@/components/projects/ProjectCard.tsx';
import { cn } from '@/lib/utils';

type Props = ComponentProps<typeof ProjectCard>;

/** A ProjectCard that can be dragged, by any part of it, to reorder the list. */
export function SortableProjectCard(props: Props) {
  const { listeners, setNodeRef, transform, transition, isDragging } =
    useSortable({ id: props.project.id });

  // React bubbles events out of portals along the component tree, so presses
  // inside the card's (portaled) menu would reach these listeners too. Only
  // start a drag from the card itself: pointer presses must land in this DOM
  // subtree, and keyboard drags must start with the card element focused, so
  // Enter/Space on the menu button still opens the menu.
  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (e.currentTarget.contains(e.target as Node)) {
      listeners?.onPointerDown?.(e);
    }
  };
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.target === e.currentTarget.firstElementChild) {
      listeners?.onKeyDown?.(e);
    }
  };

  return (
    <div
      ref={setNodeRef}
      data-testid={`sortable-project-${props.project.id}`}
      style={{ transform: CSS.Translate.toString(transform), transition }}
      className={cn(
        'touch-manipulation',
        isDragging && 'relative z-10 opacity-80'
      )}
      onPointerDown={onPointerDown}
      onKeyDown={onKeyDown}
    >
      <ProjectCard {...props} />
    </div>
  );
}
