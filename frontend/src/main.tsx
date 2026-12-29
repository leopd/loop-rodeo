import React from 'react';
import ReactDOM from 'react-dom/client';
import App from './App.tsx';
// CSS is now imported by design scope components (LegacyDesignScope, NewDesignScope)
import { ClickToComponent } from 'click-to-react-component';
import {
  QueryClient,
  QueryClientProvider,
  QueryCache,
} from '@tanstack/react-query';
import { ErrorBoundary } from '@/components/ErrorBoundary';
// Import modal type definitions
import './types/modals';
import './styles/fonts';
import { startServerClockSync } from '@/lib/serverClock';

// Measure how far the browser's clock is from the server's before anything
// compares the two.
startServerClockSync();

export const queryClient = new QueryClient({
  queryCache: new QueryCache({
    onError: (error, query) => {
      console.error('[React Query Error]', {
        queryKey: query.queryKey,
        error: error,
        message: error instanceof Error ? error.message : String(error),
        stack: error instanceof Error ? error.stack : undefined,
      });
    },
  }),
  defaultOptions: {
    queries: {
      staleTime: 1000 * 60 * 5, // 5 minutes
      refetchOnWindowFocus: false,
    },
  },
});

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <QueryClientProvider client={queryClient}>
      <ErrorBoundary>
        <ClickToComponent />
        <App />
        {/*<TanStackDevtools plugins={[FormDevtoolsPlugin()]} />*/}
        {/* <ReactQueryDevtools initialIsOpen={false} /> */}
      </ErrorBoundary>
    </QueryClientProvider>
  </React.StrictMode>
);
