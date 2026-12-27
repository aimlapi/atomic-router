import { Show, createResource } from 'solid-js';
import { DocsLink } from '../components/DocsLink';
import { PageHeader } from '../components/PageHeader';
import { UpdateAboutCard } from '../components/UpdateAbout';
import { Badge, Card, CardContent, CardDescription, CardHeader, CardTitle, Copy, ErrorState, Icon, Spinner } from '../uikit';
import { adminApi } from '../lib/api';
import type { ConnectInfo } from '../lib/types';

function AuthRow(props: { label: string; children: any }) {
  return (
    <div class="flex flex-col gap-0.5 border-b border-border py-2.5 last:border-0 sm:flex-row sm:items-center sm:gap-4">
      <div class="w-44 shrink-0 text-xs font-medium tracking-wide text-muted-foreground uppercase">{props.label}</div>
      <div class="min-w-0 flex-1 break-all text-sm">{props.children}</div>
    </div>
  );
}

function CopyLine(props: { label: string; value: string; hint?: string }) {
  return (
    <div class="flex items-start justify-between gap-3 rounded-lg border border-border bg-muted/30 px-3 py-2">
      <div class="min-w-0">
        <div class="text-xs font-medium text-muted-foreground">{props.label}</div>
        <div class="mt-0.5 break-all font-mono text-xs text-foreground">{props.value}</div>
        <Show when={props.hint}>
          <div class="mt-1 text-xs text-muted-foreground">{props.hint}</div>
        </Show>
      </div>
      <Copy value={props.value} label={`Copy ${props.label}`} />
    </div>
  );
}

function AccessAuthCard(props: { info: ConnectInfo }) {
  const requiredMode = () => props.info.client_key.mode === 'required';
  const keyCount = () => props.info.client_key.required_keys_count;
  return (
    <Card>
      <CardHeader>
        <div class="flex items-center gap-2">
          <Icon name="ph:shield-check" class="size-4 text-brand" />
          <CardTitle>Access &amp; auth</CardTitle>
        </div>
        <CardDescription>
          Effective listener auth read from <code class="text-foreground">admin_connect_info</code>. These values
          are edited in <code class="text-foreground">config.toml</code> (not here) — secrets stay in the config
          file and are never shown.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <AuthRow label="Data plane">
          <div class="flex flex-wrap items-center gap-2">
            <Badge color={requiredMode() ? 'amber' : 'green'}>
              {requiredMode()
                ? `${keyCount()} data token${keyCount() === 1 ? '' : 's'} required`
                : 'any key accepted'}
            </Badge>
            <span class="text-xs text-muted-foreground">
              <code class="text-foreground">[auth] data_tokens</code>
              {requiredMode() ? '' : ' is empty'} · edit in config.toml
            </span>
          </div>
        </AuthRow>
        <AuthRow label="MCP">
          <div class="flex flex-wrap items-center gap-2">
            <Badge color={props.info.mcp_requires_token ? 'amber' : 'green'}>
              {props.info.mcp_requires_token ? 'data token required' : 'any key'}
            </Badge>
            <span class="text-xs text-muted-foreground">
              <code class="text-foreground">[mcp] require_token = {String(props.info.mcp_requires_token)}</code> ·
              /mcp exposes all admin_* tools
            </span>
          </div>
        </AuthRow>
        <AuthRow label="Listeners">
          <div class="flex flex-col gap-1.5 text-xs">
            <div>
              <span class="text-muted-foreground">Data: </span>
              <code class="font-mono text-foreground">{props.info.data_url}</code>
            </div>
            <div>
              <span class="text-muted-foreground">MCP: </span>
              <code class="font-mono text-foreground">{props.info.mcp_url}</code>
            </div>
            <div>
              <span class="text-muted-foreground">Admin: </span>
              <code class="font-mono text-foreground">{props.info.admin_url}</code>
            </div>
          </div>
        </AuthRow>
        <AuthRow label="Admin token">
          <div class="flex flex-col gap-2.5">
            <CopyLine label="Admin token path" value={props.info.admin_token_path} />
            <CopyLine
              label="Read the admin token"
              value={`cat ${props.info.admin_token_path}`}
              hint="Paste the output on the Login screen."
            />
            <CopyLine
              label="Rotate the admin token live"
              value="atomic-router rotate-admin-token"
              hint="Writes a new token to the same file; existing browser sessions must sign in again."
            />
          </div>
        </AuthRow>
        <div class="mt-3 flex flex-wrap gap-3">
          <DocsLink to="exposing">Access control →</DocsLink>
          <DocsLink to="adminTokenRotation">Rotate token →</DocsLink>
          <DocsLink to="security">Security model →</DocsLink>
        </div>
      </CardContent>
    </Card>
  );
}

function DocsHelpCard() {
  return (
    <Card>
      <CardHeader>
        <div class="flex items-center gap-2">
          <Icon name="ph:book-open" class="size-4 text-brand" />
          <CardTitle>Docs &amp; help</CardTitle>
        </div>
        <CardDescription>
          Guides for running the router, plugins, client setup and secrets. Every page also links to its own
          docs section next to the controls.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <div class="grid grid-cols-1 gap-2 text-sm sm:grid-cols-2">
          <DocsLink to="connect">Usage guide</DocsLink>
          <DocsLink to="plugins">Plugins &amp; keys</DocsLink>
          <DocsLink to="selfHostConnect">Self-hosting</DocsLink>
          <DocsLink to="keysNeeded">Keys needed</DocsLink>
          <DocsLink to="securitySkill">Security skill</DocsLink>
          <DocsLink to="providerContract">Provider contract</DocsLink>
          <DocsLink to="backup">Backup &amp; restore</DocsLink>
          <DocsLink to="healthMetrics">Health &amp; metrics</DocsLink>
          <DocsLink to="privacyPayload">Privacy &amp; telemetry</DocsLink>
        </div>
      </CardContent>
    </Card>
  );
}

/** Instance-level settings only (D275): router updates, read-only access & auth, docs.
 * Plugin settings live on `/plugins/:id?tab=settings`. */
export function Settings() {
  const [info, { refetch }] = createResource(() => adminApi.connect.info());
  return (
    <div class="flex flex-col gap-6">
      <PageHeader
        title="Settings"
        description={
          <>
            Instance-level settings for this router: updates, access &amp; auth and docs. Plugin keys and options
            live on each plugin's page —{' '}
            <a href="/plugins" class="font-medium text-brand hover:underline">
              Plugins
            </a>{' '}
            → plugin → Settings.{' '}
            <DocsLink to="adminApi">Admin UI &amp; API →</DocsLink>
          </>
        }
      />

      <UpdateAboutCard />

      <Show when={info.error}>
        <ErrorState error={info.error} onRetry={() => void refetch()} />
      </Show>
      <Show when={info.loading && !info()}>
        <Spinner class="size-6 text-muted-foreground" text="Loading access details…" />
      </Show>
      <Show when={info()}>{(value) => <AccessAuthCard info={value()} />}</Show>

      <DocsHelpCard />
    </div>
  );
}
