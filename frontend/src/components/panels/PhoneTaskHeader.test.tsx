import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

import { PhoneTaskHeader } from './PhoneTaskHeader';

afterEach(cleanup);

const BACK = 'attemptHeaderActions.backToBoard';

describe('PhoneTaskHeader', () => {
  it('goes back to the board from the back button', () => {
    const onBack = vi.fn();
    render(<PhoneTaskHeader title="Fix login" onBack={onBack} />);

    fireEvent.click(screen.getByRole('button', { name: BACK }));

    expect(onBack).toHaveBeenCalledTimes(1);
  });

  it('shows the whole title, leaving truncation to the layout', () => {
    const title =
      'A task title that is a good deal longer than twenty characters';
    render(<PhoneTaskHeader title={title} onBack={() => {}} />);

    const el = screen.getByText(title);
    expect(el.className).toContain('truncate');
  });

  it('shows the branch under the title when there is one', () => {
    render(
      <PhoneTaskHeader
        title="Fix login"
        subtitle="lr/1234-fix"
        onBack={() => {}}
      />
    );
    expect(screen.queryByText('lr/1234-fix')).not.toBeNull();
  });

  it('shows no second line without a subtitle', () => {
    const { container } = render(
      <PhoneTaskHeader title="Fix login" subtitle={null} onBack={() => {}} />
    );
    expect(container.querySelectorAll('span')).toHaveLength(1);
  });

  it('makes the title a link to the task when given somewhere to go', () => {
    const onTitleClick = vi.fn();
    const onBack = vi.fn();
    render(
      <PhoneTaskHeader
        title="Fix login"
        subtitle="lr/1234-fix"
        onBack={onBack}
        onTitleClick={onTitleClick}
      />
    );

    fireEvent.click(screen.getByRole('button', { name: /Fix login/ }));

    expect(onTitleClick).toHaveBeenCalledTimes(1);
    expect(onBack).not.toHaveBeenCalled();
  });

  it('leaves the title as plain text otherwise', () => {
    render(<PhoneTaskHeader title="Fix login" onBack={() => {}} />);
    // Only the back button.
    expect(screen.getAllByRole('button')).toHaveLength(1);
  });

  it('renders the actions it is given', () => {
    render(
      <PhoneTaskHeader
        title="Fix login"
        onBack={() => {}}
        actions={<button aria-label="Actions" />}
      />
    );
    expect(screen.queryByRole('button', { name: 'Actions' })).not.toBeNull();
  });
});
