// Typed client for the admin REST API under /api/v1/admin (spec/data-shapes.md §6).
// Same-origin: the SPA is served by the admin listener itself, so paths are relative.

import { analyticsSearchParams } from './analytics';
import { signOut, token } from './auth';
import { ignorePayload } from './update';
import type {
  Alias,
  AnalyticsQuery,
  AnalyticsResponse,
  UpdateApplyResponse,
  UpdateInfo,
  ConnectInfo,
  ErrorBody,
  Items,
  Model,
  OauthStartRequest,
  OauthStartResult,
  OauthStatus,
  Plugin,
  PluginDetail,
  PluginUpdateAllResult,
  PluginsUpdates,
  Price,
  RecordDetail,
  RecordListResponse,
  Registry,
  RegistryPluginsResponse,
  SearchItem,
  Setting,
  ToolEntry,
  ToolListResponse,
} from './types';

const BASE = '/api/v1/admin';

/** In-flight `oauth.status(id)` requests keyed by plugin id (D307): concurrent polls
 * coalesce onto one request; the entry is dropped when it settles. */
const oauthStatusInFlight = new Map<string, Promise<OauthStatus>>();

export class ApiError extends Error {
  status: number;
  code: string;
  details?: unknown;

  constructor(status: number, code: string, message: string, details?: unknown) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.code = code;
    this.details = details;
  }
}

/** `details.dependents` of a 409 remove-guard error (spec/data-shapes §6, D148). */
export function errorDependents(error: unknown): string[] {
  if (!(error instanceof ApiError)) return [];
  const details = error.details as { dependents?: unknown } | undefined;
  if (!details || !Array.isArray(details.dependents)) return [];
  return details.dependents.filter((id): id is string => typeof id === 'string');
}

export function errorMessage(error: unknown): string {
  if (error instanceof ApiError) return error.message || error.code;
  if (error instanceof Error) return error.message;
  return String(error);
}

function errorDetail(error: unknown, key: 'hint' | 'example' | 'docs'): string | null {
  if (!(error instanceof ApiError)) return null;
  if (!error.details || typeof error.details !== 'object') return null;
  const value = (error.details as Record<string, unknown>)[key];
  return typeof value === 'string' && value.trim() ? value : null;
}

/** Actionable admin/MCP error envelope readers (D264): `details.hint` / `example` / `docs`. */
export function errorHint(error: unknown): string | null {
  return errorDetail(error, 'hint');
}

export function errorExample(error: unknown): string | null {
  return errorDetail(error, 'example');
}

export function errorDocs(error: unknown): string | null {
  return errorDetail(error, 'docs');
}

/** Message for toasts: the error message plus its hint when the envelope carries one. */
export function errorText(error: unknown): string {
  const hint = errorHint(error);
  const message = errorMessage(error);
  return hint ? `${message} — ${hint}` : message;
}

type UnauthorizedListener = () => void;
let onUnauthorized: UnauthorizedListener | undefined;

/** Called on any 401 from the admin API (stale token → back to login). */
export function setUnauthorizedListener(listener: UnauthorizedListener | undefined) {
  onUnauthorized = listener;
}

interface RequestOptions {
  method?: 'GET' | 'POST' | 'PUT' | 'DELETE';
  body?: unknown;
  query?: Record<string, string | number | boolean | undefined | null>;
  /** Suppress the global 401 listener (used by the login probe). */
  quietUnauthorized?: boolean;
}

