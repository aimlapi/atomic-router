// Typed client for the admin REST API under /api/v1/admin (spec/data-shapes.md §6).
// Same-origin: the SPA is served by the admin listener itself, so paths are relative.

import { signOut, token } from './auth';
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
  Plugin,
  PluginDetail,
  Price,
  RecordDetail,
  RecordListResponse,
  SearchItem,
  Setting,
  ToolEntry,
} from './types';

const BASE = '/api/v1/admin';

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

function analyticsParams(args: AnalyticsQuery): Record<string, string | number | undefined> {
  return {
    source: args.source,
    range: args.range,
    from: args.from as string | number | undefined,
    to: args.to as string | number | undefined,
    bucket: args.bucket,
    group_by: args.group_by,
    order_by: args.order_by,
    order: args.order,
    limit: args.limit,
    percentiles: args.percentiles,
    model: args.model,
    kind: args.kind,
    request_kind: args.request_kind,
    status: args.status,
    wire_format: args.wire_format,
    error_code: args.error_code,
    plugin_id: args.plugin_id,
    provider_model: args.provider_model,
    entry: args.entry,
  };
}

export const adminApi = {
  connect: {
    info: () => request<ConnectInfo>('/connect'),
  },
  plugins: {
    list: () => request<Items<Plugin>>('/plugins'),
    get: (id: string) => request<PluginDetail>(`/plugins/${enc(id)}`),
    install: (source: string, settings?: Record<string, string>) =>
      request<Plugin>('/plugins', {
        method: 'POST',
        body: settings && Object.keys(settings).length > 0 ? { source, settings } : { source },
      }),
    remove: (id: string, force?: boolean) =>
      request<{ removed: boolean }>(`/plugins/${enc(id)}`, {
        method: 'DELETE',
        query: { force: force ? true : undefined },
      }),
    refresh: (id: string) => request<Plugin>(`/plugins/${enc(id)}/refresh`, { method: 'POST' }),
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
    list: () => request<Items<ToolEntry>>('/tools'),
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
    ignore: (version: string) => request<UpdateInfo>('/update/ignore', { method: 'POST', body: { version } }),
  },
  analytics: {
    query: (args: AnalyticsQuery) =>
      request<AnalyticsResponse>('/analytics', { query: analyticsParams(args) }),
    /** CSV export (REST `?format=csv`, D251; same args as the JSON query, MCP is JSON-only). */
    exportCsv: async (args: AnalyticsQuery): Promise<string> => {
      const params = new URLSearchParams();
      for (const [key, value] of Object.entries(analyticsParams(args))) {
        if (value !== undefined && value !== null && value !== '') params.set(key, String(value));
      }
      params.set('format', 'csv');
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
