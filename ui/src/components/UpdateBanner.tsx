import { Show, createEffect, createSignal, onCleanup, onMount } from 'solid-js';
import { Button, Icon, Modal, Spinner, cn } from '../uikit';
import { adminApi, checkHealth, errorMessage } from '../lib/api';
import { formatBytes, formatRelative } from '../lib/format';
import { toast } from '../lib/toast';
import type { UpdateInfo } from '../lib/types';

const POLL_MS = 30_000;
const HEALTH_POLL_MS = 500;
const HEALTH_TIMEOUT_MS = 45_000;

function isVisible(info: UpdateInfo | null): boolean {
  if (!info) return false;
  if (info.applying || info.status === 'applying') return true;
  if (info.rolled_back || info.status === 'error') return true;
  if (info.status === 'idle' && !info.latest && !info.restart_required) return false;
  if (info.status === 'checking' && !info.latest) return false;
  return Boolean(info.latest || info.staged || info.restart_required || info.download || info.status === 'available' || info.status === 'downloading' || info.status === 'staged');
}

/** Global update banner driven by GET /api/v1/admin/update (r1 §8.4 / r6 §7.2). */
export function UpdateBanner() {
  const [info, setInfo] = createSignal<UpdateInfo | null>(null);
  const [busy, setBusy] = createSignal(false);
  const [laterVersion, setLaterVersion] = createSignal<string | null>(null);
  const [confirmOpen, setConfirmOpen] = createSignal(false);
  const [restarting, setRestarting] = createSignal(false);
  const [restartTarget, setRestartTarget] = createSignal<string | null>(null);
  const [timeoutError, setTimeoutError] = createSignal<string | null>(null);
  let healthTimer: number | null = null;
  let disposed = false;

  const refresh = async () => {
    try {
      const next = await adminApi.update.info();
      if (!disposed) setInfo(next);
      return next;
    } catch {
      return null;
    }
  };

  const stopHealthPoll = () => {
    if (healthTimer !== null) {
      window.clearInterval(healthTimer);
      healthTimer = null;
    }
  };

  const finishUpdate = async (fromVersion: string, target: string | null) => {
    const next = await refresh();
    if (!next) return false;
    if (next.applying || next.status === 'applying') return false;
    // The router is back: clear the restarting state and toast only if the version changed.
    setRestarting(false);
    setRestartTarget(null);
    setTimeoutError(null);
    if (fromVersion && next.current_version !== fromVersion) {
      toast.success(`Updated to ${next.current_version}`);
    } else if (target && next.current_version === target) {
      toast.success(`Updated to ${next.current_version}`);
    }
    return true;
  };

  const pollHealth = (fromVersion: string, target: string | null) => {
    stopHealthPoll();
    const started = Date.now();
    healthTimer = window.setInterval(async () => {
      if (disposed) return;
      if (Date.now() - started > HEALTH_TIMEOUT_MS) {
        stopHealthPoll();
        setRestarting(false);
        setTimeoutError(
          'Router did not come back on this address — run `atomic-router connect` to find the live URLs and admin token path, or check `atomic-router service status`.',
        );
        return;
      }
      const healthy = await checkHealth();
      if (!healthy) return;
      const done = await finishUpdate(fromVersion, target);
      if (done) stopHealthPoll();
    }, HEALTH_POLL_MS);
  };

  const beginRestartWatch = (fromVersion: string, target: string | null, restartInMs: number) => {
    stopHealthPoll();
    setRestarting(true);
    setRestartTarget(target);
    setTimeoutError(null);
    window.setTimeout(() => {
      if (!disposed && restarting()) pollHealth(fromVersion, target);
    }, Math.max(0, restartInMs) + 400);
  };

  const check = async () => {
    setBusy(true);
    try {
      const next = await adminApi.update.check();
      setInfo(next);
      if (next.enabled === false) toast.info('Update checks are disabled in config');
      else if (next.latest) toast.info(`Update ${next.latest.version} is available`);
      else if (next.status === 'error' && next.last_error) toast.error(next.last_error.message);
      else toast.success('You are on the latest version');
    } catch (err) {
      toast.error(errorMessage(err));
      await refresh();
    } finally {
      setBusy(false);
    }
  };

  const apply = async () => {
    setConfirmOpen(false);
    setBusy(true);
    try {
      const response = await adminApi.update.apply();
      await refresh();
      beginRestartWatch(response.from_version, response.to_version, response.restart_in_ms);
    } catch (err) {
      toast.error(errorMessage(err));
      await refresh();
    } finally {
      setBusy(false);
    }
  };

  const ignore = async (version: string) => {
    setBusy(true);
    try {
      const next = await adminApi.update.ignore(version);
      setInfo(next);
      toast.success(`Skipped version ${version}`);
    } catch (err) {
      toast.error(errorMessage(err));
      await refresh();
    } finally {
      setBusy(false);
    }
  };

  onMount(() => {
    void refresh();
  });

  // Poll every ~30 s while the banner is visible and the tab is visible.
  createEffect(() => {
    if (!visible()) return;
    const timer = window.setInterval(() => {
      if (document.visibilityState === 'hidden') return;
      if (restarting()) return;
      void refresh();
    }, POLL_MS);
    onCleanup(() => window.clearInterval(timer));
  });

  onCleanup(() => {
    disposed = true;
    stopHealthPoll();
  });

  const visible = () => {
    if (restarting() || timeoutError()) return true;
    const current = info();
    if (!current || !isVisible(current)) return false;
    if (current.latest && laterVersion() === current.latest.version) return false;
    return true;
  };

  const latestVersion = () => info()?.latest?.version ?? null;
  const staged = () => Boolean(info()?.staged || info()?.restart_required);
  const applying = () =>
    (restarting() || Boolean(info()?.applying) || info()?.status === 'applying') && !timeoutError();
  const errored = () => Boolean(info()?.rolled_back || info()?.status === 'error');
  const downloading = () => info()?.status === 'downloading' || Boolean(info()?.download);
  const progressPct = () => {
    const download = info()?.download;
    if (!download) return 0;
    if (!download.total || download.total <= 0) return 0;
    return Math.min(100, Math.max(0, (download.bytes / download.total) * 100));
  };

  return (
    <Show when={visible()}>
      <div class="mx-auto w-full max-w-[1440px] px-4 pt-4 sm:px-6 lg:px-8">
        <div
          role="status"
          class={cn(
            'flex flex-col gap-2 rounded-xl border px-4 py-3 text-sm shadow-xs',
            errored() ? 'border-destructive/40 bg-destructive/5' : 'border-brand/30 bg-brand/5',
          )}
        >
          <Show when={applying()}>
            <div class="flex flex-wrap items-center gap-2">
              <Spinner class="size-4 text-brand" />
              <span class="font-medium text-foreground">
                {restarting() || info()?.applying
                  ? `Restarting atomic-router${restartTarget() ? ` to v${restartTarget()}` : ''}…`
                  : 'Applying update…'}
              </span>
              <span class="text-xs text-muted-foreground">
                Waiting for the router to come back on this address (up to 45 s).
              </span>
            </div>
          </Show>

          <Show when={!applying() && timeoutError()}>
            <div class="flex flex-wrap items-center gap-2 text-xs text-destructive">
              <Icon name="ph:warning" class="size-4" />
              <span class="min-w-0 flex-1">{timeoutError()}</span>
              <Button
                variant="outline"
                size="xs"
                loading={busy()}
                onClick={() => {
                  setTimeoutError(null);
                  void check();
                }}
              >
                Retry
              </Button>
            </div>
          </Show>

          <Show when={!applying() && !timeoutError() && errored()}>
            <div class="flex flex-wrap items-start gap-2">
              <Icon name="ph:warning" class="mt-0.5 size-4 shrink-0 text-destructive" />
              <div class="min-w-0 flex-1">
                <div class="font-medium text-foreground">
                  {info()?.rolled_back ? 'Update rolled back' : 'Update error'}
                </div>
                <div class="mt-0.5 text-xs break-words text-muted-foreground">
                  {info()?.rolled_back && !info()?.last_error
                    ? 'The previous version was restored after the new version failed to start.'
                    : (info()?.last_error?.message ?? 'The update check or download failed.')}
                  <Show when={info()?.last_error?.kind}>
                    <span class="ml-1 font-mono text-[11px]">({info()!.last_error!.kind})</span>
                  </Show>
                </div>
              </div>
              <Button variant="outline" size="xs" loading={busy()} onClick={() => void check()}>
                <Icon name="ph:arrow-clockwise" />
                Retry
              </Button>
            </div>
          </Show>

          <Show when={!applying() && !timeoutError() && !errored() && staged()}>
            <div class="flex flex-wrap items-center gap-2">
              <Icon name="ph:cloud-arrow-down" class="size-4 shrink-0 text-brand" />
              <div class="min-w-0 flex-1">
                <span class="font-medium text-foreground">
                  Update {latestVersion() ? `v${latestVersion()}` : ''} ready to install
                </span>
                <span class="ml-2 text-xs text-muted-foreground">
                  Current v{info()?.current_version}
                </span>
              </div>
              <div class="flex flex-wrap items-center gap-2">
                <Button size="xs" onClick={() => setConfirmOpen(true)} disabled={busy()}>
                  Restart &amp; update
                </Button>
                <Show when={info()?.latest?.release_url}>
                  <Button
                    variant="outline"
                    size="xs"
                    href={info()!.latest!.release_url}
                    target="_blank"
                    rel="noreferrer noopener"
                  >
                    Release notes
                    <Icon name="ph:arrow-square-out" class="size-3.5" />
                  </Button>
                </Show>
                <Button variant="ghost" size="xs" onClick={() => setLaterVersion(latestVersion())}>
                  Later
                </Button>
                <Show when={latestVersion()}>
                  <Button variant="ghost" size="xs" loading={busy()} onClick={() => void ignore(latestVersion()!)}>
                    Skip this version
                  </Button>
                </Show>
              </div>
            </div>
            <Show when={info()?.plugin_error}>
              <div class="text-xs text-muted-foreground">
                Plugin refresh warning: {info()!.plugin_error!.message}
              </div>
            </Show>
          </Show>

          <Show when={!applying() && !timeoutError() && !errored() && !staged()}>
            <div class="flex flex-wrap items-center gap-2">
              <Show
                when={downloading()}
                fallback={<Icon name="ph:cloud-arrow-down" class="size-4 shrink-0 text-brand" />}
              >
                <Spinner class="size-4 text-brand" />
              </Show>
              <div class="min-w-0 flex-1">
                <span class="font-medium text-foreground">
                  {downloading()
                    ? `Downloading update${latestVersion() ? ` v${latestVersion()}` : ''}…`
                    : `Update${latestVersion() ? ` v${latestVersion()}` : ''} available`}
                </span>
                <Show when={downloading() && info()?.download}>
                  <span class="ml-2 text-xs text-muted-foreground">
                    {formatBytes(info()!.download!.bytes)}
                    {info()!.download!.total ? ` / ${formatBytes(info()!.download!.total!)}` : ''}
                  </span>
                </Show>
              </div>
              <div class="flex flex-wrap items-center gap-2">
                <Show when={info()?.latest?.release_url}>
                  <Button
                    variant="outline"
                    size="xs"
                    href={info()!.latest!.release_url}
                    target="_blank"
                    rel="noreferrer noopener"
                  >
                    Release notes
                    <Icon name="ph:arrow-square-out" class="size-3.5" />
                  </Button>
                </Show>
                <Button variant="ghost" size="xs" loading={busy()} onClick={() => void check()}>
                  <Icon name="ph:arrow-clockwise" />
                  Retry
                </Button>
              </div>
            </div>
            <Show when={downloading()}>
              <div class="h-1.5 w-full overflow-hidden rounded-full bg-muted">
                <div
                  class={cn('h-full rounded-full bg-brand transition-[width] duration-300', !info()?.download?.total && 'animate-pulse')}
                  style={{ width: info()?.download?.total ? `${progressPct()}%` : '35%' }}
                />
              </div>
            </Show>
            <Show when={info()?.checked_at}>
              <div class="text-xs text-muted-foreground">Last checked {formatRelative(Date.parse(info()!.checked_at!))}</div>
            </Show>
          </Show>
        </div>
      </div>

      <Modal
        open={confirmOpen()}
        onClose={() => setConfirmOpen(false)}
        title="Restart atomic-router?"
        description="Requests in flight get up to 10 s to finish. The router restarts on the same address and this UI reconnects automatically."
        class="max-w-md"
        footer={
          <>
            <Button variant="outline" size="md" onClick={() => setConfirmOpen(false)} disabled={busy()}>
              Cancel
            </Button>
            <Button size="md" loading={busy()} onClick={() => void apply()}>
              Restart &amp; update
            </Button>
          </>
        }
      >
        <div class="text-sm text-muted-foreground">
          <Show when={latestVersion()}>
            <span>
              Install v{latestVersion()} over v{info()?.current_version} and restart.
            </span>
          </Show>
        </div>
      </Modal>
    </Show>
  );
}
