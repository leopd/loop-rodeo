import { afterEach, describe, expect, it } from 'vitest';
import { act, cleanup, renderHook } from '@testing-library/react';
import { useVariant } from './useVariant';

afterEach(cleanup);

type Props = { processVariant: string | null; scratchVariant?: string | null };

const mount = (props: Props) =>
  renderHook((p: Props) => useVariant(p), { initialProps: props });

describe('useVariant', () => {
  it('starts from the process variant when nothing is saved', () => {
    const { result } = mount({ processVariant: 'HIGH' });
    expect(result.current.selectedVariant).toBe('HIGH');
  });

  it('prefers a saved variant, even a saved null', () => {
    expect(
      mount({ processVariant: 'HIGH', scratchVariant: 'LOW' }).result.current
        .selectedVariant
    ).toBe('LOW');
    expect(
      mount({ processVariant: 'HIGH', scratchVariant: null }).result.current
        .selectedVariant
    ).toBeNull();
  });

  it('follows its inputs until the user picks one', () => {
    const { result, rerender } = mount({ processVariant: 'A' });
    rerender({ processVariant: 'B' });
    expect(result.current.selectedVariant).toBe('B');
    rerender({ processVariant: 'B', scratchVariant: 'S' });
    expect(result.current.selectedVariant).toBe('S');

    act(() => result.current.setSelectedVariant('USER'));
    expect(result.current.selectedVariant).toBe('USER');

    rerender({ processVariant: 'C', scratchVariant: 'T' });
    expect(result.current.selectedVariant).toBe('USER');
  });
});
