import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';
import { FollowUpActionBar } from './FollowUpActionBar';

afterEach(cleanup);

describe('FollowUpActionBar', () => {
  it('puts the primary action first in tab order and last visually', () => {
    const { container } = render(
      <FollowUpActionBar primary={<button type="button">Send</button>}>
        <button type="button">Attach</button>
        <button type="button">Comment</button>
      </FollowUpActionBar>
    );

    const buttons = screen
      .getAllByRole('button')
      .map((button) => button.textContent);
    expect(buttons).toEqual(['Send', 'Attach', 'Comment']);
    expect(container.querySelector('.order-last')?.textContent).toBe('Send');
  });
});
