import type { BadgeColor } from '../uikit/components/Badge';
import { unixMs } from './format';
import type { OauthState, OauthStatus } from './types';

/** Poll interval while an OAuth flow is pending (plan §2.3 flow 8: UI 1.5 s). */
export const OAUTH_POLL_MS = 1500;

const STATE_LABELS: Record<OauthState, string> = {
  connected: 'connected',
  needs_reauth: 'needs reauth',
  pending: 'pending',
  disconnected: 'disconnected',
  failed: 'failed',
  expired: 'expired',
};

export function oauthStateLabel(state: OauthState | null | undefined): string {
  return state ? (STATE_LABELS[state] ?? state) : 'disconnected';
}

export function oauthStatusColor(state: OauthState | null | undefined): BadgeColor {
  switch (state) {
    case 'connected':
      return 'green';
    case 'needs_reauth':
      return 'amber';
    case 'pending':
      return 'blue';
    case 'failed':
    case 'expired':
      return 'red';
    default:
      return 'gray';
  }
}

/** OAuth timestamps are unix seconds in the plan shapes; accept ms too (`1e12` cutoff). */
export function oauthTimeMs(value: number | null | undefined): number | null {
  return unixMs(value);
}

/** True when a pending flow or grant carries an `expires_at` already in the past. */
export function oauthExpired(expiresAt: number | null | undefined, now = Date.now()): boolean {
  const ms = oauthTimeMs(expiresAt);
  return ms !== null && ms <= now;
}

/** Keep polling while the status is `pending` and the flow has not expired. */
export function shouldPollOauth(status: OauthStatus | null | undefined, now = Date.now()): boolean {
  if (!status || status.status !== 'pending') return false;
  const expires = status.flow?.expires_at ?? status.expires_at;
  return !oauthExpired(expires, now);
}

export function oauthScopeLabel(scope: string | null | undefined): string | null {
  if (!scope || !scope.trim()) return null;
  const parts = scope.trim().split(/\s+/);
  return parts.length > 6 ? `${parts.slice(0, 6).join(' ')} +${parts.length - 6}` : parts.join(' ');
}
