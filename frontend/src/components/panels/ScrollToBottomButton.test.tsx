import { useEffect } from 'react';
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

import {
  ConversationScrollProvider,
  useConversationScroll,
} from '@/contexts/ConversationScrollContext';
import { ScrollToBottomButton } from './ScrollToBottomButton';

afterEach(cleanup);

type Scroll = NonNullable<ReturnType<typeof useConversationScroll>>;

// The real provider with a stand-in for the conversation list, which is the
// part that needs a browser. `renders` counts how often the list re-renders.
const setup = ({ withList = true } = {}) => {
  const scrollToBottom = vi.fn();
  const list = { api: null as Scroll | null, renders: 0 };

  function FakeList() {
    const scroll = useConversationScroll()!;
    list.api = scroll;
    list.renders += 1;
    const { registerScrollToBottom } = scroll;
    useEffect(() => {
      registerScrollToBottom(scrollToBottom);
      return () => registerScrollToBottom(null);
    }, [registerScrollToBottom]);
    return null;
  }

  const tree = (showList: boolean) => (
    <ConversationScrollProvider>
      {showList && <FakeList />}
      <ScrollToBottomButton />
    </ConversationScrollProvider>
  );
  const view = render(tree(withList));

  return {
    scrollToBottom,
    list,
    report: (atBottom: boolean) =>
      act(() => list.api!.reportAtBottom(atBottom)),
    removeList: () => view.rerender(tree(false)),
  };
};

const button = () =>
  screen.queryByRole('button', { name: 'attemptHeaderActions.scrollToBottom' });

describe('ScrollToBottomButton', () => {
  it('is hidden while the conversation shows its newest entry', () => {
    setup();
    expect(button()).toBeNull();
  });

  it('appears once the user scrolls back', () => {
    const { report } = setup();
    report(false);
    expect(button()).not.toBeNull();
  });

  it('jumps the conversation to the end when tapped', () => {
    const { report, scrollToBottom } = setup();
    report(false);

    fireEvent.click(button()!);

    expect(scrollToBottom).toHaveBeenCalledTimes(1);
  });

  it('goes away again when the end comes back into view', () => {
    const { report } = setup();
    report(false);
    report(true);
    expect(button()).toBeNull();
  });

  it('goes away with the conversation it belonged to', () => {
    const { report, removeList } = setup();
    report(false);
    expect(button()).not.toBeNull();

    removeList();

    expect(button()).toBeNull();
  });

  it('does not re-render the list when the at-bottom state flips', () => {
    // The list reads the same provider; re-rendering it on every scroll past
    // the end and back is exactly what this split of contexts avoids.
    const { report, list } = setup();
    const before = list.renders;

    report(false);
    report(true);
    report(false);

    expect(list.renders).toBe(before);
  });

  it('renders nothing outside a conversation', () => {
    render(<ScrollToBottomButton />);
    expect(button()).toBeNull();
  });
});
