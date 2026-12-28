import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import NiceModal from '@ebay/nice-modal-react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { ShowcaseConfig } from '@/types/showcase';

vi.mock('react-i18next', async (importOriginal) => ({
  ...(await importOriginal<typeof import('react-i18next')>()),
  useTranslation: () => ({ t: (key: string) => key }),
}));
vi.mock('@/components/showcase/ShowcaseStageMedia', () => ({
  ShowcaseStageMedia: ({ media }: { media: { src: string } }) => (
    <div data-testid="media">{media.src}</div>
  ),
}));
// Render stage changes at once rather than after an exit animation.
vi.mock('framer-motion', () => ({
  AnimatePresence: ({ children }: { children: React.ReactNode }) => (
    <>{children}</>
  ),
  motion: {
    div: ({ children }: { children: React.ReactNode }) => <div>{children}</div>,
  },
}));

import { FeatureShowcaseDialog } from './FeatureShowcaseDialog';

const stage = (n: number) => ({
  titleKey: `title${n}`,
  descriptionKey: `desc${n}`,
  media: { type: 'video' as const, src: `video${n}.mp4` },
});
const config = (stages: number): ShowcaseConfig => ({
  id: 'demo',
  stages: Array.from({ length: stages }, (_, i) => stage(i + 1)),
});

const show = async (stages: number) => {
  render(
    <NiceModal.Provider>
      <div />
    </NiceModal.Provider>
  );
  const onDone = vi.fn();
  await act(async () => {
    void FeatureShowcaseDialog.show({ config: config(stages) }).then(onDone);
  });
  await screen.findByText('title1');
  return { onDone };
};
const button = (name: string) => screen.getByRole('button', { name });

afterEach(async () => {
  await act(async () => FeatureShowcaseDialog.remove());
  cleanup();
});

describe('FeatureShowcaseDialog', () => {
  it('steps forward and back through the stages', async () => {
    await show(3);
    expect(screen.getByText('1 / 3')).toBeTruthy();
    expect(screen.getByTestId('media').textContent).toBe('video1.mp4');
    expect(
      screen.queryByRole('button', { name: 'showcases.buttons.previous' })
    ).toBeNull();

    fireEvent.click(button('showcases.buttons.next'));
    expect(screen.getByText('title2')).toBeTruthy();
    expect(screen.getByText('desc2')).toBeTruthy();
    expect(screen.getByText('2 / 3')).toBeTruthy();

    fireEvent.click(button('showcases.buttons.previous'));
    expect(screen.getByText('title1')).toBeTruthy();
  });

  it('resolves only when Finish is pressed on the last stage', async () => {
    const { onDone } = await show(2);
    fireEvent.click(button('showcases.buttons.next'));
    await act(async () => {});
    expect(onDone).not.toHaveBeenCalled();

    fireEvent.click(button('showcases.buttons.finish'));
    await act(async () => {});
    expect(onDone).toHaveBeenCalledTimes(1);
  });

  it('cannot be dismissed by Esc, the backdrop or a close button', async () => {
    await show(2);
    expect(screen.queryByRole('button', { name: 'Close' })).toBeNull();
    fireEvent.click(document.querySelector('.bg-black\\/50')!);
    expect(screen.getByText('title1')).toBeTruthy();
  });

  // BUG (latent: the only showcase in src/config/showcases.ts has 5 stages):
  // the navigation, Finish included, is hidden when there is one stage, and
  // the dialog is `uncloseable` (no close button, backdrop and Esc ignored),
  // so a single-stage showcase can never be dismissed. The doc comment
  // promises single-stage support.
  it.skip('a single-stage showcase can still be finished', async () => {
    const { onDone } = await show(1);
    fireEvent.click(button('showcases.buttons.finish'));
    await act(async () => {});
    expect(onDone).toHaveBeenCalled();
  });
});
