import { afterEach, describe, expect, it, vi } from 'vitest';
import { adminApi, ApiError, errorDocs, errorExample, errorHint, errorText } from './api';

function mockFetch(body: unknown = {}): ReturnType<typeof vi.fn> {
  const fetchMock = vi.fn(async () => new Response(JSON.stringify(body), { status: 200 }));
  vi.stubGlobal('fetch', fetchMock);
  return fetchMock;
}

function lastCall(fetchMock: ReturnType<typeof vi.fn>): { url: string; init: RequestInit } {
  const call = fetchMock.mock.calls.at(-1)!;
  return { url: String(call[0]), init: (call[1] ?? {}) as RequestInit };
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('admin API v0.5 ops (plan §2.10)', () => {
  it('registries: list/get/add/remove/sync/plugins', async () => {
    const fetchMock = mockFetch();
    await adminApi.registries.list();
    expect(lastCall(fetchMock)).toMatchObject({ url: '/api/v1/admin/registries' });
    await adminApi.registries.get('github:o/r');
    expect(lastCall(fetchMock).url).toBe('/api/v1/admin/registries/github%3Ao%2Fr');
    await adminApi.registries.add('o/r');
    expect(lastCall(fetchMock).init.method).toBe('POST');
    expect(JSON.parse(String(lastCall(fetchMock).init.body))).toEqual({ source: 'o/r' });
    await adminApi.registries.remove('github:o/r');
    expect(lastCall(fetchMock).init.method).toBe('DELETE');
    await adminApi.registries.sync('github:o/r');
    expect(lastCall(fetchMock).url).toBe('/api/v1/admin/registries/github%3Ao%2Fr/sync');
    expect(lastCall(fetchMock).init.method).toBe('POST');
    await adminApi.registries.plugins('github:o/r');
    expect(lastCall(fetchMock).url).toBe('/api/v1/admin/registries/github%3Ao%2Fr/plugins');
  });

  it('plugins: install with replace, updates, check, update, update-all', async () => {
    const fetchMock = mockFetch();
    await adminApi.plugins.install('registry:o/r:openrouter');
    expect(JSON.parse(String(lastCall(fetchMock).init.body))).toEqual({ source: 'registry:o/r:openrouter' });
    await adminApi.plugins.install('registry:o/r:openrouter', { api_key: 'x' }, 'github:o/r:old.wasm');
    expect(JSON.parse(String(lastCall(fetchMock).init.body))).toEqual({
      source: 'registry:o/r:openrouter',
      settings: { api_key: 'x' },
      replace: 'github:o/r:old.wasm',
    });
    await adminApi.plugins.updates();
    expect(lastCall(fetchMock)).toMatchObject({ url: '/api/v1/admin/plugins/updates' });
    await adminApi.plugins.updatesCheck();
    expect(lastCall(fetchMock)).toMatchObject({ url: '/api/v1/admin/plugins/updates/check' });
    expect(lastCall(fetchMock).init.method).toBe('POST');
    await adminApi.plugins.update('github:o/r:a.wasm');
    expect(lastCall(fetchMock).url).toBe('/api/v1/admin/plugins/github%3Ao%2Fr%3Aa.wasm/update');
    await adminApi.plugins.updateAll();
    expect(lastCall(fetchMock).url).toBe('/api/v1/admin/plugins/update-all');
  });

  it('plugins.get passes the optional descriptor mode (D299)', async () => {
    const fetchMock = mockFetch();
    await adminApi.plugins.get('local:p');
    expect(lastCall(fetchMock).url).toBe('/api/v1/admin/plugins/local%3Ap');
    await adminApi.plugins.get('local:p', 'summary');
    expect(lastCall(fetchMock).url).toBe('/api/v1/admin/plugins/local%3Ap?descriptor=summary');
    await adminApi.plugins.get('local:p', 'full');
    expect(lastCall(fetchMock).url).toBe('/api/v1/admin/plugins/local%3Ap?descriptor=full');
  });

  it('oauth.status deduplicates concurrent in-flight requests per plugin id (D307)', async () => {
    let resolveFirst!: (value: Response) => void;
    const fetchMock = vi
      .fn()
      .mockImplementationOnce(
        () =>
          new Promise<Response>((resolve) => {
            resolveFirst = resolve;
          }),
      )
      .mockImplementation(async () => new Response(JSON.stringify({ configured: true, connected: false, status: 'disconnected' }), { status: 200 }));
    vi.stubGlobal('fetch', fetchMock);
    const first = adminApi.oauth.status('local:p');
    const second = adminApi.oauth.status('local:p');
    expect(second).toBe(first);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    resolveFirst(new Response(JSON.stringify({ configured: true, connected: true, status: 'connected' }), { status: 200 }));
    const [a, b] = await Promise.all([first, second]);
    expect(a).toBe(b);
    expect(a.status).toBe('connected');
    // Once settled, the next call issues a fresh request.
    await adminApi.oauth.status('local:p');
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });

  it('oauth: status/start/complete/disconnect', async () => {
    const fetchMock = mockFetch();
    await adminApi.oauth.status('local:p');
    expect(lastCall(fetchMock).url).toBe('/api/v1/admin/plugins/local%3Ap/oauth');
    await adminApi.oauth.start('local:p', { flow: 'authorization_code', open_browser: true });
    expect(lastCall(fetchMock).url).toBe('/api/v1/admin/plugins/local%3Ap/oauth/start');
    expect(JSON.parse(String(lastCall(fetchMock).init.body))).toEqual({
      flow: 'authorization_code',
      open_browser: true,
    });
    await adminApi.oauth.complete('local:p', 'http://127.0.0.1:8789/oauth/callback?code=1&state=2');
    expect(lastCall(fetchMock).url).toBe('/api/v1/admin/plugins/local%3Ap/oauth/complete');
    expect(JSON.parse(String(lastCall(fetchMock).init.body))).toEqual({
      redirect_url: 'http://127.0.0.1:8789/oauth/callback?code=1&state=2',
    });
    await adminApi.oauth.disconnect('local:p');
    expect(lastCall(fetchMock).url).toBe('/api/v1/admin/plugins/local%3Ap/oauth');
    expect(lastCall(fetchMock).init.method).toBe('DELETE');
  });
});

describe('error envelope readers (D264)', () => {
  it('reads details.hint / example / docs and folds the hint into toast text', () => {
    const error = new ApiError(400, 'invalid_request', 'bad source', {
      hint: 'use owner/repo',
      example: 'aimlapi/atomic-router-plugins',
      docs: 'https://github.com/aimlapi/atomic-router/blob/main/docs/plugins.md#install-update-remove',
    });
    expect(errorHint(error)).toBe('use owner/repo');
    expect(errorExample(error)).toBe('aimlapi/atomic-router-plugins');
    expect(errorDocs(error)).toBe('https://github.com/aimlapi/atomic-router/blob/main/docs/plugins.md#install-update-remove');
    expect(errorText(error)).toBe('bad source — use owner/repo');
    expect(errorHint(new Error('plain'))).toBeNull();
    expect(errorExample(new ApiError(500, 'x', 'm'))).toBeNull();
    expect(errorText(new Error('plain'))).toBe('plain');
    expect(errorHint(new ApiError(400, 'x', 'm', { hint: '   ' }))).toBeNull();
  });
});