async function request<T>(path: string, options: RequestOptions = {}): Promise<T> {
  const { method = 'GET', body, query, quietUnauthorized } = options;
  let url = `${BASE}${path}`;
  if (query) {
    const params = new URLSearchParams();
    for (const [key, value] of Object.entries(query)) {
      if (value !== undefined && value !== null && value !== '') {
        params.set(key, String(value));
      }
    }
    const serialized = params.toString();
    if (serialized) url += `?${serialized}`;
  }

  const headers: Record<string, string> = { Accept: 'application/json' };
  const current = token();
  if (current) headers.Authorization = `Bearer ${current}`;
  // Admin REST POST/PUT always require `Content-Type: application/json` (D115), even with no body
  // (e.g. POST /plugins/{id}/refresh).
  if (body !== undefined || method === 'POST' || method === 'PUT') {
    headers['Content-Type'] = 'application/json';
  }

  let response: Response;
  try {
    response = await fetch(url, {
      method,
      headers,
      body: body === undefined ? undefined : JSON.stringify(body),
    });
  } catch (error) {
    throw new ApiError(0, 'network_error', error instanceof Error ? error.message : 'network error');
  }

  const text = await response.text();
  let parsed: unknown = undefined;
  if (text) {
    try {
      parsed = JSON.parse(text);
    } catch {
      parsed = undefined;
    }
  }

  if (!response.ok) {
    let code = `http_${response.status}`;
    let message = text || response.statusText || 'request failed';
    let details: unknown;
    if (parsed && typeof parsed === 'object' && 'error' in parsed) {
      const envelope = (parsed as ErrorBody).error;
      if (envelope && typeof envelope === 'object') {
        code = envelope.code ?? code;
        message = envelope.message ?? message;
        details = envelope.details;
      }
    }
    if (response.status === 401 && !quietUnauthorized) {
      signOut();
      onUnauthorized?.();
    }
    throw new ApiError(response.status, code, message, details);
  }

  return parsed as T;
}

const enc = encodeURIComponent;

/** Probes a candidate token against a cheap admin op (login screen, before storing it). */
export async function checkToken(candidate: string): Promise<void> {
  let response: Response;
  try {
    response = await fetch(`${BASE}/plugins`, { headers: { Authorization: `Bearer ${candidate}` } });
  } catch (error) {
    throw new ApiError(0, 'network_error', error instanceof Error ? error.message : 'network error');
  }
  if (!response.ok) {
    let code = `http_${response.status}`;
    let message = response.statusText || 'request failed';
    const text = await response.text();
    try {
      const parsed = JSON.parse(text) as ErrorBody;
      if (parsed.error) {
        code = parsed.error.code ?? code;
        message = parsed.error.message ?? message;
      }
    } catch {
      /* not JSON */
    }
    throw new ApiError(response.status, code, message);
  }
}

export interface RecordFilter {
  limit?: number;
  before?: string;
  model?: string;
  alias?: string;
  plugin?: string;
  kind?: string;
  status?: string;
}

function recordQuery(filter: RecordFilter): Record<string, string | number | undefined> {
  return {
    limit: filter.limit,
    before: filter.before,
    model: filter.model,
    alias: filter.alias,
    plugin: filter.plugin,
    kind: filter.kind,
    status: filter.status,
  };
}

/** Poll `/healthz` on the admin origin after an update apply (no auth). */
export async function checkHealth(): Promise<boolean> {
  try {
    const response = await fetch('/healthz', { cache: 'no-store' });
    return response.ok;
  } catch {
    return false;
  }
}

