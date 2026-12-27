// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render } from 'solid-js/web';
import { Route, Router } from '@solidjs/router';
import type { OauthStatus, Plugin, Setting } from '../lib/types';

const api = vi.hoisted(() => ({
  plugins: { list: vi.fn() },
  models: { list: vi.fn() },
  tools: { list: vi.fn() },
  aliases: { list: vi.fn() },
  records: { list: vi.fn() },
  settings: { list: vi.fn() },
  oauth: { status: vi.fn() },
}));

vi.mock('../lib/api', () => ({
  adminApi: api,
  errorText: (error: unknown) => (error instanceof Error ? error.message : String(error)),
}));

import { Overview } from './Overview';

const PLUGIN_ID = 'github:aimlapi/atomic-router-plugins:atomic_router_provider_atomic_mail_agentic.wasm';

function plugin(): Plugin {
  return {
    id: PLUGIN_ID,
    plugin_key: PLUGIN_ID,
    slug: 'github_aimlapi_atomic-router-plugins_atomic_router_provider_atomic_mail_agentic',
    source: 'github',
    source_ref: PLUGIN_ID,
    version: '0.2.0',
    sha256: 'ab'.repeat(32),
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
  };
}

function oauthSetting(): Setting {
  return {
    plugin_id: PLUGIN_ID,
    plugin_key: PLUGIN_ID,
    name: 'oauth',
    kind: 'oauth',
    required: true,
    default: null,
    description: 'Connect your Atomic Mail account',
    value: null,
  };
}

async function flush() {
  for (let i = 0; i < 4; i += 1) {
    await Promise.resolve();
    await new Promise((resolve) => setTimeout(resolve, 0));
  }
}

describe('Overview KPIs and OAuth onboarding (D336)', () => {
  let host: HTMLElement;
  let dispose: () => void;

  beforeEach(() => {
    for (const group of Object.values(api)) {
      for (const fn of Object.values(group)) fn.mockReset();
    }
    api.plugins.list.mockResolvedValue({ items: [plugin()] });
    api.models.list.mockResolvedValue({ items: [] });
    api.tools.list.mockImplementation(async (args?: { limit?: number; priceSource?: string }) => ({
      items: [],
      next_cursor: null,
      total: args?.priceSource === 'operator' ? 12 : 5300,
    }));
    api.aliases.list.mockResolvedValue({ items: [] });
    api.records.list.mockResolvedValue({ items: [], counts: {}, budget: null });
    api.settings.list.mockResolvedValue({ items: [oauthSetting()] });
    api.oauth.status.mockResolvedValue({ configured: true, connected: false, status: 'disconnected' });
    window.history.pushState({}, '', '/');
    host = document.createElement('div');
    document.body.appendChild(host);
    dispose = render(
      () => (
        <Router>
          <Route path="/" component={Overview} />
        </Router>
      ),
      host,
    );
  });

  afterEach(() => {
    dispose();
    document.body.innerHTML = '';
  });

  it('uses server-side totals for Tools & media and operator prices at catalog scale', async () => {
    await flush();
    expect(api.tools.list).toHaveBeenCalledWith({ limit: 1 });
    expect(api.tools.list).toHaveBeenCalledWith({ limit: 1, priceSource: 'operator' });
    expect(host.textContent).toContain('5300');
    expect(host.textContent).toContain('12 operator prices');
  });

  it('shows OAuth connection wording in onboarding and completes it once connected', async () => {
    await flush();
    expect(host.textContent).toContain('Connect an account');
    expect(host.textContent).not.toContain('Needs oauth');
    expect(host.textContent).toContain('still not connected');

    // Pending flow without a grant uses pending wording.
    dispose();
    api.oauth.status.mockResolvedValue({
      configured: true,
      connected: false,
      status: 'pending',
      flow: {
        flow_id: 'f1',
        flow: 'authorization_code',
        authorization_url: 'https://auth.example.com/authorize',
        expires_at: Math.floor(Date.now() / 1000) + 600,
      },
    } as OauthStatus);
    window.history.pushState({}, '', '/');
    host = document.createElement('div');
    document.body.appendChild(host);
    dispose = render(
      () => (
        <Router>
          <Route path="/" component={Overview} />
        </Router>
      ),
      host,
    );
    await flush();
    expect(host.textContent).toContain('pending');

    // Connected OAuth satisfies step 2 (no missing-connection warning).
    dispose();
    api.oauth.status.mockResolvedValue({
      configured: true,
      connected: true,
      status: 'connected',
    } as OauthStatus);
    window.history.pushState({}, '', '/');
    host = document.createElement('div');
    document.body.appendChild(host);
    dispose = render(
      () => (
        <Router>
          <Route path="/" component={Overview} />
        </Router>
      ),
      host,
    );
    await flush();
    expect(host.textContent).toContain('All required plugin keys are set.');
    expect(host.textContent).not.toContain('still not connected');
    expect(host.textContent).not.toContain('Connect an account');
  });
});
