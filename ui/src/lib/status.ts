import type { BadgeColor } from '../uikit/components/Badge';
import { formatTtl } from './format';
import type { OauthStatus, Plugin, PluginStatus, RequestStatus, Setting } from './types';

export function pluginStatusColor(status: PluginStatus): BadgeColor {
  switch (status) {
    case 'active':
      return 'green';
    case 'error':
      return 'red';
    case 'incompatible':
      return 'amber';
    default:
      return 'gray';
  }
}

export function recordStatusColor(status: RequestStatus): BadgeColor {
  switch (status) {
    case 'ok':
      return 'green';
    case 'error':
      return 'red';
    case 'cancelled':
      return 'amber';
    default:
      return 'gray';
  }
}

/** Plugin key of a declared dependency id (`github:org/repo:tag:asset` -> `github:org/repo:asset`,
 * `github:org/repo:asset` -> itself, `local:<stem>` -> itself); null for a malformed id. */
export function dependencyPluginKey(id: string): string | null {
  if (id.startsWith('github:')) {
    const rest = id.slice('github:'.length);
    const colon = rest.indexOf(':');
    if (colon <= 0) return null;
    const repo = rest.slice(0, colon);
    if (!repo.includes('/')) return null;
    const tail = rest.slice(colon + 1);
    const parts = tail.split(':');
    if (parts.length === 2) return parts[1] ? `github:${repo}:${parts[1]}` : null;
    if (parts.length === 1) return parts[0] ? `github:${repo}:${parts[0]}` : null;
    return null;
  }
  if (id.startsWith('local:') && id.length > 'local:'.length) return id;
  return null;
}

/** Installed plugins that declare `plugin` as a dependency (the remove-guard dependents). */
export function pluginDependents(plugin: Plugin, plugins: Plugin[]): string[] {
  return plugins
    .filter(
      (other) =>
        other.id !== plugin.id &&
        other.id !== plugin.plugin_key &&
        other.dependencies.some((dependency) => dependencyPluginKey(dependency) === plugin.plugin_key),
    )
    .map((other) => other.id);
}

/** Tooltip for the refresh action: dynamic plugins run sync() and may take a while. */
export function refreshTooltip(plugin: Plugin): string {
  return plugin.catalog_ttl_s > 0
    ? `Describe the module, run sync() and refresh the catalog (dynamic catalog, TTL ${formatTtl(plugin.catalog_ttl_s)})`
    : 'Describe the module again and refresh the catalog (static catalog — no sync)';
}

export type CatalogState = 'static' | 'needs-settings' | 'failed' | 'syncing' | 'synced';

/** OAuth connection state for a plugin's required `kind: "oauth"` settings (D336): the
 * backend keeps those names in `missing_settings` for onboarding (D300), but the UI treats
 * them as connection state, not as an unset key. A valid grant kept while a reconnect
 * flow is pending counts as connected. */
export interface CatalogOauth {
  /** Names of the plugin's settings declared with `kind: "oauth"`. */
  oauthSettings?: readonly string[];
  /** An existing valid grant (even with a pending reconnect flow). */
  connected?: boolean;
  /** A pending flow without a valid grant. */
  pending?: boolean;
}

/** Names of a plugin's `kind: "oauth"` settings from admin settings rows. */
export function oauthSettingNames(settings: readonly Pick<Setting, 'name' | 'kind'>[]): string[] {
  return settings.filter((setting) => setting.kind === 'oauth').map((setting) => setting.name);
}

/** Builds the `CatalogOauth` input from the declared oauth setting names and live status. */
export function oauthCatalog(
  oauthSettings: readonly string[] | undefined,
  status: Pick<OauthStatus, 'connected' | 'status'> | null | undefined,
): CatalogOauth {
  return {
    oauthSettings: oauthSettings ?? [],
    connected: status?.connected === true,
    pending: status?.status === 'pending',
  };
}

/** Required setting names split into missing OAuth connections and missing keys. */
export function splitMissingSettings(
  plugin: Plugin,
  oauthSettings: readonly string[] = [],
): { oauth: string[]; keys: string[] } {
  const oauth = plugin.missing_settings.filter((name) => oauthSettings.includes(name));
  const keys = plugin.missing_settings.filter((name) => !oauthSettings.includes(name));
  return { oauth, keys };
}

/** Dynamic-catalog UI state: a missing required setting cannot sync (D184, D186); a
 * missing OAuth setting is connection state — connected (or a pending reconnect over a
 * valid grant) lets the counts show (D336). */
export function catalogState(plugin: Plugin, oauth?: CatalogOauth): CatalogState {
  if (plugin.catalog_ttl_s <= 0) return 'static';
  const { oauth: missingOauth, keys: missingKeys } = splitMissingSettings(plugin, oauth?.oauthSettings);
  if (missingKeys.length > 0) return 'needs-settings';
  if (missingOauth.length > 0 && !oauth?.connected) return 'needs-settings';
  if (plugin.sync_error) return 'failed';
  if (plugin.synced_at === 0) return 'syncing';
  return 'synced';
}

/** "Needs api_key — set the key to sync the full catalog" (D186); OAuth-only missing
 * settings use connection wording, never "Needs oauth — set oauth" (D336). */
export function needsSettingsMessage(plugin: Plugin, oauth?: CatalogOauth): string {
  const { oauth: missingOauth, keys: missingKeys } = splitMissingSettings(plugin, oauth?.oauthSettings);
  if (missingKeys.length === 0 && missingOauth.length > 0) {
    return oauth?.pending && !oauth.connected
      ? `OAuth authorization pending (${missingOauth.join(', ')}) — finish connecting to load the full catalog`
      : `OAuth account not connected — click Connect for ${missingOauth.join(', ')} to load the full catalog`;
  }
  const names = (missingKeys.length > 0 ? missingKeys : plugin.missing_settings).join(', ');
  const hasKey = (missingKeys.length > 0 ? missingKeys : plugin.missing_settings).some((name) =>
    name.toLowerCase().includes('key'),
  );
  if (missingKeys.length === 0) {
    return `Needs ${names} — set ${names} to sync the full catalog`;
  }
  return hasKey
    ? `Needs ${names} — set the key to sync the full catalog`
    : `Needs ${names} — set ${names} to sync the full catalog`;
}

/** Catalog counts summary: "448 models · 987 entries" (D186). */
export function catalogCountsLabel(plugin: Plugin): string {
  const models = `${plugin.models_count} ${plugin.models_count === 1 ? 'model' : 'models'}`;
  const entries = `${plugin.entries_count} ${plugin.entries_count === 1 ? 'entry' : 'entries'}`;
  return `${models} · ${entries}`;
}

/** Poll interval while a dynamic catalog is syncing (D186). */
export const SYNC_POLL_MS = 1500;

export function surfaceColor(surface: string): BadgeColor {
  switch (surface) {
    case 'chat':
      return 'brand';
    case 'realtime':
      return 'blue';
    case 'embedding':
      return 'green';
    case 'decision':
      return 'amber';
    case 'audio_tts':
    case 'audio_stt':
      return 'red';
    case 'image':
      return 'amber';
    default:
      return 'gray';
  }
}
