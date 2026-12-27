// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render } from 'solid-js/web';
import { Route, Router } from '@solidjs/router';
import type { Descriptor, Plugin, PluginDetail as PluginDetailData, Setting, SettingDesc } from '../lib/types';

const api = vi.hoisted(() => ({
  plugins: {
    get: vi.fn(),
    list: vi.fn(),
    refresh: vi.fn(),
    update: vi.fn(),
    remove: vi.fn(),
  },
  settings: {
    list: vi.fn(),
    set: vi.fn(),
  },
  oauth: {
    status: vi.fn(),
    start: vi.fn(),
    complete: vi.fn(),
    disconnect: vi.fn(),
    cancel: vi.fn(),
  },
}));

vi.mock('../lib/api', () => ({
  adminApi: api,
  errorText: (error: unknown) => (error instanceof Error ? error.message : String(error)),
  errorDependents: () => [],
}));

import { PluginDetail } from './PluginDetail';

const PLUGIN_ID = 'github:aimlapi/atomic-router-plugins:atomic_router_provider_atomic_mail_agentic.wasm';
const PLUGIN_KEY = PLUGIN_ID;
const ENTRIES = 250;

function plugin(): Plugin {
  const now = Date.now();
  return {
    id: PLUGIN_ID,
    plugin_key: PLUGIN_KEY,
    slug: 'github_aimlapi_atomic-router-plugins_atomic_router_provider_atomic_mail_agentic',
    source: 'github',
    source_ref: PLUGIN_ID,
    version: '0.1.0',
    sha256: 'ab'.repeat(32),
    status: 'active',
    status_error: null,
    contract: 'atomic-router:provider@0.4.0',
    hosts: ['mcp.atomicmail.ai'],
    installed_at: now,
    updated_at: now,
    described_at: now,
    dependencies: [],
    missing_dependencies: [],
    catalog_ttl_s: 3600,
    synced_at: now,
    sync_error: null,
    missing_settings: ['oauth'],
    models_count: 0,
    entries_count: ENTRIES,
    update: null,
  };
}

function summaryDescriptor(): Descriptor {
  return {
    contract: 'atomic-router:provider@0.4.0',
    models: [],
    entries: Array.from({ length: ENTRIES }, (_, index) => ({
      kind: 'tool' as const,
      manifest: {
        name: `mail_tool_${index}`,
        description: `Tool ${index}`,
        input_schema: {},
        output_schema: null,
        tags: [],
        price: { currency: 'USD', rules: [] },
      },
    })),
    skills: [{ name: 'atomic-mail', description: 'Mail skill', files: [{ path: 'SKILL.md', contents: '' }] }],
    settings: [],
    hosts: [],
  };
}

function fullDescriptor(): Descriptor {
  const summary = summaryDescriptor();
  return {
    ...summary,
    entries: summary.entries?.map((entry) => ({
      ...entry,
      manifest: {
        ...entry.manifest,
        input_schema: { type: 'object', properties: { marker_full_only: { type: 'string' } } },
      },
    })),
    skills: [{ name: 'atomic-mail', description: 'Mail skill', files: [{ path: 'SKILL.md', contents: 'FULL SKILL BODY' }] }],
  };
}

function settingDescriptors(): SettingDesc[] {
  return [
    {
      name: 'oauth',
      kind: 'oauth',
      required: true,
      default: null,
      description: 'Connect your Atomic Mail account',
    },
  ];
}

// Fresh objects every call: the refetch loop (D307) was caused by these identities.
function settings(): { items: Setting[] } {
  return {
    items: [
      {
        plugin_id: PLUGIN_ID,
        plugin_key: PLUGIN_KEY,
        name: 'oauth',
        kind: 'oauth',
        required: true,
        default: null,
        description: 'Connect your Atomic Mail account',
        value: null,
      },
    ],
  };
}

async function flush() {
  await Promise.resolve();
  await new Promise((resolve) => setTimeout(resolve, 0));
  await Promise.resolve();
  await new Promise((resolve) => setTimeout(resolve, 0));
}

function buttonByText(host: HTMLElement, label: string): HTMLButtonElement {
  const button = Array.from(host.querySelectorAll('button')).find((item) => item.textContent?.trim() === label);
  if (!button) throw new Error(`button ${label} not found in ${host.textContent}`);
  return button;
}

function tabByText(host: HTMLElement, label: string): HTMLButtonElement {
  const tab = Array.from(host.querySelectorAll<HTMLButtonElement>('button[role="tab"]')).find((item) =>
    item.textContent?.includes(label),
  );
  if (!tab) throw new Error(`tab ${label} not found`);
  return tab;
}

