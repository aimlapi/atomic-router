import { describe, expect, it } from 'vitest';
import {
  OAUTH_POLL_MS,
  oauthExpired,
  oauthScopeLabel,
  oauthStateLabel,
  oauthStatusColor,
  oauthTimeMs,
  shouldPollOauth,
} from './oauth';
import type { OauthStatus } from './types';

const status = (overrides: Partial<OauthStatus> = {}): OauthStatus => ({
  configured: true,
  connected: false,
  status: 'disconnected',
  ...overrides,
});

describe('oauth helpers', () => {
  it('labels and colours statuses', () => {
    expect(oauthStateLabel('connected')).toBe('connected');
    expect(oauthStateLabel('needs_reauth')).toBe('needs reauth');
    expect(oauthStateLabel(null)).toBe('disconnected');
    expect(oauthStatusColor('connected')).toBe('green');
    expect(oauthStatusColor('needs_reauth')).toBe('amber');
    expect(oauthStatusColor('pending')).toBe('blue');
    expect(oauthStatusColor('failed')).toBe('red');
    expect(oauthStatusColor('disconnected')).toBe('gray');
  });

  it('normalises unix seconds and milliseconds', () => {
    expect(oauthTimeMs(1700000000)).toBe(1700000000000);
    expect(oauthTimeMs(1700000000000)).toBe(1700000000000);
    expect(oauthTimeMs(null)).toBeNull();
    expect(oauthTimeMs(0)).toBeNull();
    expect(oauthExpired(1000, 2_000_000)).toBe(true);
    expect(oauthExpired(1000, 500_000)).toBe(false);
    expect(oauthExpired(undefined, 500_000)).toBe(false);
  });

  it('polls only while pending and unexpired', () => {
    const now = 1_000_000_000;
    expect(shouldPollOauth(status({ status: 'pending' }), now)).toBe(true);
    expect(shouldPollOauth(status({ status: 'pending', flow: { flow_id: 'f', flow: 'device_code', expires_at: now / 1000 + 60 } }), now)).toBe(true);
    expect(shouldPollOauth(status({ status: 'pending', flow: { flow_id: 'f', flow: 'device_code', expires_at: now / 1000 - 1 } }), now)).toBe(false);
    expect(shouldPollOauth(status({ status: 'connected' }), now)).toBe(false);
    expect(shouldPollOauth(null, now)).toBe(false);
    expect(OAUTH_POLL_MS).toBe(1500);
  });

  it('truncates long scope lists', () => {
    expect(oauthScopeLabel('openid email')).toBe('openid email');
    expect(oauthScopeLabel('  ')).toBeNull();
    expect(oauthScopeLabel('a b c d e f g')).toBe('a b c d e f +1');
  });
});
