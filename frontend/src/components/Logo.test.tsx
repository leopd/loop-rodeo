import { render } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { Logo } from './Logo';

describe('Logo', () => {
  it('is labelled with the product name', () => {
    const { container } = render(<Logo />);
    const svg = container.querySelector('svg')!;
    expect(svg.getAttribute('role')).toBe('img');
    expect(svg.getAttribute('aria-label')).toBe('Loop Rodeo');
  });

  // The "OO" is a stroked line, which the `.logo` fill rule does not reach.
  // A hard-coded colour there would vanish against one of the two themes.
  it('takes every colour from the theme', () => {
    const { container } = render(<Logo />);
    const paths = [...container.querySelectorAll('path')];
    const stroked = paths.filter((p) => p.getAttribute('stroke-width'));
    expect(stroked).toHaveLength(1);
    expect(stroked[0].getAttribute('class')).toContain('stroke-foreground');
    for (const path of paths) {
      expect(path.getAttribute('stroke')).toBeNull();
      expect(['none', null]).toContain(path.getAttribute('fill'));
    }
  });
});
