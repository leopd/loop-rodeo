import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { Send } from 'lucide-react';
import { afterEach, describe, expect, it, vi } from 'vitest';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

import { ActionLabel, FollowUpComposer } from './FollowUpComposer';

afterEach(cleanup);

const SHOW = 'followUp.showOptions';
const HIDE = 'followUp.hideOptions';

type Props = Partial<Parameters<typeof FollowUpComposer>[0]>;

const tree = (props: Props = {}) => (
  <FollowUpComposer
    compact
    notices={null}
    editor={<textarea aria-label="Message" />}
    tools={<button>Model</button>}
    primary={<button>Send</button>}
    {...props}
  />
);
const setup = (props: Props = {}) => render(tree(props));

const tools = () => screen.queryByRole('button', { name: 'Model' });
const toggle = () =>
  screen.getByRole('button', { name: /followUp\.(show|hide)Options/ });
const editor = () => screen.getByRole('textbox', { name: 'Message' });

describe('FollowUpComposer, compact', () => {
  it('starts as one row: the editor and the primary action, tools folded', () => {
    setup();
    expect(editor()).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Send' })).not.toBeNull();
    expect(tools()).toBeNull();
    expect(toggle().getAttribute('aria-expanded')).toBe('false');
    expect(toggle().getAttribute('aria-label')).toBe(SHOW);
  });

  it('unfolds the tools from the toggle', () => {
    setup();
    fireEvent.click(toggle());

    expect(tools()).not.toBeNull();
    expect(toggle().getAttribute('aria-expanded')).toBe('true');
    expect(toggle().getAttribute('aria-label')).toBe(HIDE);
  });

  it('folds them away again', () => {
    setup();
    fireEvent.click(toggle());
    fireEvent.click(toggle());
    expect(tools()).toBeNull();
  });

  it('unfolds the tools when the user starts writing', () => {
    setup();
    fireEvent.focus(editor());
    expect(tools()).not.toBeNull();
  });

  it('keeps the tools open when focus leaves the editor', () => {
    // Tapping a tool blurs the editor first; folding on blur would remove
    // the button before the tap reached it.
    setup();
    fireEvent.focus(editor());
    fireEvent.blur(editor());
    expect(tools()).not.toBeNull();
  });

  it('does not unfold the tools for focus elsewhere in the composer', () => {
    setup();
    fireEvent.focus(screen.getByRole('button', { name: 'Send' }));
    expect(tools()).toBeNull();
  });

  it('lets the user fold the tools while still writing', () => {
    setup();
    fireEvent.focus(editor());
    fireEvent.click(toggle());
    expect(tools()).toBeNull();
  });

  it('keeps the tools open across re-renders, as when a draft is typed', () => {
    const view = setup();
    fireEvent.click(toggle());
    view.rerender(
      tree({ editor: <textarea aria-label="Message" readOnly value="hi" /> })
    );
    expect(tools()).not.toBeNull();
  });

  it('cannot fold tools that are pinned open', () => {
    // A scheduled send shows its countdown and cancel button there.
    setup({ toolsPinnedOpen: true, primary: null });

    expect(tools()).not.toBeNull();
    expect((toggle() as HTMLButtonElement).disabled).toBe(true);
    expect(toggle().getAttribute('aria-expanded')).toBe('true');
  });

  it('folds pinned tools once they are released, unless opened by hand', () => {
    const view = setup({ toolsPinnedOpen: true });
    view.rerender(tree({ toolsPinnedOpen: false }));
    expect(tools()).toBeNull();
  });

  it('shows notices above the editor', () => {
    setup({ notices: <div role="alert">Could not send</div> });
    const notices = screen.getByTestId('follow-up-notices');
    expect(notices.textContent).toBe('Could not send');
    expect(
      notices.compareDocumentPosition(editor()) &
        Node.DOCUMENT_POSITION_FOLLOWING
    ).toBeTruthy();
  });

  it('leaves the notice area empty, so it collapses, when there are none', () => {
    setup({
      notices: (
        <>
          {null}
          {false}
        </>
      ),
    });
    const notices = screen.getByTestId('follow-up-notices');
    expect(notices.childNodes).toHaveLength(0);
    expect(notices.className).toContain('empty:hidden');
  });

  it('caps the editor so a long draft scrolls instead of taking the screen', () => {
    setup();
    const cell = editor().parentElement!;
    expect(cell.style.maxHeight).toContain('--app-height');
    expect(cell.className).toContain('overflow-y-auto');
  });

  it('renders no primary slot when there is no primary action', () => {
    setup({ primary: null });
    expect(screen.queryByRole('button', { name: 'Send' })).toBeNull();
  });

  it('dims while a retry is being edited', () => {
    const { container } = setup({ dimmed: true });
    expect((container.firstElementChild as HTMLElement).className).toContain(
      'opacity-50'
    );
  });
});

describe('FollowUpComposer, full size', () => {
  it('always shows the tools and has no toggle', () => {
    setup({ compact: false });
    expect(tools()).not.toBeNull();
    expect(
      screen.queryByRole('button', { name: /followUp\.(show|hide)Options/ })
    ).toBeNull();
  });

  it('puts the primary action after the tools in the action bar', () => {
    setup({ compact: false });
    const send = screen.getByRole('button', { name: 'Send' });
    expect(send.parentElement!.className).toContain('order-last');
    // Same bar as the tools.
    expect(send.parentElement!.parentElement).toBe(tools()!.parentElement);
  });

  it('shows notices and editor in the scrolling area', () => {
    setup({ compact: false, notices: <div role="alert">Could not send</div> });
    const alert = screen.getByRole('alert');
    expect(alert.parentElement).toBe(editor().parentElement);
  });

  it('dims while a retry is being edited', () => {
    const { container } = setup({ compact: false, dimmed: true });
    expect((container.firstElementChild as HTMLElement).className).toContain(
      'opacity-50'
    );
  });

  it('switches layout when the screen changes size', () => {
    const view = setup({ compact: false });
    view.rerender(tree({ compact: true }));
    expect(tools()).toBeNull();
    view.rerender(tree({ compact: false }));
    expect(tools()).not.toBeNull();
  });
});

describe('ActionLabel', () => {
  const renderLabel = (compact: boolean) =>
    render(
      <button>
        <ActionLabel icon={Send} compact={compact}>
          Send
        </ActionLabel>
      </button>
    );

  it('shows icon and text at full size', () => {
    renderLabel(false);
    const button = screen.getByRole('button', { name: 'Send' });
    expect(button.querySelector('svg')).not.toBeNull();
    expect(screen.getByText('Send').className).not.toContain('sr-only');
    expect(button.querySelector('svg')!.getAttribute('class')).toContain(
      'mr-2'
    );
  });

  it('keeps the text for screen readers only when compact', () => {
    renderLabel(true);
    // Still the accessible name of the button.
    const button = screen.getByRole('button', { name: 'Send' });
    expect(screen.getByText('Send').className).toContain('sr-only');
    expect(button.querySelector('svg')!.getAttribute('class')).not.toContain(
      'mr-2'
    );
  });
});
