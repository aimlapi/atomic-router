import { describe, expect, it } from 'vitest';
import {
  CHAT_MODEL_PLACEHOLDER,
  DATA_TOKEN_PLACEHOLDER,
  dataKeyValue,
  mcpKeyValue,
  sampleChatModel,
} from './connect';
import { formatMs, formatRelative, formatTokens, formatTtl, formatUsd, formatUsdFixed } from './format';
import { pluginHelp, pluginLabel, pluginPurpose } from './pluginHelp';
import {
  catalogCountsLabel,
  catalogState,
  dependencyPluginKey,
  needsSettingsMessage,
  pluginDependents,
  pluginStatusColor,
  recordStatusColor,
  surfaceColor,
} from './status';
import type { ConnectInfo, Model, Plugin } from './types';

function plugin(overrides: Partial<Plugin> = {}): Plugin {
  return {
    id: 'github:aimlapi/atomic-router:v0.3.0:atomic_router_provider_openrouter.wasm',
    plugin_key: 'github:aimlapi/atomic-router:atomic_router_provider_openrouter.wasm',
    slug: 'provider_openrouter',
    source: 'github',
    source_ref: 'v0.3.0',
    version: '0.3.0',
    sha256: '',
    status: 'active',
    status_error: null,
    contract: '0.2.0',
    hosts: [],
    installed_at: 0,
    updated_at: 0,
    described_at: 0,
    dependencies: [],
    missing_dependencies: [],
    catalog_ttl_s: 86400,
    synced_at: 0,
    sync_error: null,
    missing_settings: [],
    models_count: 0,
    entries_count: 0,
    update: null,
    ...overrides,
  };
}

function model(overrides: Partial<Model> = {}): Model {
  return {
    plugin_id: 'github:aimlapi/atomic-router:v0.3.0:atomic_router_provider_openrouter.wasm',
    plugin_key: 'github:aimlapi/atomic-router:atomic_router_provider_openrouter.wasm',
    surface: 'chat',
    declared_name: 'anthropic/claude-sonnet-4.6',
    name: 'anthropic/claude-sonnet-4.6',
    capabilities: [],
    plugin_price: { currency: 'USD', rules: [] },
    price: { currency: 'USD', rules: [] },
    price_source: 'plugin',
    sort_price: 0,
    refreshed_at: 0,
    ...overrides,
  };
}

function connectInfo(overrides: Partial<ConnectInfo> = {}): ConnectInfo {
  return {
    version: '0.3.0',
    data_url: 'http://127.0.0.1:8787',
    mcp_url: 'http://127.0.0.1:8788/mcp',
    admin_url: 'http://127.0.0.1:8789/api/v1/admin',
    ui_url: 'http://127.0.0.1:8789/',
    admin_token_path: '/tmp/admin.token',
    client_key: { mode: 'any', sample: 'atomic-router-local', note: '', required_keys_count: 0 },
    mcp_requires_token: false,
    models: {},
    counts: { plugins: 0, tools: 0 },
    skills_uri: 'skill://router/atomic-router/SKILL.md',
    snippets: {
      freehand: { title: '', description: '', api_base: '', api_key: '', mcp_url: '' },
      claude_code: { title: '', description: '', env: {}, shell: '' },
      cursor: { title: '', description: '', base_url: '', api_key: '', mcp: { url: '', headers: {} } },
      openai_sdk: { title: '', description: '', base_url: '', api_key: '', python: '', node: '' },
      mcp: {
        title: '',
        description: '',
        config: {
          mcpServers: {
            'atomic-router': { url: 'http://127.0.0.1:8788/mcp', headers: { Authorization: 'Bearer atomic-router-local' } },
          },
        },
        json: '',
      },
    },
    ...overrides,
  };
}

describe('connect helpers', () => {
  it('separates the data-plane key from the MCP key (D231)', () => {
    const requiredDataOnly = connectInfo({
      client_key: { mode: 'required', sample: DATA_TOKEN_PLACEHOLDER, note: '', required_keys_count: 2 },
      mcp_requires_token: false,
    });
    expect(dataKeyValue(requiredDataOnly)).toBe(DATA_TOKEN_PLACEHOLDER);
    expect(mcpKeyValue(requiredDataOnly)).toBe('atomic-router-local');

    const requiredBoth = connectInfo({
      client_key: { mode: 'required', sample: DATA_TOKEN_PLACEHOLDER, note: '', required_keys_count: 1 },
      mcp_requires_token: true,
      snippets: {
        ...requiredDataOnly.snippets,
        mcp: {
          title: '',
          description: '',
          config: {
            mcpServers: {
              'atomic-router': { url: '', headers: { Authorization: `Bearer ${DATA_TOKEN_PLACEHOLDER}` } },
            },
          },
          json: '',
        },
      },
    });
    expect(dataKeyValue(requiredBoth)).toBe(DATA_TOKEN_PLACEHOLDER);
    expect(mcpKeyValue(requiredBoth)).toBe(DATA_TOKEN_PLACEHOLDER);

    const anyKey = connectInfo();
    expect(dataKeyValue(anyKey)).toBe('atomic-router-local');
    expect(mcpKeyValue(anyKey)).toBe('atomic-router-local');
  });

  it('picks a chat model from a plugin without missing settings, else the placeholder (D233)', () => {
    const openrouter = plugin({ missing_settings: ['api_key'] });
    const aimlapi = plugin({
      id: 'local:aimlapi',
      plugin_key: 'local:aimlapi',
      slug: 'provider_aimlapi',
      missing_settings: [],
    });
    const models = [
      model({ name: 'anthropic/claude-sonnet-4.6', plugin_id: openrouter.id, plugin_key: openrouter.plugin_key }),
      model({
        name: 'deepseek/deepseek-v4.1-flash',
        plugin_id: aimlapi.id,
        plugin_key: aimlapi.plugin_key,
        surface: 'chat',
      }),
    ];
    // Fresh keyless install: only the unconfigured plugin's model exists -> placeholder.
    expect(sampleChatModel([models[0]!], [openrouter])).toBe(CHAT_MODEL_PLACEHOLDER);
    // Once a configured plugin has a chat model, prefer it even though it sorts later.
    expect(sampleChatModel(models, [openrouter, aimlapi])).toBe('deepseek/deepseek-v4.1-flash');
    // A non-chat model is never used.
    expect(
      sampleChatModel(
        [model({ name: 'embed', surface: 'embedding', plugin_id: aimlapi.id, plugin_key: aimlapi.plugin_key })],
        [aimlapi],
      ),
    ).toBe(CHAT_MODEL_PLACEHOLDER);
  });
});

