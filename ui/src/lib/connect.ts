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