export const adminApi = {
  connect: {
    info: () => request<ConnectInfo>('/connect'),
  },
  plugins: {
    list: () => request<Items<Plugin>>('/plugins'),
    // D299/D307: `descriptor` picks `full` (default server-side) | `summary` | `none`;
    // PluginDetail fetches `summary` and loads `full` lazily on the Descriptor tab.
    get: (id: string, descriptor?: 'full' | 'summary' | 'none') =>
      request<PluginDetail>(`/plugins/${enc(id)}`, { query: { descriptor } }),
    install: (source: string, settings?: Record<string, string>, replace?: string) => {
      const body: { source: string; settings?: Record<string, string>; replace?: string } = { source };
      if (settings && Object.keys(settings).length > 0) body.settings = settings;
      if (replace) body.replace = replace;
      return request<Plugin>('/plugins', { method: 'POST', body });
    },
    remove: (id: string, force?: boolean) =>
      request<{ removed: boolean }>(`/plugins/${enc(id)}`, {
        method: 'DELETE',
        query: { force: force ? true : undefined },
      }),
    refresh: (id: string) => request<Plugin>(`/plugins/${enc(id)}/refresh`, { method: 'POST' }),
    updates: () => request<PluginsUpdates>('/plugins/updates'),
    updatesCheck: () => request<PluginsUpdates>('/plugins/updates/check', { method: 'POST', body: {} }),
    update: (id: string) => request<Plugin>(`/plugins/${enc(id)}/update`, { method: 'POST', body: {} }),
    updateAll: () => request<PluginUpdateAllResult>('/plugins/update-all', { method: 'POST', body: {} }),
  },
  registries: {
    list: () => request<Items<Registry>>('/registries'),
    get: (id: string) => request<Registry>(`/registries/${enc(id)}`),
    add: (source: string) => request<Registry>('/registries', { method: 'POST', body: { source } }),
    remove: (id: string) => request<{ id: string; state: string }>(`/registries/${enc(id)}`, { method: 'DELETE' }),
    sync: (id: string) => request<Registry>(`/registries/${enc(id)}/sync`, { method: 'POST', body: {} }),
    plugins: (id: string) => request<RegistryPluginsResponse>(`/registries/${enc(id)}/plugins`),
  },
  oauth: {
    status: (id: string) => {
      const existing = oauthStatusInFlight.get(id);
      if (existing) return existing;
      const promise = request<OauthStatus>(`/plugins/${enc(id)}/oauth`).finally(() => {
        if (oauthStatusInFlight.get(id) === promise) oauthStatusInFlight.delete(id);
      });
      oauthStatusInFlight.set(id, promise);
      return promise;
    },
    start: (id: string, body: OauthStartRequest) =>
      request<OauthStartResult>(`/plugins/${enc(id)}/oauth/start`, { method: 'POST', body }),
    complete: (id: string, redirectUrl: string) =>
      request<OauthStatus>(`/plugins/${enc(id)}/oauth/complete`, {
        method: 'POST',
        body: { redirect_url: redirectUrl },
      }),
    disconnect: (id: string) =>
      request<{ removed: boolean }>(`/plugins/${enc(id)}/oauth`, { method: 'DELETE' }),
    cancel: (id: string) =>
      request<{ cancelled: boolean }>(`/plugins/${enc(id)}/oauth/cancel`, { method: 'POST', body: {} }),
  },
  settings: {
    list: (pluginId?: string, reveal?: boolean) =>
      request<Items<Setting>>('/settings', {
        query: { plugin_id: pluginId, reveal: reveal ? true : undefined },
      }),
    set: (pluginId: string, name: string, value: string | null) =>
      request<Setting>(`/settings/${enc(pluginId)}/${enc(name)}`, {
        method: 'PUT',
        body: { value },
      }),
  },
  aliases: {
    list: () => request<Items<Alias>>('/aliases'),
    set: (alias: string, target: string) =>
      request<Alias>(`/aliases/${enc(alias)}`, { method: 'PUT', body: { target } }),
    remove: (alias: string) => request<{ removed: boolean }>(`/aliases/${enc(alias)}`, { method: 'DELETE' }),
  },
  models: {
    list: () => request<Items<Model>>('/models'),
    setPrice: (pluginId: string, surface: string, declaredName: string, price: Price) =>
      request<Model>(`/models/${enc(pluginId)}/${enc(surface)}/${enc(declaredName)}/price`, {
        method: 'PUT',
        body: { price },
      }),
    resetPrice: (pluginId: string, surface: string, declaredName: string) =>
      request<Model>(`/models/${enc(pluginId)}/${enc(surface)}/${enc(declaredName)}/price`, {
        method: 'DELETE',
      }),
  },
  tools: {
    /** `admin_tools_list` (D299/D336): keyset-paged (offset cursor with `q`),
     * server-side `kind`/`plugin`/`priceSource` filters, exact `name` lookup,
     * `fields=summary` omits entry schemas. */
    list: (args?: {
      limit?: number;
      cursor?: string;
      fields?: 'summary' | 'full';
      q?: string;
      kind?: 'tool' | 'media';
      plugin?: string;
      name?: string;
      priceSource?: 'plugin' | 'operator';
    }) =>
      request<ToolListResponse>('/tools', {
        query: {
          limit: args?.limit,
          cursor: args?.cursor,
          fields: args?.fields,
          q: args?.q,
          kind: args?.kind,
          plugin: args?.plugin,
          name: args?.name,
          price_source: args?.priceSource,
        },
      }),
    search: (q: string, limit?: number) =>
      request<Items<SearchItem>>('/tools/search', { query: { q, limit } }),
    setPrice: (pluginId: string, kind: string, localName: string, price: Price) =>
      request<ToolEntry>(`/tools/${enc(pluginId)}/${enc(kind)}/${enc(localName)}/price`, {
        method: 'PUT',
        body: { price },
      }),
    resetPrice: (pluginId: string, kind: string, localName: string) =>
      request<ToolEntry>(`/tools/${enc(pluginId)}/${enc(kind)}/${enc(localName)}/price`, {
        method: 'DELETE',
      }),
  },
  update: {
    info: () => request<UpdateInfo>('/update'),
    check: () => request<UpdateInfo>('/update/check', { method: 'POST' }),
    apply: () => request<UpdateApplyResponse>('/update/apply', { method: 'POST' }),
    ignore: (version: string | null) =>
      request<UpdateInfo>('/update/ignore', { method: 'POST', body: ignorePayload(version) }),
  },
  analytics: {
    query: (args: AnalyticsQuery) =>
      request<AnalyticsResponse>('/analytics', { query: Object.fromEntries(analyticsSearchParams(args)) }),
    /** CSV export (REST `?format=csv`, D251; same args as the JSON query, MCP is JSON-only). */
    exportCsv: async (args: AnalyticsQuery): Promise<string> => {
      const params = analyticsSearchParams(args, 'csv');
      const headers: Record<string, string> = { Accept: 'text/csv' };
      const current = token();
      if (current) headers.Authorization = `Bearer ${current}`;
      let response: Response;
      try {
        response = await fetch(`${BASE}/analytics?${params.toString()}`, { headers });
      } catch (error) {
        throw new ApiError(0, 'network_error', error instanceof Error ? error.message : 'network error');
      }
      if (!response.ok) {
        const text = await response.text();
        let code = `http_${response.status}`;
        let message = text || response.statusText || 'export failed';
        try {
          const parsed = JSON.parse(text) as ErrorBody;
          if (parsed.error) {
            code = parsed.error.code ?? code;
            message = parsed.error.message ?? message;
          }
        } catch {
          /* not JSON */
        }
        if (response.status === 401) {
          signOut();
          onUnauthorized?.();
        }
        throw new ApiError(response.status, code, message);
      }
      return await response.text();
    },
  },
  records: {
    list: (filter: RecordFilter = {}) =>
      request<RecordListResponse>('/records', {
        query: recordQuery(filter),
      }),
    get: (id: string) => request<RecordDetail>(`/records/${enc(id)}`),
    /** CSV export with the same filters (REST `?format=csv`, D141). */
    exportCsv: async (filter: RecordFilter = {}): Promise<string> => {
      const params = new URLSearchParams();
      for (const [key, value] of Object.entries(recordQuery(filter))) {
        if (value !== undefined && value !== null && value !== '') params.set(key, String(value));
      }
      params.set('format', 'csv');
      const headers: Record<string, string> = { Accept: 'text/csv' };
      const current = token();
      if (current) headers.Authorization = `Bearer ${current}`;
      let response: Response;
      try {
        response = await fetch(`${BASE}/records?${params.toString()}`, { headers });
      } catch (error) {
        throw new ApiError(0, 'network_error', error instanceof Error ? error.message : 'network error');
      }
      if (!response.ok) {
        const text = await response.text();
        let code = `http_${response.status}`;
        let message = text || response.statusText || 'export failed';
        try {
          const parsed = JSON.parse(text) as ErrorBody;
          if (parsed.error) {
            code = parsed.error.code ?? code;
            message = parsed.error.message ?? message;
          }
        } catch {
          /* not JSON */
        }
        if (response.status === 401) {
          signOut();
          onUnauthorized?.();
        }
        throw new ApiError(response.status, code, message);
      }
      return await response.text();
    },
  },
};
