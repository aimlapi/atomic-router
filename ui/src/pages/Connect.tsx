import { A, useSearchParams } from '@solidjs/router';
import { For, Show, createResource } from 'solid-js';
import { ClientTab } from '../components/ClientTab';
import { DocsLink } from '../components/DocsLink';
import { PageHeader } from '../components/PageHeader';
import { Badge, Card, CardContent, CardDescription, CardHeader, CardTitle, Copy, ErrorState, Icon, Spinner, Tabs } from '../uikit';
import { adminApi } from '../lib/api';
import {
  ANY_KEY_SAMPLE,
  CHAT_MODEL_PLACEHOLDER,
  CLIENT_TABS,
  DATA_TOKEN_PLACEHOLDER,
  claudeMcpCommand,
  codexSnippet,
  cursorConfig,
  cursorMcpJson,
  dataKeyValue,
  freehandCommands,
  freehandConfig,
  hermesSnippet,
  isClientTab,
  opencodeSnippet,
  piSnippet,
  sampleChatModel,
  type ClientTab as ClientTabValue,
} from '../lib/connect';
import type { ConnectInfo, Model, Plugin } from '../lib/types';

const SECURITY_SKILL_URI = 'skill://router/atomic-router-security/SKILL.md';

const CLIENT_LABELS: Record<ClientTabValue, string> = {
  'claude-code': 'Claude Code',
  codex: 'Codex',
  cursor: 'Cursor',
  opencode: 'OpenCode',
  hermes: 'Hermes',
  pi: 'Pi',
  freehand: 'Freehand',
  'openai-sdk': 'OpenAI SDK',
  mcp: 'MCP client',
};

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
      <Copy value={props.value} label={`Copy ${props.label}`} />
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
        <Copy value={props.code} label={`Copy ${props.title} snippet`} />
      </CardHeader>
      <CardContent>
        <pre class="overflow-x-auto rounded-lg border border-border bg-muted/40 p-3 font-mono text-xs leading-relaxed whitespace-pre">
          {props.code}
        </pre>
      </CardContent>
    </Card>
  );
}

/** Rewrites backend snippets that carry the data-plane sample to the placeholder. */
function adaptSnippet(snippet: string, info: ConnectInfo): string {
  if (info.client_key.mode !== 'required') return snippet;
  return snippet.split(info.client_key.sample).join(DATA_TOKEN_PLACEHOLDER);
}

function NoChatModelNotice(props: { chatModel: string; missingPluginId: string | null }) {
  return (
    <Show when={props.chatModel === CHAT_MODEL_PLACEHOLDER}>
      <p class="text-xs text-muted-foreground">
        No chat model from a plugin with all settings configured yet, so the sample uses{' '}
        <code class="text-foreground">{CHAT_MODEL_PLACEHOLDER}</code>. Set a provider key on{' '}
        <A
          href={
            props.missingPluginId
              ? `/plugins/${encodeURIComponent(props.missingPluginId)}?tab=settings`
              : '/plugins'
          }
          class="font-medium text-brand hover:underline"
        >
          Plugins
        </A>{' '}
        first, then replace the placeholder with one of the models listed on Models.{' '}
        <DocsLink to="pluginsKeys">Plugins &amp; keys →</DocsLink>
      </p>
    </Show>
  );
}

