import { describe, expect, it } from 'vitest';
import {
  catalogState,
  needsSettingsMessage,
  oauthCatalog,
  oauthSettingNames,
  splitMissingSettings,
} from './status';
import type { Plugin } from './types';

function plugin(overrides: Partial<Plugin> = {}): Plugin {
  return {
    id: 'github:aimlapi/atomic-router-plugins:atomic_router_provider_atomic_mail_agentic.wasm',
    plugin_key: 'github:aimlapi/atomic-router-plugins:atomic_router_provider_atomic_mail_agentic.wasm',
    slug: 'github_aimlapi_atomic-router-plugins_atomic_router_provider_atomic_mail_agentic',
    source: 'github',
    source_ref: '',
    version: '0.2.0',
    sha256: '00',
    status: 'active',
    status_error: null,
    contract: 'atomic-router:provider@0.4.0',
    hosts: [],
    installed_at: 1,
    updated_at: 1,
    described_at: 1,
    dependencies: [],
    missing_dependencies: [],
    catalog_ttl_s: 86400,
    synced_at: 10,
    sync_error: null,
    missing_settings: ['oauth'],
    models_count: 0,
    entries_count: 14,
    update: null,
    ...overrides,
  };
}

describe('catalogState / needsSettingsMessage OAuth connection state (D336)', () => {
  const oauthNames = ['oauth'];

  it('treats a connected OAuth plugin as synced and shows no missing-setting warning', () => {
    const o = oauthCatalog(oauthNames, { connected: true, status: 'connected' });
    expect(catalogState(plugin(), o)).toBe('synced');
    // A pending reconnect over a valid grant still counts as connected.
    const reconnect = oauthCatalog(oauthNames, { connected: true, status: 'pending' });
    expect(catalogState(plugin(), reconnect)).toBe('synced');
  });

  it('uses connection wording, never "Needs oauth — set oauth", when disconnected or pending', () => {
    const disconnected = oauthCatalog(oauthNames, { connected: false, status: 'disconnected' });
    expect(catalogState(plugin(), disconnected)).toBe('needs-settings');
    const message = needsSettingsMessage(plugin(), disconnected);
    expect(message).toContain('OAuth account not connected');
    expect(message).not.toContain('Needs oauth — set oauth');
    expect(message).not.toContain('set oauth to sync');

    const pending = oauthCatalog(oauthNames, { connected: false, status: 'pending' });
    expect(catalogState(plugin(), pending)).toBe('needs-settings');
    const pendingMessage = needsSettingsMessage(plugin(), pending);
    expect(pendingMessage).toContain('OAuth authorization pending');
    expect(pendingMessage).not.toContain('Needs oauth');
  });

  it('keeps missing non-oauth keys as needs-settings with key wording', () => {
    const p = plugin({ missing_settings: ['api_key'] });
    expect(catalogState(p)).toBe('needs-settings');
    expect(needsSettingsMessage(p)).toBe('Needs api_key — set the key to sync the full catalog');
    // OAuth connected does not excuse a missing key.
    const mixed = plugin({ missing_settings: ['api_key', 'oauth'] });
    const connected = oauthCatalog(oauthNames, { connected: true, status: 'connected' });
    expect(catalogState(mixed, connected)).toBe('needs-settings');
    expect(needsSettingsMessage(mixed, connected)).toContain('api_key');
    expect(splitMissingSettings(mixed, oauthNames)).toEqual({
      oauth: ['oauth'],
      keys: ['api_key'],
    });
  });

  it('keeps static/failed/syncing states and report errors even with OAuth missing', () => {
    const connected = oauthCatalog(oauthNames, { connected: true, status: 'connected' });
    expect(catalogState(plugin({ catalog_ttl_s: 0, missing_settings: [] }))).toBe('static');
    expect(catalogState(plugin({ sync_error: 'boom' }), connected)).toBe('failed');
    expect(catalogState(plugin({ synced_at: 0 }), connected)).toBe('syncing');
    expect(catalogState(plugin({ sync_error: 'boom' }), oauthCatalog(oauthNames, { connected: false, status: 'disconnected' }))).toBe(
      'needs-settings',
    );
  });

  it('extracts oauth setting names from settings rows', () => {
    expect(
      oauthSettingNames([
        { name: 'api_key', kind: 'secret' },
        { name: 'oauth', kind: 'oauth' },
      ]),
    ).toEqual(['oauth']);
  });
});
