import type { BadgeColor } from '../components/ui/Badge';
import { formatTtl } from './format';
import type { Plugin, PluginStatus, RequestStatus } from './types';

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

export function pluginDisplayName(plugin: Plugin): string {
  return plugin.id.startsWith('github:') ? plugin.id : plugin.slug;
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
