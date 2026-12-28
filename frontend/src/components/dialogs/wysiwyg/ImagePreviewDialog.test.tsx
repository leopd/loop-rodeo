import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import NiceModal from '@ebay/nice-modal-react';
import { afterEach, describe, expect, it } from 'vitest';
import {
  ImagePreviewDialog,
  type ImagePreviewDialogProps,
} from './ImagePreviewDialog';

const show = async (props: Partial<ImagePreviewDialogProps> = {}) => {
  render(
    <NiceModal.Provider>
      <div />
    </NiceModal.Provider>
  );
  await act(async () => {
    void ImagePreviewDialog.show({
      imageUrl: '/api/images/1/file',
      altText: 'screenshot',
      ...props,
    });
  });
  return screen.findByAltText('screenshot') as Promise<HTMLImageElement>;
};

afterEach(async () => {
  await act(async () => ImagePreviewDialog.remove());
  cleanup();
});

describe('ImagePreviewDialog', () => {
  it('shows the image with its name, format and size', async () => {
    const img = await show({
      fileName: 'shot.png',
      format: 'png',
      sizeBytes: 2048n,
    });
    expect(img.getAttribute('src')).toBe('/api/images/1/file');
    expect(screen.getByText('shot.png')).toBeTruthy();
    expect(screen.getByText('PNG · 2.0 KB')).toBeTruthy();
  });

  it('leaves out the header and footer when it knows nothing else', async () => {
    await show();
    expect(screen.queryByRole('heading')).toBeNull();
    expect(screen.queryByText(/·|KB|PNG/)).toBeNull();
  });

  it('keeps the image hidden until it has loaded', async () => {
    const img = await show();
    expect(img.className).toContain('opacity-0');
    fireEvent.load(img);
    expect(img.className).toContain('opacity-100');
  });

  it('closes from the close button', async () => {
    await show();
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    await act(async () => {});
    expect(screen.queryByAltText('screenshot')).toBeNull();
  });
});
