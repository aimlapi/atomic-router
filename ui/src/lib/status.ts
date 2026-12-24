import type { BadgeColor } from '../components/ui/Badge';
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
