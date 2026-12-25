import { A } from '@solidjs/router';
import { For, Show, createResource } from 'solid-js';
import { PageHeader } from '../components/PageHeader';
import { Badge } from '../components/ui/Badge';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '../components/ui/Card';
import { CopyButton } from '../components/ui/CopyButton';
import { Icon } from '../components/ui/Icon';
import { Spinner } from '../components/ui/Spinner';
import { ErrorState } from '../components/ui/States';
import { adminApi } from '../lib/api';
import type { ConnectInfo } from '../lib/types';

function CopyField(props: { label: string; value: string; hint?: string }) {
  return (
    <div class="flex items-start justify-between gap-3 rounded-lg border border-border bg-muted/30 px-3 py-2">
      <div class="min-w-0">
        <div class="text-xs font-medium text-muted-foreground">{props.label}</div>
        <div class="mt-0.5 break-all font-mono text-xs text-foreground">{props.value}</div>
        <Show when={props.hint}>
          <div class="mt-1 text-xs text-muted-foreground">{props.hint}</div>
        </Show>
      </div>
      <CopyButton value={props.value} label={`Copy ${props.label}`} />
    </div>
  );
}

function SnippetCard(props: { title: string; description: string; code: string }) {
  return (
    <Card>
      <CardHeader class="flex-row items-start justify-between gap-3">
        <div class="min-w-0">
          <CardTitle>{props.title}</CardTitle>
          <CardDescription class="mt-1.5">{props.description}</CardDescription>
        </div>
        <CopyButton value={props.code} label={`Copy ${props.title} snippet`} />
      </CardHeader>
      <CardContent>
        <pre class="overflow-x-auto rounded-lg border border-border bg-muted/40 p-3 font-mono text-xs leading-relaxed whitespace-pre">
          {props.code}
        </pre>
      </CardContent>
    </Card>
  );
}

function freehandSnippet(info: ConnectInfo): string {
  return `api_base: ${info.snippets.freehand.api_base}
api_key: ${info.snippets.freehand.api_key}
mcp_url: ${info.snippets.freehand.mcp_url}`;
}

function cursorSnippet(info: ConnectInfo): string {
  const cursor = info.snippets.cursor;
  return `base_url: ${cursor.base_url}
api_key: ${cursor.api_key}
mcp_url: ${cursor.mcp.url}
Authorization: ${cursor.mcp.headers.Authorization ?? ''}`;
}

