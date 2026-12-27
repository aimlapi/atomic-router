import { describe, expect, it } from 'vitest';
import {
  clearIgnorePayload,
  displayVersion,
  hasIgnoredVersion,
  ignorePayload,
  isUpdateVisible,
  pluginUpdateBadge,
  pluginUpdateReason,
  pluginUpdateSupported,
  safeReleaseUrl,
  updateAllLabel,
  updateBannerPhase,
  updateIsApplying,
  updateIsErrored,
  updateStatusColor,
} from './update';
import type { UpdateInfo } from './types';

function info(overrides: Partial<UpdateInfo> = {}): UpdateInfo {
  return {
    current_version: '0.3.1',
    enabled: true,
    channel: 'stable',
    status: 'idle',
    checked_at: null,
    last_success_at: null,
    latest: null,
    staged: false,
    download: null,
    ignored_version: null,
    applying: false,
    rolled_back: false,
    restart_required: false,
    last_error: null,
    plugin_error: null,
    ...overrides,
  };
}

const latest: NonNullable<UpdateInfo['latest']> = {
  version: '0.4.0',
  tag: 'v0.4.0',
  release_url: 'https://github.com/aimlapi/atomic-router/releases/tag/v0.4.0',
  asset: 'atomic-router-aarch64-apple-darwin.tar.gz',
  size: 100,
  sha256: 'abc',
  signature_verified: true,
};

describe('update banner state machine', () => {
  it('hides for null, idle without a release, and checking without a release', () => {
    expect(isUpdateVisible(null)).toBe(false);
    expect(isUpdateVisible(info())).toBe(false);
    expect(isUpdateVisible(info({ status: 'checking' }))).toBe(false);
    expect(isUpdateVisible(info({ status: 'idle', restart_required: true }))).toBe(true);
  });

  it('shows available, downloading, staged, applying, error and rolled back states', () => {
    expect(isUpdateVisible(info({ status: 'available', latest }))).toBe(true);
    expect(isUpdateVisible(info({ status: 'downloading', latest }))).toBe(true);
    expect(isUpdateVisible(info({ status: 'staged', latest, staged: true }))).toBe(true);
    expect(isUpdateVisible(info({ status: 'applying', applying: true }))).toBe(true);
    expect(
      isUpdateVisible(
        info({ status: 'error', last_error: { at: '', kind: 'other', message: 'boom', retry_at: null } }),
      ),
    ).toBe(true);
    expect(isUpdateVisible(info({ rolled_back: true }))).toBe(true);
  });

  it('derives the rendered phase and respects later/ignored/restart-override context', () => {
    expect(updateBannerPhase(null)).toBe('hidden');
    expect(updateBannerPhase(info({ status: 'available', latest }))).toBe('available');
    expect(updateBannerPhase(info({ status: 'staged', latest, staged: true }))).toBe('staged');
    expect(updateBannerPhase(info({ status: 'error' }))).toBe('error');
    expect(updateBannerPhase(info({ status: 'applying', applying: true }))).toBe('applying');
    expect(updateBannerPhase(info({ status: 'available', latest }), { laterVersion: '0.4.0' })).toBe('hidden');
    expect(updateBannerPhase(info({ status: 'available', latest }), { ignoredVersion: '0.4.0' })).toBe('hidden');
    expect(updateBannerPhase(info({ status: 'available', latest }), { ignoredVersion: '0.3.9' })).toBe('available');
    expect(updateBannerPhase(info({ status: 'applying', applying: true }), { restarting: true })).toBe('applying');
    expect(
      updateBannerPhase(info({ status: 'applying', applying: true }), { timeoutError: 'timed out' }),
    ).toBe('available');
  });

  it('helpers mirror the applying/errored predicates', () => {
    expect(updateIsApplying(info({ applying: true }))).toBe(true);
    expect(updateIsApplying(info({ applying: true }), false, 'timeout')).toBe(false);
    expect(updateIsApplying(info(), true)).toBe(true);
    expect(updateIsErrored(info({ rolled_back: true }))).toBe(true);
    expect(updateIsErrored(info({ status: 'error' }))).toBe(true);
    expect(updateIsErrored(info())).toBe(false);
  });
});

describe('update payloads and release URL guard', () => {
  it('sends a version to skip and version null to clear it', () => {
    expect(ignorePayload('9.9.9')).toEqual({ version: '9.9.9' });
    expect(ignorePayload(null)).toEqual({ version: null });
    expect(clearIgnorePayload()).toEqual({ version: null });
    expect(hasIgnoredVersion(info({ ignored_version: '9.9.9' }))).toBe(true);
    expect(hasIgnoredVersion(info())).toBe(false);
  });

  it('accepts only https release URLs', () => {
    expect(safeReleaseUrl('https://github.com/aimlapi/atomic-router/releases/tag/v0.4.0')).toBe(
      'https://github.com/aimlapi/atomic-router/releases/tag/v0.4.0',
    );
    expect(safeReleaseUrl('http://example.com/release')).toBeNull();
    expect(safeReleaseUrl('javascript:alert(1)')).toBeNull();
    expect(safeReleaseUrl('data:text/html,hi')).toBeNull();
    expect(safeReleaseUrl('not a url')).toBeNull();
    expect(safeReleaseUrl('')).toBeNull();
    expect(safeReleaseUrl(null)).toBeNull();
    expect(safeReleaseUrl(undefined)).toBeNull();
  });

  it('maps status colours', () => {
    expect(updateStatusColor(info({ status: 'error' }))).toBe('red');
    expect(updateStatusColor(info({ rolled_back: true }))).toBe('red');
    expect(updateStatusColor(info({ staged: true }))).toBe('green');
    expect(updateStatusColor(info({ status: 'available' }))).toBe('blue');
    expect(updateStatusColor(info())).toBe('gray');
  });
});

describe('plugin update helpers', () => {
  const base = {
    plugin_key: 'github:o/r:a.wasm',
    plugin_id: 'github:o/r:v1:a.wasm',
    current_version: '0.1.0',
    version: '0.2.0',
    source: 'github:o/r:v0.2.0:a.wasm',
    contract: '0.4.0',
    compatible: true,
    incompatibility: null,
    requires_contract: null,
    requires_router: null,
    sha256: null,
    verified: false,
    origin: 'registry' as const,
    registry: 'github:o/r',
    checked_at: '2026-12-27T00:00:00Z',
    last_error: null,
  };
  it('badges only compatible updates and explains incompatible ones', () => {
    expect(pluginUpdateBadge(base)).toBe('→ v0.2.0');
    expect(pluginUpdateBadge({ ...base, version: 'v0.2.0' })).toBe('→ v0.2.0');
    expect(pluginUpdateBadge(null)).toBeNull();
    expect(pluginUpdateSupported(base)).toBe(true);
    expect(pluginUpdateSupported({ ...base, compatible: false })).toBe(false);
    expect(pluginUpdateReason(base)).toBeNull();
    expect(
      pluginUpdateReason({ ...base, compatible: false, incompatibility: 'contract_mismatch', requires_contract: '0.5.0' }),
    ).toBe('needs provider contract 0.5.0');
    expect(
      pluginUpdateReason({ ...base, compatible: false, incompatibility: 'router_too_old', requires_router: '0.6.0' }),
    ).toBe('needs atomic-router ≥ 0.6.0');
    expect(updateAllLabel(2)).toBe('Update all (2)');
    expect(displayVersion('0.2.0')).toBe('v0.2.0');
    expect(displayVersion(null)).toBe('—');
  });
});
