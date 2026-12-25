import {
  Children,
  isValidElement,
  type ReactElement,
  type ReactNode,
} from 'react';

// A stand-in for `@/components/ui/select` (Radix Select), which can't be
// driven in jsdom: it opens on pointer events jsdom doesn't implement and
// renders its options in a portal only while open. This renders a native
// <select> instead, so a test can find it by its label and pick a value with
// `fireEvent.change(select, { target: { value } })`. Use it with
//   vi.mock('@/components/ui/select', () => import('@/test/SelectStub'));

interface SelectProps {
  value?: string;
  onValueChange?: (value: string) => void;
  disabled?: boolean;
  children?: ReactNode;
}

export function Select({
  value,
  onValueChange,
  disabled,
  children,
}: SelectProps) {
  // The trigger carries the id that the page's <Label htmlFor> points at.
  let id: string | undefined;
  Children.forEach(children, (child) => {
    if (isValidElement(child) && child.type === SelectTrigger) {
      id = (child as ReactElement<{ id?: string }>).props.id;
    }
  });
  return (
    <select
      id={id}
      value={value ?? ''}
      disabled={disabled}
      onChange={(e) => onValueChange?.(e.target.value)}
    >
      <option value="" disabled />
      {children}
    </select>
  );
}

// Rendered by Select itself (see above), so these show nothing.
export function SelectTrigger() {
  return null;
}

export function SelectValue() {
  return null;
}

export function SelectContent({ children }: { children?: ReactNode }) {
  return <>{children}</>;
}

export function SelectItem({
  value,
  disabled,
  children,
}: {
  value: string;
  disabled?: boolean;
  children?: ReactNode;
}) {
  return (
    <option value={value} disabled={disabled}>
      {children}
    </option>
  );
}

export function SelectGroup({ children }: { children?: ReactNode }) {
  return <>{children}</>;
}

export const SelectLabel = () => null;
export const SelectSeparator = () => null;
export const SelectScrollUpButton = () => null;
export const SelectScrollDownButton = () => null;
