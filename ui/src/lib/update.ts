import type { PluginUpdate, UpdateInfo } from './types';

/** Banner visibility state machine (D247): idle/checking without a release stay hidden. */
export function isUpdateVisible(info: UpdateInfo | null): boolean {
  if (!info) return false;
  if (info.applying || info.status === 'applying') return true;
  if (info.rolled_back || info.status === 'error') return true;
  if (info.status === 'idle' && !info.latest && !info.restart_required) return false;
  if (info.status === 'checking' && !info.latest) return false;
  return Boolean(
    info.latest ||
      info.staged ||
      info.restart_required ||
      info.download ||
      info.status === 'available' ||
      info.status === 'downloading' ||
      info.status === 'staged',
  );
}

export type UpdateBannerPhase = 'hidden' | 'applying' | 'error' | 'staged' | 'available';

export interface UpdateBannerContext {
  restarting?: boolean;
  timeoutError?: string | null;
  laterVersion?: string | null;
  /** Version currently ignored via "Skip this version": hide the offer until clear. */
  ignoredVersion?: string | null;
}

/** Derives the single phase the global update banner should render. */
export function updateBannerPhase(info: UpdateInfo | null, context: UpdateBannerContext = {}): UpdateBannerPhase {
  const { restarting = false, timeoutError = null, laterVersion = null, ignoredVersion = null } = context;
  if (!restarting && !timeoutError) {
    if (!info || !isUpdateVisible(info)) return 'hidden';
    if (info.latest && laterVersion === info.latest.version) return 'hidden';
    if (info.latest && ignoredVersion && info.latest.version === ignoredVersion) return 'hidden';
  }
  const applying = (restarting || Boolean(info?.applying) || info?.status === 'applying') && !timeoutError;
  if (applying) return 'applying';
  if (info?.rolled_back || info?.status === 'error') return 'error';
  if (info?.staged || info?.restart_required) return 'staged';
  return 'available';
}

export function updateIsApplying(info: UpdateInfo | null, restarting = false, timeoutError: string | null = null): boolean {
  return (restarting || Boolean(info?.applying) || info?.status === 'applying') && !timeoutError;
}

export function updateIsErrored(info: UpdateInfo | null): boolean {
  return Boolean(info?.rolled_back || info?.status === 'error');
}

/** Body for `POST /api/v1/admin/update/ignore` (version null clears ignored_version). */
export function ignorePayload(version: string | null): { version: string | null } {
  return { version };
}

export function clearIgnorePayload(): { version: null } {
  return { version: null };
}

/** Update status badge colour for the About & updates card. */
export function updateStatusColor(info: UpdateInfo): 'red' | 'green' | 'blue' | 'gray' {
  if (info.rolled_back || info.status === 'error') return 'red';
  if (info.staged || info.restart_required) return 'green';
  if (info.status === 'available' || info.status === 'downloading' || info.status === 'applying') return 'blue';
  return 'gray';
}

/** Only https release links are rendered as hrefs; anything else falls back to plain text. */
export function safeReleaseUrl(url: string | null | undefined): string | null {
  if (!url) return null;
  try {
    const parsed = new URL(url);
    return parsed.protocol === 'https:' ? parsed.href : null;
  } catch {
    return null;
  }
}

export function hasIgnoredVersion(info: UpdateInfo | null): boolean {
  return Boolean(info?.ignored_version);
}

/** Compatible plugin-update badge text ("→ v0.2.0"); null when there is no usable update. */
export function pluginUpdateBadge(update: PluginUpdate | null | undefined): string | null {
  if (!update || !update.compatible) return null;
  const version = update.version.startsWith('v') ? update.version : `v${update.version}`;
  return `→ ${version}`;
}

/** Whether the Update button is offered for this plugin. */
export function pluginUpdateSupported(update: PluginUpdate | null | undefined): boolean {
  return Boolean(update?.compatible);
}

/** One-line reason an incompatible update is not offered; null when compatible/absent. */
export function pluginUpdateReason(update: PluginUpdate | null | undefined): string | null {
  if (!update || update.compatible) return null;
  if (update.incompatibility === 'router_too_old') {
    return `needs atomic-router ≥ ${update.requires_router ?? update.version}`;
  }
  return `needs provider contract ${update.requires_contract ?? update.contract ?? '?'}`;
}

/** "Update all (N)" label; N is the compatible count. */
export function updateAllLabel(availableCount: number): string {
  return `Update all (${availableCount})`;
}

/** Range-check a plugin version string for display ("v0.2.0"). */
export function displayVersion(version: string | null | undefined): string {
  if (!version) return '—';
  return version.startsWith('v') ? version : `v${version}`;
}