describe('pluginHelp', () => {
  it('maps shipped plugins to friendly names and falls back to id/slug', () => {
    const openrouter = plugin();
    expect(pluginHelp(openrouter)?.name).toBe('OpenRouter');
    expect(pluginLabel(openrouter)).toBe('OpenRouter');
    expect(pluginPurpose(openrouter)).toContain('chat');
    expect(pluginLabel(plugin({ id: 'local:custom', plugin_key: 'local:custom', slug: 'custom' }))).toBe('custom');
    expect(pluginLabel(plugin({ id: 'github:a/b:x.wasm', plugin_key: 'github:a/b:x.wasm', slug: 'y' }))).toBe(
      'github:a/b:x.wasm',
    );
    expect(pluginHelp(plugin({ id: 'local:x', plugin_key: 'local:x', slug: 'x' }))).toBeNull();
  });

  it('maps atomic_mail_agentic (OAuth) and no longer the removed atomic-mail plugin (D301)', () => {
    const agentic = plugin({
      id: 'github:aimlapi/atomic-router-plugins:atomic_router_provider_atomic_mail_agentic.wasm',
      plugin_key: 'github:aimlapi/atomic-router-plugins:atomic_router_provider_atomic_mail_agentic.wasm',
      slug: 'github_aimlapi_atomic-router-plugins_atomic_router_provider_atomic_mail_agentic',
    });
    const help = pluginHelp(agentic);
    expect(help?.name).toBe('Atomic Mail');
    expect(help?.token).toBe('atomic_mail_agentic');
    expect(help?.keyHelp).toContain('OAuth');
    const removed = plugin({
      id: 'github:aimlapi/atomic-router-plugins:atomic_router_provider_atomic_mail.wasm',
      plugin_key: 'github:aimlapi/atomic-router-plugins:atomic_router_provider_atomic_mail.wasm',
      slug: 'github_aimlapi_atomic-router-plugins_atomic_router_provider_atomic_mail',
    });
    expect(pluginHelp(removed)).toBeNull();
    const jobs = plugin({
      id: 'github:aimlapi/atomic-router-plugins:atomic_router_provider_jobs.wasm',
      plugin_key: 'github:aimlapi/atomic-router-plugins:atomic_router_provider_jobs.wasm',
      slug: 'github_aimlapi_atomic-router-plugins_atomic_router_provider_jobs',
    });
    expect(pluginHelp(jobs)?.keyHelp).toContain('OAuth');
  });
});

describe('status helpers', () => {
  it('maps statuses, surfaces and catalog state', () => {
    expect(pluginStatusColor('active')).toBe('green');
    expect(pluginStatusColor('error')).toBe('red');
    expect(recordStatusColor('cancelled')).toBe('amber');
    expect(surfaceColor('chat')).toBe('brand');
    expect(catalogState(plugin({ catalog_ttl_s: 0 }))).toBe('static');
    expect(catalogState(plugin({ missing_settings: ['api_key'] }))).toBe('needs-settings');
    expect(catalogState(plugin({ sync_error: 'boom' }))).toBe('failed');
    expect(catalogState(plugin({ synced_at: 0 }))).toBe('syncing');
    expect(catalogState(plugin({ synced_at: 1 }))).toBe('synced');
    expect(needsSettingsMessage(plugin({ missing_settings: ['api_key'] }))).toContain('set the key');
    expect(catalogCountsLabel(plugin({ models_count: 1, entries_count: 2 }))).toBe('1 model · 2 entries');
  });

  it('normalizes dependency ids and finds dependents', () => {
    expect(dependencyPluginKey('github:org/repo:v1:a.wasm')).toBe('github:org/repo:a.wasm');
    expect(dependencyPluginKey('github:org/repo:a.wasm')).toBe('github:org/repo:a.wasm');
    expect(dependencyPluginKey('local:jobs')).toBe('local:jobs');
    expect(dependencyPluginKey('bad')).toBeNull();
    const dep = plugin({ id: 'local:a', plugin_key: 'local:a', slug: 'a' });
    const dependent = plugin({ id: 'local:b', plugin_key: 'local:b', slug: 'b', dependencies: ['local:a'] });
    expect(pluginDependents(dep, [dep, dependent])).toEqual(['local:b']);
  });
});

describe('format helpers', () => {
  it('formats values consistently', () => {
    expect(formatMs(250)).toBe('250 ms');
    expect(formatTokens(1500)).toBe('1,500');
    expect(formatTokens(12_345)).toBe('12.3k');
    expect(formatUsd(1.23456)).toBe('$1.23');
    expect(formatUsdFixed(0.000123)).toBe('$0.000123');
    expect(formatTtl(86400)).toContain('1');
    expect(typeof formatRelative(0)).toBe('string');
  });
});
