import { Show, createResource, createSignal } from 'solid-js';
import { Badge, Button, Card, CardContent, CardDescription, CardHeader, CardTitle, ErrorState, Icon } from '../uikit';
import { adminApi, errorMessage } from '../lib/api';
import { formatRelative, formatTimestamp } from '../lib/format';
import { toast } from '../lib/toast';
import type { UpdateInfo } from '../lib/types';

function statusColor(info: UpdateInfo) {
  if (info.rolled_back || info.status === 'error') return 'red' as const;
  if (info.staged || info.restart_required) return 'green' as const;
  if (info.status === 'available' || info.status === 'downloading' || info.status === 'applying') return 'blue' as const;
  return 'gray' as const;
}

/** Settings / About area: router version, last check, and manual `POST /update/check`. */
export function UpdateAboutCard() {
  const [info, { mutate, refetch }] = createResource(async () => await adminApi.update.info());
  const [checking, setChecking] = createSignal(false);

  const check = async () => {
    setChecking(true);
    try {
      const next = await adminApi.update.check();
      mutate(next);
      if (!next.enabled) toast.info('Automatic updates are disabled in config');
      else if (next.latest) toast.info(`Update ${next.latest.version} is available`);
      else if (next.status === 'error' && next.last_error) toast.error(next.last_error.message);
      else toast.success('You are on the latest version');
    } catch (err) {
      toast.error(errorMessage(err));
      void refetch();
    } finally {
      setChecking(false);
    }
  };

  return (
    <Card>
      <CardHeader class="flex-row flex-wrap items-start justify-between gap-3">
        <div class="min-w-0">
          <CardTitle>About &amp; updates</CardTitle>
          <CardDescription class="mt-1.5">
            Router version, update channel and the last automatic update check. Updates never restart the router
            without confirmation.
          </CardDescription>
        </div>
        <Button variant="outline" size="sm" loading={checking()} onClick={() => void check()}>
          <Icon name="ph:arrow-clockwise" />
          Check now
        </Button>
      </CardHeader>
      <CardContent>
        <Show when={info.error}>
          <ErrorState error={info.error} onRetry={() => void refetch()} />
        </Show>
        <Show when={info()}>
          {(value) => (
            <div class="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
              <div class="flex flex-col gap-1">
                <span class="text-xs font-medium tracking-wide text-muted-foreground uppercase">Version</span>
                <div class="flex flex-wrap items-center gap-1.5">
                  <Badge color="dark-blue">v{value().current_version}</Badge>
                  <Badge color="gray">{value().channel}</Badge>
                </div>
              </div>
              <div class="flex flex-col gap-1">
                <span class="text-xs font-medium tracking-wide text-muted-foreground uppercase">Status</span>
                <div class="flex flex-wrap items-center gap-1.5">
                  <Badge color={statusColor(value())}>{value().rolled_back ? 'rolled back' : value().status}</Badge>
                  <Badge color={value().enabled ? 'green' : 'gray'}>
                    {value().enabled ? 'auto checks on' : 'auto checks off'}
                  </Badge>
                </div>
              </div>
              <div class="flex flex-col gap-1">
                <span class="text-xs font-medium tracking-wide text-muted-foreground uppercase">Last checked</span>
                <span class="text-sm text-foreground" title={value().checked_at ?? undefined}>
                  {value().checked_at ? formatRelative(Date.parse(value().checked_at!)) : 'never'}
                </span>
                <span class="text-xs text-muted-foreground">
                  {value().last_success_at
                    ? `Last success ${formatTimestamp(Date.parse(value().last_success_at!))}`
                    : 'No successful check yet'}
                </span>
              </div>
              <div class="flex flex-col gap-1">
                <span class="text-xs font-medium tracking-wide text-muted-foreground uppercase">Latest release</span>
                <Show
                  when={value().latest}
                  fallback={<span class="text-sm text-muted-foreground">Up to date</span>}
                >
                  {(latest) => (
                    <div class="flex flex-col gap-1">
                      <div class="flex flex-wrap items-center gap-1.5">
                        <Badge color={value().staged ? 'green' : 'blue'}>v{latest().version}</Badge>
                        <Show when={value().staged}>
                          <span class="text-xs text-success">staged</span>
                        </Show>
                      </div>
                      <a
                        href={latest().release_url}
                        target="_blank"
                        rel="noreferrer noopener"
                        class="inline-flex items-center gap-1 text-xs font-medium text-brand hover:underline"
                      >
                        Release notes
                        <Icon name="ph:arrow-square-out" class="size-3" />
                      </a>
                    </div>
                  )}
                </Show>
              </div>
              <Show when={value().ignored_version}>
                <div class="text-xs text-muted-foreground sm:col-span-2">
                  Skipped version: <span class="font-mono text-foreground">{value().ignored_version}</span> (a newer
                  version is offered again)
                </div>
              </Show>
              <Show when={value().last_error}>
                <div class="rounded-lg border border-destructive/40 bg-destructive/5 px-3 py-2 text-xs text-destructive sm:col-span-2 lg:col-span-4">
                  <span class="font-semibold">{value().last_error!.kind}</span>: {value().last_error!.message}
                </div>
              </Show>
              <Show when={value().plugin_error}>
                <div class="rounded-lg border border-warning/40 bg-warning/10 px-3 py-2 text-xs text-foreground sm:col-span-2 lg:col-span-4">
                  Plugin refresh warning: {value().plugin_error!.message}
                </div>
              </Show>
              <Show when={!value().enabled}>
                <div class="text-xs text-muted-foreground sm:col-span-2 lg:col-span-4">
                  Automatic update checks are disabled (<code>[update] enabled = false</code>). You can still check
                  now.
                </div>
              </Show>
            </div>
          )}
        </Show>
        <Show when={info.loading && !info()}>
          <div class="h-16 animate-pulse rounded-lg bg-muted" />
        </Show>
      </CardContent>
    </Card>
  );
}
