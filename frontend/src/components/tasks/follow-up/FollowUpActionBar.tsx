import type { ReactNode } from 'react';

export function FollowUpActionBar({
  primary,
  children,
}: {
  primary?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="flex flex-row gap-2 items-center">
      {primary != null && (
        <div className="order-last flex items-center gap-2">{primary}</div>
      )}
      {children}
    </div>
  );
}
