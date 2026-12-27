import { Show, createEffect, createResource, createSignal, onCleanup } from 'solid-js';
import { Badge, Button, ErrorState, Icon, Input, Spinner } from '../uikit';
import { DocsLink } from './DocsLink';
import { adminApi, errorText } from '../lib/api';
import { formatRelative, formatTimestamp } from '../lib/format';
import {
  OAUTH_POLL_MS,
  oauthExpired,
  oauthScopeLabel,
  oauthStateLabel,
  oauthStatusColor,
  oauthTimeMs,
  shouldPollOauth,
} from '../lib/oauth';
import { toast } from '../lib/toast';
import type { OauthStartResult, OauthStatus } from '../lib/types';

function safeHttpsUrl(value: string | null | undefined): string | null {
  if (!value) return null;
  try {
    const url = new URL(value);
    return url.protocol === 'https:' || url.protocol === 'http:' ? url.href : null;
  } catch {
    return null;
  }
}

/** OAuth connection control for a plugin `kind: "oauth"` setting (ops 36–39, D270–D272):
 * status badge, Connect (authorization URL / device code), paste-redirect completion,
 * Disconnect, and a 1.5 s status poll while a flow is pending. Tokens are never shown. */
export function OauthSettingControl(props: {
  pluginId: string;
  onChanged?: () => void;
  onStatus?: (status: OauthStatus) => void;
}) {
  const [status, { mutate, refetch }] = createResource(() => props.pluginId, (id) => adminApi.oauth.status(id));
  const [flow, setFlow] = createSignal<OauthStartResult | null>(null);
  const [error, setError] = createSignal<unknown>(null);
  const [paste, setPaste] = createSignal('');
  const [starting, setStarting] = createSignal(false);
  const [completing, setCompleting] = createSignal(false);
  const [disconnecting, setDisconnecting] = createSignal(false);
  const [cancelling, setCancelling] = createSignal(false);

  // Report every loaded/updated status to the parent (PluginDetail derives the catalog
  // OAuth connection state from it without a second status fetch, D336).
  createEffect(() => {
    const current = status();
    if (current) props.onStatus?.(current);
  });

  // D307: edge-triggered `onChanged` — ignore the initial load and fire only on a real
  // transition into `connected` (a remount with an already-connected status must not
  // refetch the parent, which would dispose/recreate this card).
  let previous: string | undefined;
  createEffect(() => {
    const current = status();
    if (!current) return; // loading: not disconnected
    const next = current.status;
    if (previous !== undefined && previous !== 'connected' && next === 'connected') {
      props.onChanged?.();
    }
    previous = next;
  });

  // Poll while pending; stop on connected/failed/expired, on expires_at, and on unmount.
  // F1: when the flow reaches its expires_at, do a final refetch so the server moves the
  // status to `expired` and Connect unlocks (and schedule that refetch exactly at expiry).
  createEffect(() => {
    const current = status();
    if (!current || current.status !== 'pending') return;
    let intervalTimer: number | undefined;
    let expiryTimer: number | undefined;
    if (shouldPollOauth(current)) {
      intervalTimer = window.setInterval(() => {
        if (shouldPollOauth(status())) {
          void refetch();
        } else {
          if (intervalTimer !== undefined) window.clearInterval(intervalTimer);
          void refetch();
        }
      }, OAUTH_POLL_MS);
    }
    const expires = oauthTimeMs(current.flow?.expires_at ?? current.expires_at);
    if (expires !== null) {
      const delay = Math.max(0, expires - Date.now()) + 50;
      expiryTimer = window.setTimeout(() => void refetch(), delay);
    }
    onCleanup(() => {
      if (intervalTimer !== undefined) window.clearInterval(intervalTimer);
      if (expiryTimer !== undefined) window.clearTimeout(expiryTimer);
    });
  });

  const start = async () => {
    setStarting(true);
    setError(null);
    try {
      const next = await adminApi.oauth.start(props.pluginId, { flow: 'authorization_code', open_browser: true });
      setFlow(next);
      if (next.status === 'connected') {
        toast.success('Connected');
        await refetch();
      } else {
        void refetch();
      }
    } catch (err) {
      setError(err);
      toast.error(errorText(err));
    } finally {
      setStarting(false);
    }
  };

  const complete = async () => {
    const value = paste().trim();
    if (!value) {
      setError(new Error('Paste the full redirect URL from the browser address bar first.'));
      return;
    }
    setCompleting(true);
    setError(null);
    try {
      const next = await adminApi.oauth.complete(props.pluginId, value);
      mutate(next);
      setPaste('');
      if (next.status === 'connected') {
        setFlow(null);
        toast.success('Connected');
      } else if (next.last_error) {
        toast.error(next.last_error);
      }
    } catch (err) {
      setError(err);
      toast.error(errorText(err));
    } finally {
      setCompleting(false);
    }
  };

  const disconnect = async () => {
    setDisconnecting(true);
    setError(null);
    try {
      await adminApi.oauth.disconnect(props.pluginId);
      setFlow(null);
      setPaste('');
      const next = await adminApi.oauth.status(props.pluginId).catch(() => null);
      if (next) mutate(next);
      else void refetch();
      toast.success('Disconnected');
      props.onChanged?.();
    } catch (err) {
      setError(err);
      toast.error(errorText(err));
    } finally {
      setDisconnecting(false);
    }
  };

  const cancel = async () => {
    setCancelling(true);
    setError(null);
    try {
      await adminApi.oauth.cancel(props.pluginId);
      setFlow(null);
      setPaste('');
      await refetch();
      toast.info('Authorization cancelled');
    } catch (err) {
      setError(err);
      toast.error(errorText(err));
    } finally {
      setCancelling(false);
    }
  };

  const current = () => status();
  const statusExpired = () =>
    current()?.status === 'pending' &&
    current()?.flow !== undefined &&
    oauthExpired(current()!.flow?.expires_at);
  const pending = () =>
    !statusExpired() &&
    !flowExpired() &&
    (current()?.status === 'pending' || flow()?.status === 'pending');
  const pendingExpired = () => statusExpired() || flowExpired();
  const startOver = () => {
    setFlow(null);
    void refetch();
  };
  const authUrl = () =>
    safeHttpsUrl(flow()?.authorization_url ?? current()?.flow?.authorization_url ?? null);
  const userCode = () => flow()?.user_code ?? current()?.flow?.user_code ?? null;
  const verificationUri = () =>
    safeHttpsUrl(
      flow()?.verification_uri_complete ??
        flow()?.verification_uri ??
        current()?.flow?.verification_uri_complete ??
        current()?.flow?.verification_uri ??
        null,
    );
  const redirectUri = () => flow()?.redirect_uri ?? current()?.redirect_uri ?? null;
  const expiryMs = () => oauthTimeMs(current()?.expires_at ?? current()?.flow?.expires_at);
  const flowExpiryMs = () => oauthTimeMs(flow()?.expires_at);
  const flowExpired = () => flowExpiryMs() !== null && oauthExpired(flow()?.expires_at);

  return (
    <div class="flex flex-col gap-3">
      <div class="flex flex-wrap items-center gap-2">
        <Show
          when={current()}
          fallback={
            <Badge color="gray">checking…</Badge>
          }
        >
          <Badge color={oauthStatusColor(current()?.status)}>{oauthStateLabel(current()?.status)}</Badge>
        </Show>
        <Show when={current()?.connected}>
          <span class="text-xs text-muted-foreground">Tokens are stored by the router and never shown here.</span>
        </Show>
        <Show when={current()?.connected && current()?.status === 'pending'}>
          <span class="text-xs text-muted-foreground">The existing connection stays active while reconnecting.</span>
        </Show>
        <Show when={current()?.issuer}>
          <span class="text-xs text-muted-foreground">issuer {current()!.issuer}</span>
        </Show>
        <DocsLink to="oauth">OAuth connections →</DocsLink>
      </div>

      <Show when={oauthScopeLabel(current()?.scope)}>
        {(scope) => (
          <div class="text-xs text-muted-foreground">
            Scope: <code class="font-mono text-foreground">{scope()}</code>
          </div>
        )}
      </Show>

      <Show when={current()?.expires_at}>
        <div class="text-xs text-muted-foreground">
          Access token expires {formatTimestamp(expiryMs())}
          <Show when={!oauthExpired(current()!.expires_at)}>
            {' '}
            ({formatRelative(expiryMs())})
          </Show>
        </div>
      </Show>

      <Show when={current()?.last_error}>
        <div class="rounded-lg border border-warning/40 bg-warning/10 px-3 py-2 text-xs text-foreground">
          Last error: {current()!.last_error}
        </div>
      </Show>

      <Show when={current()?.status === 'needs_reauth'}>
        <div class="rounded-lg border border-warning/40 bg-warning/10 px-3 py-2 text-xs text-foreground">
          The grant needs re-authorization — click Connect to sign in again.
        </div>
      </Show>

      <div class="flex flex-wrap items-center gap-2">
        <Button size="sm" loading={starting()} disabled={pending()} onClick={() => void start()}>
          <Icon name="ph:plug" />
          {current()?.connected ? 'Reconnect' : pendingExpired() ? 'Start over' : 'Connect'}
        </Button>
        <Show when={current()?.connected}>
          <Button variant="outline" size="sm" loading={disconnecting()} onClick={() => void disconnect()}>
            <Icon name="ph:sign-out" />
            Disconnect
          </Button>
        </Show>
        <Show when={pending()}>
          <Button variant="outline" size="sm" loading={cancelling()} onClick={() => void cancel()}>
            <Icon name="ph:x" />
            Cancel
          </Button>
          <span class="inline-flex items-center gap-1.5 text-xs text-brand">
            <Spinner class="size-3.5" />
            Waiting for authorization…
          </span>
        </Show>
      </div>

      <Show when={flow() && !flowExpired() && authUrl()}>
        {(url) => (
          <div class="flex flex-col gap-1 rounded-lg border border-border bg-muted/30 p-3 text-xs">
            <div class="font-medium text-foreground">Authorization URL</div>
            <a href={url()} target="_blank" rel="noreferrer noopener" class="break-all font-mono text-brand hover:underline">
              {url()}
            </a>
            <div class="text-muted-foreground">
              Open this link in a browser on any machine and approve access. The router polls for the result every
              1.5 s.
            </div>
          </div>
        )}
      </Show>

      <Show when={pendingExpired()}>
        <div class="flex items-center gap-2 text-xs text-muted-foreground">
          This authorization request expired — start over to get a new link.
          <Button variant="outline" size="sm" onClick={startOver}>
            Start over
          </Button>
        </div>
      </Show>

      <Show when={userCode()}>
        {(code) => (
          <div class="flex flex-col gap-1 rounded-lg border border-border bg-muted/30 p-3">
            <div class="text-xs font-medium text-muted-foreground">Device code</div>
            <div class="font-mono text-2xl font-bold tracking-widest text-foreground">{code()}</div>
            <Show when={verificationUri()}>
              {(uri) => (
                <a href={uri()} target="_blank" rel="noreferrer noopener" class="text-xs font-medium text-brand hover:underline">
                  Open the verification page ↗
                </a>
              )}
            </Show>
          </div>
        )}
      </Show>

      <Show when={pending() || flow()}>
        <div class="flex flex-col gap-2 rounded-lg border border-border p-3">
          <div class="text-xs font-medium text-foreground">On a machine without a browser?</div>
          <div class="text-xs text-muted-foreground">
            After approving, copy the full URL the browser was redirected to
            <Show when={redirectUri()}> (starting with <code class="break-all font-mono text-foreground">{redirectUri()}</code>)</Show>{' '}
            and paste it here.
          </div>
          <div class="flex flex-wrap items-center gap-2">
            <Input
              aria-label="Paste redirect URL"
              placeholder="http://127.0.0.1:…/oauth/callback?code=…&state=…"
              class="min-w-0 flex-1 font-mono"
              value={paste()}
              onInput={(event) => setPaste(event.currentTarget.value)}
            />
            <Button variant="outline" size="sm" loading={completing()} onClick={() => void complete()}>
              Complete
            </Button>
          </div>
        </div>
      </Show>

      <Show when={status.error}>
        <ErrorState error={status.error} onRetry={() => void refetch()} />
      </Show>
      <Show when={error()}>
        <ErrorState error={error()} />
      </Show>

    </div>
  );
}
