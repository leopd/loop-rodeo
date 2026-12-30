import { useRef } from 'react';
import { Outlet, useLocation, useSearchParams } from 'react-router-dom';
import { DevBanner } from '@/components/DevBanner';
import { LooptagAliasGate } from '@/components/looptags/LooptagAliasGate';
import { Navbar } from '@/components/layout/Navbar';
import { useAppHeight } from '@/hooks/useAppHeight';
import { useIsPhone } from '@/hooks/useIsPhone';
import { shouldHideNavbar } from '@/utils/navbarVisibility';

export function NormalLayout() {
  const [searchParams] = useSearchParams();
  const { pathname } = useLocation();
  const isPhone = useIsPhone();
  const shellRef = useRef<HTMLDivElement>(null);
  useAppHeight(shellRef);

  const hideNavbar = shouldHideNavbar({
    view: searchParams.get('view'),
    pathname,
    isPhone,
  });

  return (
    <>
      {/* 100dvh until useAppHeight has measured; plain h-screen is taller
          than the visible page on phones. */}
      <div
        ref={shellRef}
        className="flex flex-col h-screen"
        style={{ height: 'var(--app-height, 100dvh)' }}
      >
        <DevBanner />
        {!hideNavbar && <Navbar />}
        <div className="flex-1 overflow-auto">
          <Outlet />
        </div>
      </div>
      <LooptagAliasGate />
    </>
  );
}
