import { describe, expect, it } from 'vitest';
import { cn } from './utils';

describe('cn', () => {
  it('lets a later class win over an earlier one that sets the same thing', () => {
    // A component's base classes, then the caller's className.
    expect(cn('flex gap-3 flex-col sm:flex-row', 'flex-row gap-2')).toBe(
      'flex sm:flex-row flex-row gap-2'
    );
    expect(cn('flex sm:justify-end', 'sm:justify-start')).toBe(
      'flex sm:justify-start'
    );
    expect(cn('truncate', 'overflow-auto', 'truncate')).toBe('truncate');
  });

  it('keeps conditional classes and drops falsy ones', () => {
    const disabled = false;
    expect(cn('p-1', disabled && 'p-2', undefined, { 'p-3': true })).toBe(
      'p-3'
    );
  });

  it('keeps a leading-* class before a later text size', () => {
    // In the CSS a leading-* class beats text-* in any order.
    expect(cn('leading-none', 'text-sm')).toBe('leading-none text-sm');
  });

  it('knows the custom theme names', () => {
    // Font size and colour, not two colours.
    expect(cn('text-cta', 'text-high')).toBe('text-cta text-high');
    // Border width and colour.
    expect(cn('border-base', 'border-border')).toBe(
      'border-base border-border'
    );
    // Background image and colour.
    expect(cn('bg-diagonal-lines', 'bg-primary')).toBe(
      'bg-diagonal-lines bg-primary'
    );
    // Custom spacing merges like the built-in scale.
    expect(cn('p-half', 'p-base')).toBe('p-base');
    expect(cn('size-icon-sm', 'size-4')).toBe('size-4');
    expect(cn('w-chat', 'w-full')).toBe('w-full');
  });

  it('leaves classes it does not know alone', () => {
    expect(cn('animate-in fade-in-0', 'touch:px-3 px-2')).toBe(
      'animate-in fade-in-0 touch:px-3 px-2'
    );
  });
});
