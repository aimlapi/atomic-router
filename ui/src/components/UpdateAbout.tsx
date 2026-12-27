import { A } from '@solidjs/router';
import { Show, createResource, createSignal } from 'solid-js';
import { Badge, Button, Card, CardContent, CardDescription, CardHeader, CardTitle, ErrorState, Icon } from '../uikit';
import { adminApi, errorText } from '../lib/api';
import { DocsLink } from './DocsLink';
import { formatRelative } from '../lib/format';
import { formatLocalTimestamp } from '../lib/time';
import { safeReleaseUrl, updateAllLabel, updateStatusColor } from '../lib/update';
import { toast } from '../lib/toast';

/** Settings / About area: router version, last check, and manual `POST /update/check`. */
export function UpdateAboutCard() {
  const [info, { mutate, refetch }] = createResource(async () => await adminApi.update.info());
  const [checking, setChecking] = createSignal(false);
  const [restoring, setRestoring] = createSignal(false);
  const [pluginUpdates, { mutate: mutatePlugins, refetch: refetchPlugins }] = createResource(async () => {
    try {
      return await adminApi.plugins.updates();
    } catch {
      return null;
    }
  });
  const [checkingPlugins, setCheckingPlugins] = createSignal(false);
  const [updatingPlugins, setUpdatingPlugins] = createSignal(false);

  const checkPlugins = async () => {
    setCheckingPlugins(true);
    try {
      const next = await adminApi.plugins.updatesCheck();
      mutatePlugins(next);
      if (!next.enabled) toast.info('Automatic plugin update checks are disabled in config');
      else if (next.available_count > 0) toast.info(`${next.available_count} plugin update(s) available`);
      else toast.success('All plugins are up to date');
    } catch (err) {
      toast.error(errorText(err));
      void refetchPlugins();
    } finally {
      setCheckingPlugins(false);
    }
  };

  const updateAllPlugins = async () => {
    setUpdatingPlugins(true);
    try {
      const result = await adminApi.plugins.updateAll();
      if (result.failed_count > 0) {
        const failed = result.results.filter((item) => item.status === 'failed');
        toast.error(
          `Updated ${result.updated_count} plugin(s), ${result.failed_count} failed` +
            (failed[0]?.error ? ` — ${failed[0].error.message}` : ''),
        );
      } else {
        toast.success(`Updated ${result.updated_count} plugin(s)`);
      }
      await refetchPlugins();
    } catch (err) {
      toast.error(errorText(err));
      void refetchPlugins();
    } finally {
      setUpdatingPlugins(false);
    }
  };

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
      toast.error(errorText(err));
      void refetch();
    } finally {
      setChecking(false);
    }
  };

  const restoreIgnored = async () => {
    setRestoring(true);
    try {
      const next = await adminApi.update.ignore(null);
      mutate(next);
      toast.success(
        next.ignored_version
          ? `Skipped version ${next.ignored_version}`
          : 'Skipped version cleared — this version is offered again',
      );
    } catch (err) {
      toast.error(errorText(err));
      void refetch();
    } finally {
      setRestoring(false);
    }
  };

  return (
    <Card>
      <CardHeader class="flex-row flex-wrap items-start justify-between gap-3">
        <div class="min-w-0">
          <CardTitle>About &amp; updates</CardTitle>
          <CardDescription class="mt-1.5">
            Router version, update channel and the last automatic update check. Updates never restart the router
            without confirmation. <DocsLink to="updates">Updates →</DocsLink> <DocsLink to="releaseSigning">Signing →</DocsLink>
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
                  <Badge color={updateStatusColor(value())}>{value().rolled_back ? 'rolled back' : value().status}</Badge>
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
                    ? `Last success ${formatLocalTimestamp(Date.parse(value().last_success_at!))} (local)`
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
                      <Show
                        when={safeReleaseUrl(latest().release_url)}
                        fallback={<span class="text-xs text-muted-foreground">Release notes (link unavailable)</span>}
                      >
                        {(url) => (
                          <a
                            href={url()}
                            target="_blank"
                            rel="noreferrer noopener"
                            class="inline-flex items-center gap-1 text-xs font-medium text-brand hover:underline"
                          >
                            Release notes
                            <Icon name="ph:arrow-square-out" class="size-3" />
                          </a>
                        )}
                      </Show>
                    </div>
                  )}
                </Show>
              </div>
              <Show when={value().ignored_version}>
                {(ignored) => (
                  <div class="flex flex-wrap items-center gap-2 text-xs text-muted-foreground sm:col-span-2 lg:col-span-4">
                    <span>
                      Skipped version: <span class="font-mono text-foreground">{ignored()}</span> — not offered
                      until a newer release appears.
                    </span>
                    <Button variant="outline" size="xs" loading={restoring()} onClick={() => void restoreIgnored()}>
                      <Icon name="ph:arrow-counter-clockwise" />
                      Offer this version again
                    </Button>
                  </div>
                )}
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
        <div class="mt-4 flex flex-col gap-2 rounded-lg border border-border bg-muted/30 px-3 py-2.5 sm:flex-row sm:items-center sm:justify-between">
          <div class="min-w-0 text-sm">
            <span class="font-medium text-foreground">Plugin updates</span>{' '}
            <Show
              when={pluginUpdates()}
              fallback={<span class="text-xs text-muted-foreground">unavailable</span>}
            >
              {(value) => (
                <span class="text-xs text-muted-foreground">
                  {value().available_count} available
                  <Show when={value().incompatible_count > 0}> · {value().incompatible_count} incompatible</Show>
                  {' · '}
                  {value().checked_at ? `last checked ${formatRelative(Date.parse(value().checked_at!))}` : 'never checked'}
                  <Show when={!value().enabled}> · auto checks off</Show>
                </span>
              )}
            </Show>
            <div class="mt-0.5 text-xs">
              <DocsLink to="pluginUpdates">Plugin updates →</DocsLink>
            </div>
          </div>
          <div class="flex flex-wrap items-center gap-2">
            <Button
              variant="outline"
              size="xs"
              loading={checkingPlugins()}
              onClick={() => void checkPlugins()}
            >
              <Icon name="ph:arrow-clockwise" />
              Check plugins
            </Button>
            <Show when={(pluginUpdates()?.available_count ?? 0) > 0}>
              <Button size="xs" loading={updatingPlugins()} onClick={() => void updateAllPlugins()}>
                <Icon name="ph:arrow-fat-up" />
                {updateAllLabel(pluginUpdates()!.available_count)}
              </Button>
            </Show>
            <A
              href="/plugins"
              class="inline-flex items-center gap-1 rounded-md px-2 py-1 text-xs font-medium text-brand hover:underline"
            >
              Open Plugins →
            </A>
          </div>
        </div>
        <Show when={info.loading && !info()}>
          <div class="h-16 animate-pulse rounded-lg bg-muted" />
        </Show>
      </CardContent>
    </Card>
  );
}