function ConnectBody(props: { info: ConnectInfo }) {
  const info = () => props.info;
  const models = () => Object.entries(info().models);
  return (
    <div class="flex flex-col gap-6">
      <div class="grid grid-cols-1 gap-4 sm:grid-cols-3">
        <Card>
          <CardContent class="p-4">
            <div class="text-xs font-medium tracking-wide text-muted-foreground uppercase">Plugins</div>
            <div class="mt-1 text-2xl font-bold tabular-nums">{info().counts.plugins}</div>
            <A href="/plugins" class="mt-1 inline-block text-xs font-medium text-brand hover:underline">
              Manage plugins →
            </A>
          </CardContent>
        </Card>
        <Card>
          <CardContent class="p-4">
            <div class="text-xs font-medium tracking-wide text-muted-foreground uppercase">Tools &amp; media</div>
            <div class="mt-1 text-2xl font-bold tabular-nums">{info().counts.tools}</div>
            <A href="/tools" class="mt-1 inline-block text-xs font-medium text-brand hover:underline">
              Browse tools →
            </A>
          </CardContent>
        </Card>
        <Card>
          <CardContent class="p-4">
            <div class="text-xs font-medium tracking-wide text-muted-foreground uppercase">Models</div>
            <div class="mt-2 flex flex-wrap gap-1.5">
              <For each={models()}>
                {([surface, count]) => (
                  <Badge color="gray">
                    {surface} {count}
                  </Badge>
                )}
              </For>
              <Show when={models().length === 0}>
                <span class="text-sm text-muted-foreground">No models declared yet.</span>
              </Show>
            </div>
          </CardContent>
        </Card>
      </div>

      <Card>
        <CardHeader>
          <CardTitle>Endpoints</CardTitle>
          <CardDescription>
            These URLs come from the listeners this router actually bound (version {info().version}).
          </CardDescription>
        </CardHeader>
        <CardContent class="flex flex-col gap-2.5">
          <CopyField
            label="OpenAI base URL (Freehand, Cursor, OpenAI SDK)"
            value={`${info().data_url}/v1`}
            hint="chat, responses, embeddings, audio, images, models"
          />
          <CopyField
            label="Anthropic base URL (Claude Code)"
            value={info().data_url}
            hint="Anthropic Messages at /v1/messages; decisions at /v1/decisions"
          />
          <CopyField label="MCP (Streamable HTTP)" value={info().mcp_url} />
          <CopyField label="Admin REST" value={info().admin_url} />
          <CopyField label="Admin UI" value={info().ui_url} />
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <div class="flex flex-wrap items-center gap-2">
            <CardTitle>Client API key</CardTitle>
            <Badge color={info().client_key.mode === 'any' ? 'green' : 'amber'}>
              {info().client_key.mode === 'any'
                ? 'any key accepted'
                : `${info().client_key.required_keys_count} key${info().client_key.required_keys_count === 1 ? '' : 's'} required`}
            </Badge>
          </div>
          <CardDescription>{info().client_key.note}</CardDescription>
        </CardHeader>
        <CardContent class="flex flex-col gap-3">
          <Show
            when={info().client_key.mode === 'any'}
            fallback={
              <div class="flex flex-col gap-2">
                <p class="text-sm text-muted-foreground">
                  <code class="text-foreground">[auth] data_tokens</code> is configured: the data and MCP
                  planes require one of your {info().client_key.required_keys_count} configured token
                  {info().client_key.required_keys_count === 1 ? '' : 's'}. Paste one of them as the API
                  key — the snippets below use <code class="text-foreground">{info().client_key.sample}</code>{' '}
                  as a placeholder you replace. The token values stay in <code class="text-foreground">config.toml</code>.
                </p>
                <div class="flex flex-wrap gap-1.5">
                  <For each={Array.from({ length: info().client_key.required_keys_count })}>
                    {() => <code class="rounded border border-border bg-muted/40 px-2 py-0.5 font-mono text-xs">••••••••</code>}
                  </For>
                </div>
              </div>
            }
          >
            <p class="text-sm text-muted-foreground">
              Any value is accepted on the data and MCP planes — paste{' '}
              <code class="text-foreground">atomic-router-local</code> (or anything else) in your client's
              API key field. To require a key, set{' '}
              <code class="text-foreground">[auth] data_tokens = ["&lt;long-random-token&gt;"]</code> in{' '}
              <code class="text-foreground">config.toml</code> and restart the router.
            </p>
          </Show>
          <CopyField
            label="Sample API key"
            value={info().client_key.sample}
            hint="Non-secret placeholder; data-plane auth is off unless [auth] data_tokens is set."
          />
        </CardContent>
      </Card>

      <div>
        <h2 class="mb-3 text-lg font-semibold tracking-tight">Client setup</h2>
        <div class="flex flex-col gap-4">
          <SnippetCard
            title={info().snippets.freehand.title}
            description={info().snippets.freehand.description}
            code={freehandSnippet(info())}
          />
          <SnippetCard
            title={info().snippets.claude_code.title}
            description={info().snippets.claude_code.description}
            code={info().snippets.claude_code.shell}
          />
          <SnippetCard
            title={info().snippets.cursor.title}
            description={info().snippets.cursor.description}
            code={cursorSnippet(info())}
          />
          <SnippetCard
            title={`${info().snippets.openai_sdk.title} (Python)`}
            description={info().snippets.openai_sdk.description}
            code={info().snippets.openai_sdk.python}
          />
          <SnippetCard
            title={`${info().snippets.openai_sdk.title} (Node)`}
            description="Same base_url and api_key as the Python client."
            code={info().snippets.openai_sdk.node}
          />
          <SnippetCard
            title={info().snippets.mcp.title}
            description={info().snippets.mcp.description}
            code={info().snippets.mcp.json}
          />
        </div>
      </div>

      <Card>
        <CardHeader>
          <div class="flex items-center gap-2">
            <Icon name="key" class="size-4 text-brand" />
            <CardTitle>Admin token</CardTitle>
          </div>
          <CardDescription>
            The admin REST plane and this UI authenticate with{' '}
            <code class="text-foreground">Authorization: Bearer &lt;token&gt;</code> from the file below
            (mode 0600). The value is never returned by the API — read it on this machine and rotate it
            live with <code class="text-foreground">atomic-router rotate-admin-token</code>.
          </CardDescription>
        </CardHeader>
        <CardContent class="flex flex-col gap-2.5">
          <CopyField label="Admin token path" value={info().admin_token_path} />
          <CopyField
            label="Read the admin token"
            value={`cat ${info().admin_token_path}`}
            hint="Paste the output on the Login screen."
          />
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <div class="flex items-center gap-2">
            <Icon name="book" class="size-4 text-brand" />
            <CardTitle>Bundled skills</CardTitle>
          </div>
          <CardDescription>
            The router ships skills for MCP clients — read them with{' '}
            <code class="text-foreground">skills/get</code> +{' '}
            <code class="text-foreground">resources/read</code>, or see the repository's{' '}
            <code class="text-foreground">skills/</code> directory.
          </CardDescription>
        </CardHeader>
        <CardContent class="flex flex-col gap-2.5">
          <CopyField label="atomic-router skill URI" value={info().skills_uri} />
          <div class="flex flex-col gap-1.5 text-xs text-muted-foreground">
            <div>
              <code class="text-foreground">skill://router/atomic-router/SKILL.md</code> — endpoints, models,
              tools, admin API
            </div>
            <div>
              <code class="text-foreground">skill://router/atomic-router-security/SKILL.md</code> — caveats,
              secrets, what leaves the machine
            </div>
            <div>
              <code class="text-foreground">skill://router/atomic-router-plugins/SKILL.md</code> — install,
              catalogs, sync, dependencies
            </div>
            <div>
              <code class="text-foreground">skill://router/add-a-plugin/SKILL.md</code> — build a provider
              module
            </div>
          </div>
        </CardContent>
      </Card>
    </div>
  );
}

export function Connect() {
  const [info, { refetch }] = createResource(() => adminApi.connect.info());
  return (
    <div>
      <PageHeader
        title="Connect"
        description="Point Freehand, Claude Code, Cursor, the OpenAI SDK or any MCP client at this router. Copy a URL or snippet below."
      />
      <Show when={info.error}>
        <ErrorState error={info.error} onRetry={() => void refetch()} class="mb-6" />
      </Show>
      <Show when={info.loading && !info()}>
        <Spinner label="Loading connection details…" />
      </Show>
      <Show when={info()}>{(value) => <ConnectBody info={value()} />}</Show>
    </div>
  );
}
