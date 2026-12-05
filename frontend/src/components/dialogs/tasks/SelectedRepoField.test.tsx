import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

import { SelectedRepoField } from './SelectedRepoField';

afterEach(cleanup);

describe('SelectedRepoField', () => {
  it('names the selected repository', () => {
    render(<SelectedRepoField repoName="vibe-kanban" />);

    expect(screen.getByText('repos.changeRepo.dialog.label')).not.toBeNull();
    expect(screen.getByText('vibe-kanban')).not.toBeNull();
  });

  it('renders nothing when no repository is selected', () => {
    const { container } = render(<SelectedRepoField />);

    expect(container.innerHTML).toBe('');
  });
});
