// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render } from 'solid-js/web';
import type { OauthStatus } from '../lib/types';

const api = vi.hoisted(() => ({
  status: vi.fn(),
  start: vi.fn(),
  complete: vi.fn(),
  disconnect: vi.fn(),
  cancel: vi.fn(),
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
    api.cancel.mockReset();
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

  it('does a final refetch at expiry and unlocks Connect with Start over (F1)', async () => {
    const expiredAt = Math.floor(Date.now() / 1000) + 2;
    const soonPending: OauthStatus = {
      configured: true,
      connected: false,
      status: 'pending',
      flow: {
        flow_id: 'f-exp',
        flow: 'authorization_code',
        authorization_url: 'https://auth.example.com/authorize?state=s2',
        expires_at: expiredAt,
      },
    };
    const expired: OauthStatus = {
      configured: true,
      connected: false,
      status: 'expired',
      last_error: 'expired',
    };
    api.status.mockResolvedValue(soonPending);
    const host = document.createElement('div');
    document.body.appendChild(host);
    const dispose = render(() => <OauthSettingControl pluginId="local:p" />, host);
    await flush();
    expect(host.textContent).toContain('pending');
    const connect = Array.from(host.querySelectorAll('button')).find((b) => b.textContent?.includes('Connect'))!;
    expect(connect.disabled).toBe(true);
    api.status.mockResolvedValue(expired);
    await vi.advanceTimersByTimeAsync(2200);
    await flush();
    expect(api.status.mock.calls.length).toBeGreaterThan(1);
    expect(host.textContent).toContain('expired');
    const buttons = Array.from(host.querySelectorAll('button'));
    const unlocked = buttons.find((b) => b.textContent?.includes('Start over') || b.textContent?.includes('Connect'))!;
    expect(unlocked.disabled).toBe(false);
    dispose();
  });

  it('does not call onChanged when the initial status is already connected (D307 loop)', async () => {
    api.status.mockResolvedValue(connected);
    const onChanged = vi.fn();
    const host = document.createElement('div');
    document.body.appendChild(host);
    const dispose = render(() => <OauthSettingControl pluginId="local:p" onChanged={onChanged} />, host);
    await flush();
    expect(host.textContent).toContain('connected');
    expect(onChanged).not.toHaveBeenCalled();
    dispose();
  });

  it('calls onChanged exactly once on pending → connected and not on a connected → connected refresh', async () => {
    api.status.mockResolvedValue(pending);
    const onChanged = vi.fn();
    const host = document.createElement('div');
    document.body.appendChild(host);
    const dispose = render(() => <OauthSettingControl pluginId="local:p" onChanged={onChanged} />, host);
    await flush();
    expect(onChanged).not.toHaveBeenCalled();
    // The poll sees the flow complete: pending → connected fires once.
    api.status.mockResolvedValue(connected);
    await vi.advanceTimersByTimeAsync(1600);
    await flush();
    expect(host.textContent).toContain('connected');
    expect(onChanged).toHaveBeenCalledTimes(1);
    // A new connected object (e.g. after a parent refetch or Reconnect) does not re-fire.
    api.start.mockResolvedValue({
      flow_id: 'f2',
      flow: 'client_credentials',
      status: 'connected',
      expires_at: Math.floor(Date.now() / 1000) + 3600,
    });
    api.status.mockResolvedValue({ ...connected });
    const reconnect = Array.from(host.querySelectorAll('button')).find((b) => b.textContent?.includes('Reconnect'))!;
    reconnect.click();
    await flush();
    expect(onChanged).toHaveBeenCalledTimes(1);
    dispose();
  });

  it('shows checking… instead of disconnected while the status is loading', async () => {
    let resolveStatus!: (value: OauthStatus) => void;
    api.status.mockReturnValue(
      new Promise<OauthStatus>((resolve) => {
        resolveStatus = resolve;
      }),
    );
    const host = document.createElement('div');
    document.body.appendChild(host);
    const dispose = render(() => <OauthSettingControl pluginId="local:p" />, host);
    await flush();
    expect(host.textContent).toContain('checking…');
    expect(host.textContent).not.toContain('disconnected');
    resolveStatus(connected);
    await flush();
    expect(host.textContent).toContain('connected');
    expect(host.textContent).not.toContain('checking…');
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

  it('keeps a valid grant visible during a pending reconnect and cancels the flow (D336)', async () => {
    const pendingOverGrant: OauthStatus = {
      ...connected,
      status: 'pending',
      flow: pending.flow,
    };
    api.status.mockResolvedValue(pendingOverGrant);
    api.cancel.mockResolvedValue({ cancelled: true });
    const host = document.createElement('div');
    document.body.appendChild(host);
    const dispose = render(() => <OauthSettingControl pluginId="local:p" />, host);
    await flush();
    expect(host.textContent).toContain('pending');
    expect(host.textContent).toContain('The existing connection stays active');
    // Disconnect stays available while a grant exists; Cancel unlocks the UI.
    const buttons = Array.from(host.querySelectorAll('button'));
    expect(buttons.some((b) => b.textContent?.includes('Disconnect'))).toBe(true);
    const cancel = buttons.find((b) => b.textContent?.includes('Cancel'))!;
    expect(cancel).toBeTruthy();
    api.status.mockResolvedValue(connected);
    cancel.click();
    await flush();
    expect(api.cancel).toHaveBeenCalledWith('local:p');
    expect(host.textContent).toContain('connected');
    expect(host.textContent).not.toContain('Waiting for authorization');
    dispose();
  });
});
