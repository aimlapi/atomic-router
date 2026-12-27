import type { ConnectInfo, Model, Plugin } from './types';

/** Non-secret any-key sample used when a plane accepts any API key (D15, D231). */
export const ANY_KEY_SAMPLE = 'atomic-router-local';
/** Placeholder shown instead of a concrete key when `[auth] data_tokens` is set. */
export const DATA_TOKEN_PLACEHOLDER = '<your data_token>';
/** Placeholder shown when no chat model from a configured plugin is available (D233). */
export const CHAT_MODEL_PLACEHOLDER = '<chat-model>';

/** Data-plane API key shown in data-plane snippets: the sample in any-key mode, a
 * placeholder when `[auth] data_tokens` requires a configured token. */
export function dataKeyValue(info: ConnectInfo): string {
  return info.client_key.mode === 'required' ? DATA_TOKEN_PLACEHOLDER : info.client_key.sample;
}

/** Key the MCP `Authorization` header carries: the data-plane key only when
 * `[mcp] require_token = true`; otherwise `/mcp` is any-key, so the sample is shown even
 * when the data plane requires a data token (D211, D231). */
export function mcpKeyValue(info: ConnectInfo): string {
  const auth = info.snippets.mcp.config.mcpServers['atomic-router'].headers.Authorization;
  return auth.replace(/^Bearer /, '');
}

/** Chat model for the Freehand sample: a chat model whose plugin is active and has no
 * missing settings; otherwise the `<chat-model>` placeholder so a fresh keyless install
 * never suggests an unconfigured provider's model (D233). */
export function sampleChatModel(models: Model[], plugins: Plugin[]): string {
  const ready = new Set(
    plugins
      .filter((plugin) => plugin.status === 'active' && plugin.missing_settings.length === 0)
      .flatMap((plugin) => [plugin.id, plugin.plugin_key]),
  );
  const chat = models.find(
    (model) => model.surface === 'chat' && (ready.has(model.plugin_id) || ready.has(model.plugin_key)),
  );
  return chat?.name ?? CHAT_MODEL_PLACEHOLDER;
}

/** Client tabs in display order: popular agents first, Freehand last among agents, then
 * the two generic integration tabs (D275). */
export const CLIENT_TABS = [
  'claude-code',
  'codex',
  'cursor',
  'opencode',
  'hermes',
  'pi',
  'freehand',
  'openai-sdk',
  'mcp',
] as const;

export type ClientTab = (typeof CLIENT_TABS)[number];

export function isClientTab(value: string | null | undefined): value is ClientTab {
  return Boolean(value) && (CLIENT_TABS as readonly string[]).includes(value as string);
}

/** `claude mcp add` command for the router's Streamable HTTP MCP endpoint. */
export function claudeMcpCommand(info: ConnectInfo): string {
  return `claude mcp add --transport http atomic-router ${info.mcp_url} --header "Authorization: Bearer ${mcpKeyValue(info)}"`;
}

/** Cursor: Settings → Models override values (OpenAI-compatible base URL + key). */
export function cursorConfig(info: ConnectInfo): string {
  return `Base URL: ${info.data_url}/v1
API key: ${dataKeyValue(info)}`;
}

/** `~/.cursor/mcp.json` shape for the router's MCP endpoint. */
export function cursorMcpJson(info: ConnectInfo): string {
  return JSON.stringify(
    {
      mcpServers: {
        'atomic-router': {
          url: info.mcp_url,
          headers: { Authorization: `Bearer ${mcpKeyValue(info)}` },
        },
      },
    },
    null,
    2,
  );
}

/** `~/.codex/config.toml`: OpenAI Responses API provider + optional MCP server. */
export function codexSnippet(info: ConnectInfo, model: string): string {
  return `# put this key in the environment Codex starts from:
# export ATOMIC_ROUTER_API_KEY=${dataKeyValue(info)}
model = "${model}"
model_provider = "atomic-router"

[model_providers.atomic-router]
name = "atomic-router"
base_url = "${info.data_url}/v1"
env_key = "ATOMIC_ROUTER_API_KEY"
wire_api = "responses"
stream_idle_timeout_ms = 2700000

# optional: router MCP tools
[mcp_servers.atomic-router]
url = "${info.mcp_url}"
bearer_token_env_var = "ATOMIC_ROUTER_API_KEY"
`;
}

/** `~/.config/opencode/opencode.json` (or project `opencode.json`) custom provider. */
export function opencodeSnippet(info: ConnectInfo, model: string): string {
  return JSON.stringify(
    {
      $schema: 'https://opencode.ai/config.json',
      provider: {
        'atomic-router': {
          npm: '@ai-sdk/openai-compatible',
          name: 'atomic-router',
          options: { baseURL: `${info.data_url}/v1`, apiKey: dataKeyValue(info) },
          models: { [model]: { name: model } },
        },
      },
    },
    null,
    2,
  );
}

/** Hermes: `hermes model` → "Custom endpoint" (saved to `~/.hermes/config.yaml`). The
 * interactive prompt is the source-verified shape (r7); no YAML keys are invented. */
export function hermesSnippet(info: ConnectInfo, model: string): string {
  return `hermes model   # choose "Custom endpoint", then enter:
  base URL: ${info.data_url}/v1
  model:    ${model}
  API key:  ${dataKeyValue(info)}`;
}

/** `~/.pi/agent/models.json` custom provider (then `/model` reloads the file). */
export function piSnippet(info: ConnectInfo, model: string): string {
  return JSON.stringify(
    {
      $schema: 'https://pi.dev/schemas/models.schema.json',
      providers: {
        'atomic-router': {
          baseUrl: `${info.data_url}/v1`,
          api: 'openai-completions',
          apiKey: dataKeyValue(info),
          models: [{ id: model }],
        },
      },
    },
    null,
    2,
  );
}

/** Freehand one-session command + MCP registration. */
export function freehandCommands(info: ConnectInfo, model: string): string {
  const key = dataKeyValue(info);
  const mcpKey = mcpKeyValue(info);
  return `export ATOMIC_ROUTER_API_KEY=${key}

# One session through the router (OpenAI chat, no config edit):
freehand --provider openai-chat --api-base ${info.snippets.freehand.api_base} --api-key-env ATOMIC_ROUTER_API_KEY --model ${model} -p "Say hi"

# Add the router's MCP tools to Freehand:
freehand mcp add atomic-router --url ${info.snippets.freehand.mcp_url} --header "Authorization=Bearer ${mcpKey}"`;
}

/** `~/.freehand/config.json` with the router connection and MCP server merged in. */
export function freehandConfig(info: ConnectInfo, model: string): string {
  const mcpKey = mcpKeyValue(info);
  return JSON.stringify(
    {
      connections: {
        'atomic-router': {
          name: 'atomic-router',
          config: {
            provider: 'openai-chat',
            api_base: info.snippets.freehand.api_base,
            auth: 'api_key',
            api_key_env: 'ATOMIC_ROUTER_API_KEY',
            model,
          },
        },
      },
      active_connection: 'atomic-router',
      provider: 'openai-chat',
      api_base: info.snippets.freehand.api_base,
      auth: 'api_key',
      api_key_env: 'ATOMIC_ROUTER_API_KEY',
      model,
      mcp_servers: {
        'atomic-router': {
          url: info.snippets.freehand.mcp_url,
          headers: { Authorization: `Bearer ${mcpKey}` },
        },
      },
    },
    null,
    2,
  );
}
