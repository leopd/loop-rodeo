import { useEffect, useRef } from 'react';
import { Loader2, RefreshCw } from 'lucide-react';
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card';
import { Button } from '@/components/ui/button';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { useModelDiscoveryRun } from '@/hooks/useModelDiscoveryRun';
import type { DiscoveryLogLevel } from 'shared/types';
import {
  hasFailures,
  notableAgents,
  summarize,
} from '@/utils/modelDiscovery';

const LEVEL_CLASS: Record<DiscoveryLogLevel, string> = {
  info: 'text-muted-foreground',
  warn: 'text-yellow-600 dark:text-yellow-500',
  error: 'text-destructive',
};

/**
 * A level the backend adds later would otherwise index to `undefined` and render
 * the line unstyled against the card background. Fall back to the plain style so
 * a newer server's output stays legible on an older frontend.
 */
function levelClass(level: DiscoveryLogLevel): string {
  return LEVEL_CLASS[level] ?? LEVEL_CLASS.info;
}

/**
 * Manual model discovery: probe the installed agents, watch it happen, then
 * decide whether to keep the result.
 *
 * Discovery does not run at startup — the models file on disk is the source of
 * truth — so this is the only thing that refreshes the model list.
 */
export function ModelDiscoveryCard() {
  const { phase, log, summary, error, isCommitting, start, accept, discard } =
    useModelDiscoveryRun();
  const logEndRef = useRef<HTMLDivElement | null>(null);

  // Follow the tail while probes are still reporting.
  useEffect(() => {
    if (phase === 'running') {
      logEndRef.current?.scrollIntoView({ block: 'end' });
    }
  }, [log.length, phase]);

  const isRunning = phase === 'running';
  const isAwaiting = phase === 'awaiting-confirmation';

  return (
    <Card>
      <CardHeader>
        <CardTitle>Available models</CardTitle>
        <CardDescription>
          Ask each installed agent which models it supports. Nothing changes
          until you accept the result, and the previous model list is kept as a
          timestamped file so you can revert.
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-4">
        <Button
          onClick={start}
          disabled={isRunning || isCommitting}
          variant="outline"
        >
          {isRunning ? (
            <Loader2 className="mr-2 h-4 w-4 animate-spin" />
          ) : (
            <RefreshCw className="mr-2 h-4 w-4" />
          )}
          {isRunning ? 'Checking…' : 'Check for new models'}
        </Button>

        {log.length > 0 && (
          <div
            className="max-h-64 overflow-y-auto rounded border bg-muted/40 p-3 font-mono text-xs"
            role="log"
            aria-label="Model discovery log"
            aria-live="polite"
          >
            {log.map((line) => (
              <div key={line.id} className={levelClass(line.level)}>
                {line.message}
              </div>
            ))}
            <div ref={logEndRef} />
          </div>
        )}

        {error && (
          <Alert variant="destructive">
            <AlertDescription>{error}</AlertDescription>
          </Alert>
        )}

        {isAwaiting && summary && (
          <div className="space-y-3 rounded border p-3">
            <p className="text-sm font-medium">{summarize(summary)}</p>

            {notableAgents(summary).length > 0 && (
              <ul className="space-y-1 text-sm">
                {notableAgents(summary).map((agent) => (
                  <li key={agent.executor}>
                    <span className="font-medium">{agent.executor}</span>
                    {agent.error ? (
                      <span className="text-destructive">
                        {' '}
                        — {agent.error}
                      </span>
                    ) : (
                      <span className="text-muted-foreground">
                        {agent.added.length > 0 &&
                          ` +${agent.added.join(', +')}`}
                        {agent.removed.length > 0 &&
                          ` −${agent.removed.join(', −')}`}
                      </span>
                    )}
                  </li>
                ))}
              </ul>
            )}

            {hasFailures(summary) && (
              <Alert variant="destructive">
                <AlertDescription>
                  Some agents could not be probed. Their existing models are
                  kept as-is, but the result may be incomplete.
                </AlertDescription>
              </Alert>
            )}

            {summary.backup_path && (
              <p className="text-xs text-muted-foreground">
                Current list will be saved to{' '}
                <code className="break-all">{summary.backup_path}</code>
              </p>
            )}

            <p className="text-sm font-medium">Should we take the new config?</p>
            <div className="flex gap-2">
              <Button onClick={accept} disabled={isCommitting}>
                {isCommitting && (
                  <Loader2 className="mr-2 h-4 w-4 animate-spin" />
                )}
                Take the new config
              </Button>
              <Button
                onClick={discard}
                disabled={isCommitting}
                variant="outline"
              >
                Discard
              </Button>
            </div>
          </div>
        )}
      </CardContent>
    </Card>
  );
}
