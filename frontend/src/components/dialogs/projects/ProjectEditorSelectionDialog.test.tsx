import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import NiceModal from '@ebay/nice-modal-react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { EditorType, type Project } from 'shared/types';

const spies = vi.hoisted(() => ({
  useOpen: vi.fn(),
  open: vi.fn(),
}));

vi.mock('@/components/ui/select', () => import('@/test/SelectStub'));
vi.mock('@/hooks/useOpenProjectInEditor', () => ({
  useOpenProjectInEditor: (project: Project | null) => {
    spies.useOpen(project);
    return spies.open;
  },
}));

import { ProjectEditorSelectionDialog } from './ProjectEditorSelectionDialog';

const project = { id: 'proj-1' } as Project;

const show = async () => {
  render(
    <NiceModal.Provider>
      <div />
    </NiceModal.Provider>
  );
  let result!: Promise<EditorType | null>;
  await act(async () => {
    result = ProjectEditorSelectionDialog.show({ selectedProject: project });
  });
  await screen.findByText('Choose Editor');
  // Wrapped: returning the promise itself would wait for the dialog to close.
  return { result };
};

beforeEach(() => {
  spies.useOpen.mockReset();
  spies.open.mockReset();
});

afterEach(async () => {
  await act(async () => ProjectEditorSelectionDialog.remove());
  cleanup();
});

describe('ProjectEditorSelectionDialog', () => {
  it('opens the project in the chosen editor', async () => {
    const { result } = await show();
    expect(spies.useOpen).toHaveBeenCalledWith(project);
    const select = screen.getByRole('combobox') as HTMLSelectElement;
    expect(select.value).toBe(EditorType.VS_CODE);

    fireEvent.change(select, { target: { value: EditorType.ZED } });
    fireEvent.click(screen.getByRole('button', { name: 'Open Editor' }));
    expect(await result).toBe(EditorType.ZED);
    expect(spies.open).toHaveBeenCalledWith(EditorType.ZED);
  });

  it('offers every editor type', async () => {
    await show();
    const values = Array.from(
      (screen.getByRole('combobox') as HTMLSelectElement).options
    )
      .map((o) => o.value)
      .filter(Boolean);
    expect(values).toEqual(Object.values(EditorType));
  });

  it('cancel resolves null without opening anything', async () => {
    const { result } = await show();
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(await result).toBeNull();
    expect(spies.open).not.toHaveBeenCalled();
  });
});
