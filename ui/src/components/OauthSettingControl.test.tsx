// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render } from 'solid-js/web';
import type { OauthStatus } from '../lib/types';

const api = vi.hoisted(() => ({
  status: vi.fn(),
  start: vi.fn(),
  complete: vi.fn(),
  disconnect: vi.fn(),
}));

vi.mock('../lib/api', () => ({
  adminApi: { oauth: api },
  errorText: (error: unknown) => (error instanceof Error ? error.message : String(error)),
}));

import { OauthSettingControl } from './OauthSettingControl';

const pending: OauthStatus = {
  configured: true,
  connected: false,
  status: 'pending',
  flow: {
    flow_id: 'f1',
    flow: 'authorization_code',
    authorization_url: 'https://auth.example.com/authorize?state=s1',
    expires_at: Math.floor(Date.now() / 1000) + 600,
  },
};

const disconnected: OauthStatus = {
  configured: true,
  connected: false,
  status: 'disconnected',
};

const connected: OauthStatus = {
  configured: true,
  connected: true,
  status: 'connected',
  scope: 'mail:read mail:send',
  expires_at: Math.floor(Date.now() / 1000) + 3600,
  connected_at: Math.floor(Date.now() / 1000),
};

async function flush() {
  await vi.advanceTimersByTimeAsync(0);
  await Promise.resolve();
}

describe('OauthSettingControl (D272)', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    api.status.mockReset();
    api.start.mockReset();
    api.complete.mockReset();
    api.disconnect.mockReset();
    api.status.mockResolvedValue(disconnected);
  });
  afterEach(() => {
    vi.useRealTimers();
    document.body.innerHTML = '';
  });

  it('shows pending status, polls every 1.5 s, connects, completes paste and disconnects', async () => {
    const onChanged = vi.fn();
    const host = document.createElement('div');
    document.body.appendChild(host);
    const dispose = render(() => <OauthSettingControl pluginId="local:p" onChanged={onChanged} />, host);
    await flush();
    expect(host.textContent).toContain('disconnected');
    api.start.mockResolvedValue({
      flow_id: 'f1',
      flow: 'authorization_code',
      status: 'pending',
      authorization_url: 'https://auth.example.com/authorize?state=s1',
      redirect_uri: 'http://127.0.0.1:789/oauth/callback',
      expires_at: Math.floor(Date.now() / 1000) + 600,
    });
    api.status.mockResolvedValue(pending);
    const connect = Array.from(host.querySelectorAll('button')).find((b) => b.textContent?.includes('Connect'))!;
    connect.click();
    await flush();
    expect(api.start).toHaveBeenCalledWith('local:p', { flow: 'authorization_code', open_browser: true });
    expect(host.textContent).toContain('pending');
    expect(host.textContent).toContain('Waiting for authorization…');
    const link = host.querySelector<HTMLAnchorElement>('a[href*="auth.example.com"]');
    expect(link).toBeTruthy();
    const callsAfterStart = api.status.mock.calls.length;
    await vi.advanceTimersByTimeAsync(1600);
    await flush();
    expect(api.status.mock.calls.length).toBeGreaterThan(callsAfterStart);

    api.complete.mockResolvedValue(connected);
    const input = host.querySelector<HTMLInputElement>('input[aria-label="Paste redirect URL"]')!;
    input.value = 'http://127.0.0.1:789/oauth/callback?code=abc&state=s1';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    const complete = Array.from(host.querySelectorAll('button')).find((b) => b.textContent?.includes('Complete'))!;
    complete.click();
    await flush();
    expect(api.complete).toHaveBeenCalledWith('local:p', 'http://127.0.0.1:789/oauth/callback?code=abc&state=s1');
    expect(onChanged).toHaveBeenCalled();
    expect(host.textContent).toContain('connected');

    api.disconnect.mockResolvedValue({ removed: true });
    api.status.mockResolvedValue(disconnected);
    const disconnect = Array.from(host.querySelectorAll('button')).find((b) => b.textContent?.includes('Disconnect'))!;
    expect(disconnect).toBeTruthy();
    disconnect.click();
    await flush();
    expect(api.disconnect).toHaveBeenCalledWith('local:p');
    dispose();
  });

  it('renders a device code and its verification link when the flow has one', async () => {
    api.status.mockResolvedValue({
      configured: true,
      connected: false,
      status: 'pending',
      flow: {
        flow_id: 'd1',
        flow: 'device_code',
        user_code: 'ABCD-1234',
        verification_uri: 'https://auth.example.com/device',
        expires_at: Math.floor(Date.now() / 1000) + 600,
      },
    });
    const host = document.createElement('div');
    document.body.appendChild(host);
    const dispose = render(() => <OauthSettingControl pluginId="local:p" />, host);
    await flush();
    expect(host.textContent).toContain('ABCD-1234');
    expect(host.querySelector('a[href="https://auth.example.com/device"]')).toBeTruthy();
    dispose();
  });
});