function ConnectBody(props: { info: ConnectInfo; chatModel: string; missingPluginId: string | null }) {
  const [searchParams, setSearchParams] = useSearchParams<{ client?: string }>();
  const clientTab = (): ClientTabValue => {
    const value = typeof searchParams.client === 'string' ? searchParams.client : null;
    return isClientTab(value) ? value : 'claude-code';
  };
  const setClientTab = (value: string) =>
    setSearchParams({ client: isClientTab(value) ? value : 'claude-code' }, { replace: true });
  const info = () => props.info;
  const requiredMode = () => info().client_key.mode === 'required';
  const mcpTokenRequired = () => info().mcp_requires_token;
  const keyCount = () => info().client_key.required_keys_count;
  const mcpRule = () =>
    mcpTokenRequired()
      ? '[mcp] require_token is on: Authorization must carry one of your configured [auth] data_tokens.'
      : '[mcp] require_token is off: any key (or none) is accepted and Authorization is ignored.';

  return (
    <div class="flex flex-col gap-6">
      <Card>
        <CardHeader>
          <CardTitle>Endpoints</CardTitle>
          <CardDescription>
            These URLs come from the listeners this router actually bound (version {info().version}).{' '}
            <DocsLink to="listeners">Listeners &amp; URLs →</DocsLink>
          </CardDescription>
        </CardHeader>
        <CardContent class="flex flex-col gap-2.5">
          <CopyField
            label="OpenAI base URL (Freehand, Codex, OpenCode, Pi, Cursor, OpenAI SDK)"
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

      <Card class="border-warning/50 bg-warning/10">
        <CardHeader>
          <div class="flex items-center gap-2">
            <Icon name="ph:shield-check" class="size-4 text-warning" />
            <CardTitle>MCP is admin: the MCP endpoint exposes all admin_* tools</CardTitle>
          </div>
          <CardDescription>
            Any agent connected to the MCP endpoint can call <code class="text-foreground">admin_settings_set</code>{' '}
            (write API keys), <code class="text-foreground">admin_plugins_install</code> /{' '}
            <code class="text-foreground">admin_plugins_remove</code>, change prices and aliases, and read all
            records — without the admin token.{' '}
            <Show
              when={mcpTokenRequired()}
              fallback={
                <>
                  <code class="text-foreground">[mcp] require_token</code> is off, so API keys are optional on the
                  MCP plane (any key or none is accepted) and anyone who can reach the port can call these tools
                  {requiredMode()
                    ? ' — even though the data plane requires one of your data tokens.'
                    : '.'}
                </>
              }
            >
              <span class="font-medium text-foreground">
                [mcp] require_token is on: every /mcp request (initialize included) must carry one of your{' '}
                {keyCount()} configured <code class="text-foreground">[auth] data_tokens</code> values, so the MCP
                admin tools need one too.
              </span>
            </Show>{' '}
            Keep the listeners on loopback (the default), or restrict access; read the{' '}
            <code class="text-foreground">atomic-router-security</code> skill ({SECURITY_SKILL_URI}) for the
            caveats. <DocsLink to="security">Security model →</DocsLink> <DocsLink to="caveats">Caveats →</DocsLink>
          </CardDescription>
        </CardHeader>
      </Card>

      <Card>
        <CardHeader>
          <div class="flex flex-wrap items-center gap-2">
            <CardTitle>Client API key</CardTitle>
            <Badge color={requiredMode() ? 'amber' : 'green'}>
              Data plane: {requiredMode()
                ? `${keyCount()} data token${keyCount() === 1 ? '' : 's'} required`
                : 'any key accepted'}
            </Badge>
            <Badge color={mcpTokenRequired() ? 'amber' : 'green'}>
              MCP: {mcpTokenRequired() ? 'data token required' : 'any key'}
            </Badge>
          </div>
          <CardDescription>{info().client_key.note}</CardDescription>
        </CardHeader>
        <CardContent class="flex flex-col gap-3">
          <Show
            when={!requiredMode()}
            fallback={
              <div class="flex flex-col gap-2">
                <p class="text-sm text-muted-foreground">
                  <code class="text-foreground">[auth] data_tokens</code> is configured: the data plane
                  requires one of your <span class="font-semibold text-foreground">{keyCount()}</span>{' '}
                  configured token{keyCount() === 1 ? '' : 's'}. Data-plane snippets show{' '}
                  <code class="text-foreground">{DATA_TOKEN_PLACEHOLDER}</code> — replace it with one of those
                  tokens.{' '}
                  {mcpTokenRequired()
                    ? 'MCP snippets show the same placeholder because [mcp] require_token is on.'
                    : 'The MCP plane stays any-key unless [mcp] require_token = true, so MCP snippets show the any-key sample instead.'}{' '}
                  The token values stay in <code class="text-foreground">config.toml</code> and are never shown
                  here. <DocsLink to="exposing">Access control →</DocsLink>
                </p>
                <div class="flex flex-wrap gap-1.5">
                  <For each={Array.from({ length: keyCount() })}>
                    {(_item, index) => (
                      <code class="rounded border border-border bg-muted/40 px-2 py-0.5 font-mono text-xs">
                        data token {index() + 1}: ••••••••
                      </code>
                    )}
                  </For>
                </div>
              </div>
            }
          >
            <p class="text-sm text-muted-foreground">
              Any value is accepted on the data and MCP planes — paste{' '}
              <code class="text-foreground">atomic-router-local</code> (or anything else) in your client's
              API key field. To require a key on the data plane, set{' '}
              <code class="text-foreground">[auth] data_tokens = ["&lt;long-random-token&gt;"]</code> in{' '}
              <code class="text-foreground">config.toml</code>; to require one on <code class="text-foreground">/mcp</code>{' '}
              too, also set <code class="text-foreground">[mcp] require_token = true</code>, then restart the
              router. <DocsLink to="connect">Key rules →</DocsLink>
            </p>
          </Show>
          <CopyField
            label={requiredMode() ? 'Data-plane API key placeholder' : 'Sample API key'}
            value={dataKeyValue(info())}
            hint={
              requiredMode()
                ? mcpTokenRequired()
                  ? `Data plane and MCP: replace with one of your ${keyCount()} configured [auth] data_tokens values (kept in config.toml).`
                  : `Data plane: replace with one of your ${keyCount()} configured [auth] data_tokens values (kept in config.toml). MCP uses the any-key sample ${ANY_KEY_SAMPLE}.`
                : 'Non-secret placeholder; data-plane auth is off unless [auth] data_tokens is set.'
            }
          />
        </CardContent>
      </Card>

      <div>
        <h2 class="mb-1 text-lg font-semibold tracking-tight">Client setup</h2>
        <p class="mb-3 text-sm text-muted-foreground">
          One tab per client — the first agent is Claude Code, Freehand is last among the agents, then the OpenAI
          SDK and a generic MCP client. Deep-link a tab with <code class="text-foreground">/connect?client=codex</code>.
        </p>
        <Tabs
          idPrefix="connect-tabs"
          ariaLabel="Client setup"
          class="mb-5"
          value={clientTab()}
          onChange={(value) => setClientTab(isClientTab(value) ? value : 'claude-code')}
          tabs={CLIENT_TABS.map((value) => ({ label: CLIENT_LABELS[value], value }))}
        />

        <Show when={clientTab() === 'claude-code'}>
          <ClientTab
            value="claude-code"
            label="Claude Code"
            docs="claudeCode"
            description={info().snippets.claude_code.description}
          >
            <SnippetCard
              title={info().snippets.claude_code.title}
              description={info().snippets.claude_code.description}
              code={adaptSnippet(info().snippets.claude_code.shell, info())}
            />
            <SnippetCard
              title="Claude Code — add the router's MCP tools"
              description={`claude mcp add registers the Streamable HTTP MCP endpoint. ${mcpRule()}`}
              code={claudeMcpCommand(info())}
            />
          </ClientTab>
        </Show>

        <Show when={clientTab() === 'codex'}>
          <ClientTab
            value="codex"
            label="Codex"
            docs="codex"
            description="OpenAI's terminal agent — speaks the Responses API at /v1/responses. Add a provider block to ~/.codex/config.toml."
          >
            <NoChatModelNotice chatModel={props.chatModel} missingPluginId={props.missingPluginId} />
            <SnippetCard
              title="Codex (~/.codex/config.toml)"
              description="The router serves /v1/responses, so wire_api is responses. The command's key comes from ATOMIC_ROUTER_API_KEY; the MCP block is optional."
              code={codexSnippet(info(), props.chatModel)}
            />
            <div class="text-xs">
              <DocsLink to="timeouts">Streaming keepalive &amp; timeouts →</DocsLink>
            </div>
          </ClientTab>
        </Show>

        <Show when={clientTab() === 'cursor'}>
          <ClientTab
            value="cursor"
            label="Cursor"
            docs="cursor"
            description={info().snippets.cursor.description}
          >
            <SnippetCard
              title="Cursor — Settings → Models"
              description="Override the OpenAI base URL and API key. Anthropic Messages is also served at /v1/messages."
              code={cursorConfig(info())}
            />
            <SnippetCard
              title="Cursor — MCP (~/.cursor/mcp.json)"
              description={`Streamable HTTP MCP server for the router's tools. ${mcpRule()}`}
              code={cursorMcpJson(info())}
            />
          </ClientTab>
        </Show>

        <Show when={clientTab() === 'opencode'}>
          <ClientTab
            value="opencode"
            label="OpenCode"
            docs="opencode"
            description="Open-source terminal agent — an OpenAI-compatible custom provider. Save the file, run opencode, then /connect and pick atomic-router."
          >
            <NoChatModelNotice chatModel={props.chatModel} missingPluginId={props.missingPluginId} />
            <SnippetCard
              title="OpenCode (~/.config/opencode/opencode.json)"
              description="Custom provider using @ai-sdk/openai-compatible, pointing at the router's /v1 endpoint."
              code={opencodeSnippet(info(), props.chatModel)}
            />
          </ClientTab>
        </Show>

        <Show when={clientTab() === 'hermes'}>
          <ClientTab
            value="hermes"
            label="Hermes"
            docs="hermes"
            description="Nous Research's agent — register the router as a custom OpenAI-compatible endpoint with hermes model (saved in ~/.hermes/config.yaml)."
          >
            <NoChatModelNotice chatModel={props.chatModel} missingPluginId={props.missingPluginId} />
            <SnippetCard
              title="Hermes — custom endpoint"
              description="Run hermes model, choose Custom endpoint and enter these values. Hermes stores the entry in ~/.hermes/config.yaml."
              code={hermesSnippet(info(), props.chatModel)}
            />
          </ClientTab>
        </Show>

        <Show when={clientTab() === 'pi'}>
          <ClientTab
            value="pi"
            label="Pi"
            docs="pi"
            description="Minimal agent harness — add the router as a custom provider in models.json, then run /model to reload it."
          >
            <NoChatModelNotice chatModel={props.chatModel} missingPluginId={props.missingPluginId} />
            <SnippetCard
              title="Pi (~/.pi/agent/models.json)"
              description="Uses the openai-completions API against the router's /v1 endpoint."
              code={piSnippet(info(), props.chatModel)}
            />
          </ClientTab>
        </Show>

        <Show when={clientTab() === 'freehand'}>
          <ClientTab
            value="freehand"
            label="Freehand"
            docs="freehand"
            description={info().snippets.freehand.description}
          >
            <NoChatModelNotice chatModel={props.chatModel} missingPluginId={props.missingPluginId} />
            <Card>
              <CardHeader class="flex-row items-start justify-between gap-3">
                <div class="min-w-0">
                  <CardTitle>{info().snippets.freehand.title} — commands</CardTitle>
                  <CardDescription class="mt-1.5">
                    Run these in a terminal. The first command starts one session against the router's OpenAI-chat
                    endpoint; the second adds the router's MCP tools to Freehand. Export{' '}
                    <code class="text-foreground">ATOMIC_ROUTER_API_KEY</code> in the environment Freehand starts
                    from.
                  </CardDescription>
                </div>
                <Copy value={freehandCommands(info(), props.chatModel)} label="Copy Freehand commands" />
              </CardHeader>
              <CardContent>
                <pre class="overflow-x-auto rounded-lg border border-border bg-muted/40 p-3 font-mono text-xs leading-relaxed whitespace-pre">
                  {freehandCommands(info(), props.chatModel)}
                </pre>
              </CardContent>
            </Card>
            <Card>
              <CardHeader class="flex-row items-start justify-between gap-3">
                <div class="min-w-0">
                  <CardTitle>{info().snippets.freehand.title} — config file</CardTitle>
                  <CardDescription class="mt-1.5">
                    Merge this into <code class="text-foreground">~/.freehand/config.json</code> to make the router
                    the active connection and expose its MCP tools.
                  </CardDescription>
                </div>
                <Copy value={freehandConfig(info(), props.chatModel)} label="Copy Freehand config" />
              </CardHeader>
              <CardContent>
                <pre class="overflow-x-auto rounded-lg border border-border bg-muted/40 p-3 font-mono text-xs leading-relaxed whitespace-pre">
                  {freehandConfig(info(), props.chatModel)}
                </pre>
              </CardContent>
            </Card>
          </ClientTab>
        </Show>

        <Show when={clientTab() === 'openai-sdk'}>
          <ClientTab
            value="openai-sdk"
            label="OpenAI SDK"
            docs="openaiSdk"
            description={info().snippets.openai_sdk.description}
          >
            <SnippetCard
              title={`${info().snippets.openai_sdk.title} (Python)`}
              description={info().snippets.openai_sdk.description}
              code={adaptSnippet(info().snippets.openai_sdk.python, info())}
            />
            <SnippetCard
              title={`${info().snippets.openai_sdk.title} (Node)`}
              description="Same base_url and api_key as the Python client."
              code={adaptSnippet(info().snippets.openai_sdk.node, info())}
            />
          </ClientTab>
        </Show>

        <Show when={clientTab() === 'mcp'}>
          <ClientTab
            value="mcp"
            label="MCP client"
            docs="genericMcp"
            description={`Streamable HTTP MCP server at /mcp. Every POST must send Accept: application/json, text/event-stream. ${mcpRule()} Remember: this endpoint exposes all admin_* tools without the admin token.`}
          >
            <SnippetCard
              title={info().snippets.mcp.title}
              description={`Streamable HTTP MCP server at /mcp. Every POST must send Accept: application/json, text/event-stream. ${mcpRule()} Remember: this endpoint exposes all admin_* tools without the admin token.`}
              code={adaptSnippet(info().snippets.mcp.json, info())}
            />
          </ClientTab>
        </Show>
      </div>

      <Card>
        <CardHeader>
          <div class="flex items-center gap-2">
            <Icon name="ph:key" class="size-4 text-brand" />
            <CardTitle>Admin token</CardTitle>
          </div>
          <CardDescription>
            The admin REST plane and this UI authenticate with{' '}
            <code class="text-foreground">Authorization: Bearer &lt;token&gt;</code> from the file below
            (mode 0600). The value is never returned by the API — read it on this machine and rotate it
            live with <code class="text-foreground">atomic-router rotate-admin-token</code>.{' '}
            <DocsLink to="adminApi">Admin API →</DocsLink> <DocsLink to="adminTokenRotation">Rotate token →</DocsLink>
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
            <Icon name="ph:book-open" class="size-4 text-brand" />
            <CardTitle>Bundled skills</CardTitle>
          </div>
          <CardDescription>
            The router ships skills for MCP clients — read them with{' '}
            <code class="text-foreground">skills/get</code> +{' '}
            <code class="text-foreground">resources/read</code>, or see the repository's{' '}
            <code class="text-foreground">skills/</code> directory. <DocsLink to="agents">Agent skills →</DocsLink>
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
              <code class="text-foreground">{SECURITY_SKILL_URI}</code> — caveats, MCP = admin, secrets,
              what leaves the machine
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
  const [models] = createResource(async () => {
    try {
      return (await adminApi.models.list()).items;
    } catch {
      return [] as Model[];
    }
  });
  const [plugins] = createResource(async () => {
    try {
      return (await adminApi.plugins.list()).items;
    } catch {
      return [] as Plugin[];
    }
  });
  const chatModel = () => sampleChatModel(models() ?? [], plugins() ?? []);
  const missingPluginId = () => {
    const missing = (plugins() ?? []).filter((plugin) => plugin.missing_settings.length > 0);
    return missing.length === 1 ? missing[0]!.id : null;
  };
  return (
    <div>
      <PageHeader
        title="Connect"
        description={
          <>
            Point Claude Code, Codex, Cursor, OpenCode, Hermes, Pi, Freehand, the OpenAI SDK or any MCP client at
            this router. Copy a URL or tab snippet below — run atomic-router connect in a terminal for the same
            URLs and the admin token path. <DocsLink to="connect">Connect guide →</DocsLink>
          </>
        }
      />
      <Show when={info.error}>
        <ErrorState error={info.error} onRetry={() => void refetch()} class="mb-6" />
      </Show>
      <Show when={info.loading && !info()}>
        <Spinner class="size-6 text-muted-foreground" text="Loading connection details…" />
      </Show>
      <Show when={info()}>
        {(value) => (
          <ConnectBody info={value()} chatModel={chatModel()} missingPluginId={missingPluginId()} />
        )}
      </Show>
    </div>
  );
}