describe('PluginDetail (D299/D307)', () => {
  let host: HTMLElement;
  let dispose: () => void;

  beforeEach(() => {
    api.plugins.get.mockReset();
    api.plugins.list.mockReset();
    api.plugins.refresh.mockReset();
    api.settings.list.mockReset();
    api.oauth.status.mockReset();
    let fullCalls = 0;
    api.plugins.get.mockImplementation(async (_id: string, descriptor?: string) => {
      if (descriptor === 'full') {
        fullCalls += 1;
        return { plugin: plugin(), descriptor: fullDescriptor(), settings: settingDescriptors() } satisfies PluginDetailData;
      }
      return { plugin: plugin(), descriptor: summaryDescriptor(), settings: settingDescriptors() } satisfies PluginDetailData;
    });
    api.settings.list.mockImplementation(async () => settings());
    api.oauth.status.mockResolvedValue({
      configured: true,
      connected: true,
      status: 'connected',
      scope: 'mail.read mail.send',
      expires_at: Math.floor(Date.now() / 1000) + 3600,
      connected_at: Math.floor(Date.now() / 1000),
    });
    api.plugins.refresh.mockImplementation(async () => plugin());
    void fullCalls;
    window.history.pushState({}, '', `/plugins/${encodeURIComponent(PLUGIN_ID)}`);
    host = document.createElement('div');
    document.body.appendChild(host);
    dispose = render(
      () => (
        <Router>
          <Route path="/plugins/:id" component={PluginDetail} />
        </Router>
      ),
      host,
    );
  });

  afterEach(() => {
    dispose();
    document.body.innerHTML = '';
  });

  it('loads the summary descriptor and renders the OAuth card without a refetch loop', async () => {
    await flush();
    expect(api.plugins.get).toHaveBeenCalledWith(PLUGIN_ID, 'summary');
    expect(api.settings.list).toHaveBeenCalledTimes(1);
    expect(api.oauth.status).toHaveBeenCalledTimes(1);
    expect(host.textContent).toContain('connected');
    expect(host.textContent).toContain('oauth');
    // D336: a connected OAuth plugin is not shown as missing a required setting.
    expect(host.textContent).not.toContain('Required settings unset');
    expect(host.textContent).not.toContain('static baseline');
    expect(host.textContent).not.toContain('Needs oauth');

    // No polling/refetch loop: extra time and ticks keep the call counts flat.
    await new Promise((resolve) => setTimeout(resolve, 60));
    await flush();
    expect(api.settings.list).toHaveBeenCalledTimes(1);
    expect(api.plugins.get.mock.calls.filter((call) => call[1] === 'summary')).toHaveLength(1);
    expect(api.oauth.status).toHaveBeenCalledTimes(1);

    // Refresh refetches the page once; the OAuth card survives (no new status call, no loop).
    buttonByText(host, 'Sync now').click();
    await flush();
    expect(api.plugins.refresh).toHaveBeenCalledWith(PLUGIN_ID);
    expect(api.settings.list).toHaveBeenCalledTimes(2);
    expect(api.oauth.status).toHaveBeenCalledTimes(1);
    expect(host.textContent).toContain('connected');
    await flush();
    expect(api.settings.list).toHaveBeenCalledTimes(2);
  });

  it('pages entries 100 per page and loads the full descriptor lazily on the Descriptor tab', async () => {
    await flush();
    tabByText(host, 'Tools & media').click();
    await flush();
    expect(host.textContent).toContain('Showing 1–100 of 250 entries');
    expect(host.textContent).toContain('mail_tool_0');
    expect(host.textContent).not.toContain('mail_tool_150');
    expect(api.plugins.get.mock.calls.filter((call) => call[1] === 'full')).toHaveLength(0);

    buttonByText(host, 'Next').click();
    await flush();
    expect(host.textContent).toContain('Showing 101–200 of 250 entries');
    expect(host.textContent).toContain('mail_tool_150');
    expect(host.textContent).not.toContain('mail_tool_0');
    buttonByText(host, 'Next').click();
    await flush();
    expect(host.textContent).toContain('Showing 201–250 of 250 entries');
    expect(buttonByText(host, 'Next').disabled).toBe(true);

    // The summary descriptor never triggered the full fetch.
    expect(api.plugins.get.mock.calls.filter((call) => call[1] === 'full')).toHaveLength(0);

    // Opening the Descriptor tab fetches the full descriptor once and shows its schemas.
    tabByText(host, 'Descriptor').click();
    await flush();
    await flush();
    const fullCalls = () => api.plugins.get.mock.calls.filter((call) => call[1] === 'full');
    expect(fullCalls()).toHaveLength(1);
    expect(fullCalls()[0][0]).toBe(PLUGIN_ID);
    expect(host.textContent).toContain('marker_full_only');
    expect(api.oauth.status).toHaveBeenCalledTimes(1);

    // Leaving and re-opening the tab uses the cached full descriptor.
    tabByText(host, 'Models').click();
    await flush();
    tabByText(host, 'Descriptor').click();
    await flush();
    expect(fullCalls()).toHaveLength(1);
    expect(host.textContent).toContain('marker_full_only');
  });

  it('uses OAuth connection wording (no static baseline) when the account is not connected', async () => {
    dispose();
    api.oauth.status.mockResolvedValue({ configured: true, connected: false, status: 'disconnected' });
    host = document.createElement('div');
    document.body.appendChild(host);
    dispose = render(
      () => (
        <Router>
          <Route path="/plugins/:id" component={PluginDetail} />
        </Router>
      ),
      host,
    );
    await flush();
    await flush();
    expect(host.textContent).toContain('OAuth account not connected');
    expect(host.textContent).not.toContain('Needs oauth');
    expect(host.textContent).not.toContain('Only the static baseline');
    expect(host.textContent).toContain('Connect account');
  });

  it('shows OAuth pending wording when a new flow has no valid grant', async () => {
    dispose();
    api.oauth.status.mockResolvedValue({
      configured: true,
      connected: false,
      status: 'pending',
      flow: {
        flow_id: 'f1',
        flow: 'authorization_code',
        authorization_url: 'https://auth.example.com/authorize?state=s1',
        expires_at: Math.floor(Date.now() / 1000) + 600,
      },
    });
    host = document.createElement('div');
    document.body.appendChild(host);
    dispose = render(
      () => (
        <Router>
          <Route path="/plugins/:id" component={PluginDetail} />
        </Router>
      ),
      host,
    );
    await flush();
    await flush();
    expect(host.textContent).toContain('OAuth authorization pending');
    expect(host.textContent).not.toContain('Needs oauth');
  });
});
