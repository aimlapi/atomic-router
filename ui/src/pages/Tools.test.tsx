// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render } from 'solid-js/web';
import type { ToolEntry, ToolListResponse } from '../lib/types';

const api = vi.hoisted(() => ({
  plugins: {
    list: vi.fn(),
  },
  tools: {
    list: vi.fn(),
    search: vi.fn(),
    setPrice: vi.fn(),
    resetPrice: vi.fn(),
  },
}));

vi.mock('../lib/api', () => ({
  adminApi: api,
  errorText: (error: unknown) => (error instanceof Error ? error.message : String(error)),
}));

import { Tools } from './Tools';

const price = { currency: 'USD', rules: [{ measure: 'calls', rate: 0.01, per: 1 }] };

function tool(index: number, full = false, kind: ToolEntry['kind'] = 'tool'): ToolEntry {
  const local = `${kind}${String(index).padStart(4, '0')}`;
  return {
    plugin_id: 'local:big',
    plugin_key: 'local:big',
    kind,
    local_name: local,
    mcp_name: `local_big__${local}`,
    description: `synthetic entry ${index}`,
    ...(full ? { input_schema: { type: 'object', title: `schema ${index}` }, output_schema: null } : {}),
    tags: ['synthetic'],
    plugin_price: price,
    price,
    price_source: 'plugin',
    sort_price: 0.01,
    refreshed_at: 1,
  };
}

function page(items: ToolEntry[], next: string | null, total: number): ToolListResponse {
  return { items, next_cursor: next, total };
}

type ListArgs = {
  limit?: number;
  cursor?: string;
  fields?: string;
  q?: string;
  kind?: string;
  plugin?: string;
  name?: string;
  priceSource?: string;
};

describe('Tools page server-side paging, filters and search (D299/D336)', () => {
  beforeEach(() => {
    api.plugins.list.mockReset();
    api.tools.list.mockReset();
    api.tools.search.mockReset();
    api.tools.setPrice.mockReset();
    api.tools.resetPrice.mockReset();
    api.plugins.list.mockResolvedValue({
      items: [
        {
          id: 'local:big',
          plugin_key: 'local:big',
          slug: 'local_big',
          status: 'active',
          missing_settings: [],
          catalog_ttl_s: 0,
          source: 'local',
        },
      ],
    });
    api.tools.list.mockImplementation(async (args?: ListArgs) => {
      if (args?.name) {
        return page([tool(0, args.fields === 'full')], null, 1);
      }
      if (args?.priceSource === 'operator') {
        return page([], null, 4);
      }
      if (args?.q) {
        return page([tool(0)], '1', 2);
      }
      if (args?.kind === 'media') {
        return page([tool(5, false, 'media')], null, 1);
      }
      if (args?.plugin) {
        return page([tool(1)], null, 1);
      }
      if (args?.cursor === 'page-2-cursor') {
        return page([tool(101), tool(102)], null, 103);
      }
      return page([tool(0), tool(1), tool(2)], 'page-2-cursor', 103);
    });
    api.tools.search.mockResolvedValue({ items: [] });
  });
  afterEach(() => {
    document.body.innerHTML = '';
  });

  const pageCalls = () =>
    api.tools.list.mock.calls.filter(
      (call) => (call[0] as ListArgs | undefined)?.limit === 100,
    );

  it('loads 100-row summary pages, walks next/prev cursors and searches with a real total', async () => {
    const host = document.createElement('div');
    document.body.appendChild(host);
    const dispose = render(() => <Tools />, host);
    await vi.waitFor(() => expect(pageCalls()).toHaveLength(1));
    expect(pageCalls()[0][0]).toMatchObject({ limit: 100, fields: 'summary' });
    await vi.waitFor(() => expect(host.querySelectorAll('tbody tr').length).toBe(3));
    expect(host.textContent).toContain('1-3');
    expect(host.textContent).toContain('of 103');
    // Operator-price count comes from the server-side price_source=operator query.
    await vi.waitFor(() => expect(host.textContent).toContain('4 of'));
    expect(
      api.tools.list.mock.calls.some(
        (call) => (call[0] as ListArgs | undefined)?.priceSource === 'operator',
      ),
    ).toBe(true);

    // Next page requests the previous page's last mcp_name as cursor.
    host.querySelector<HTMLButtonElement>('button[aria-label="Next page"]')!.click();
    await vi.waitFor(() => expect(pageCalls()).toHaveLength(2));
    expect(pageCalls()[1][0]).toMatchObject({ limit: 100, cursor: 'page-2-cursor', fields: 'summary' });
    await vi.waitFor(() => expect(host.querySelectorAll('tbody tr').length).toBe(2));
    expect(host.textContent).toContain('101-102');
    expect(host.querySelector<HTMLButtonElement>('button[aria-label="Next page"]')!.disabled).toBe(true);

    // Previous returns to the first page from the cursor stack.
    host.querySelector<HTMLButtonElement>('button[aria-label="Previous page"]')!.click();
    await vi.waitFor(() => expect(host.querySelectorAll('tbody tr').length).toBe(3));
    expect(pageCalls().at(-1)?.[0]).toMatchObject({ limit: 100, fields: 'summary' });
    expect(pageCalls().at(-1)?.[0].cursor).toBeUndefined();

    // The search box is a debounced server-side FTS `q` query with a real total; it pages
    // through the offset cursor instead of silently capping at 50 rows.
    const input = host.querySelector<HTMLInputElement>('input[placeholder="Search tools and media by name or description…"]')!;
    input.value = 'image';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    await vi.waitFor(
      () => expect(pageCalls().some((call) => (call[0] as ListArgs)?.q === 'image')).toBe(true),
      { timeout: 1000 },
    );
    const qCall = pageCalls().find((call) => (call[0] as ListArgs)?.q === 'image')!;
    expect(qCall[0]).toMatchObject({ limit: 100, fields: 'summary', q: 'image' });
    await vi.waitFor(() => expect(host.textContent).toContain('1-1 of 2'));
    const nextAfterSearch = host.querySelector<HTMLButtonElement>('button[aria-label="Next page"]')!;
    expect(nextAfterSearch.disabled).toBe(false);
    nextAfterSearch.click();
    await vi.waitFor(() =>
      expect(
        pageCalls().some(
          (call) => (call[0] as ListArgs)?.q === 'image' && (call[0] as ListArgs)?.cursor === '1',
        ),
      ).toBe(true),
    );
    dispose();
  });

  it('sends kind and plugin filters to the server and resets paging', async () => {
    const host = document.createElement('div');
    document.body.appendChild(host);
    const dispose = render(() => <Tools />, host);
    await vi.waitFor(() => expect(pageCalls()).toHaveLength(1));

    // Kind select → server-side `kind=media` (Kobalte opens on ArrowDown in jsdom).
    host
      .querySelector<HTMLButtonElement>('button[aria-label="Kind"]')!
      .dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }));
    await vi.waitFor(() =>
      expect(Array.from(document.querySelectorAll('[role="option"]')).some((o) => o.textContent?.includes('media'))).toBe(true),
    );
    const mediaOption = Array.from(document.querySelectorAll<HTMLElement>('[role="option"]')).find(
      (o) => o.textContent?.trim() === 'media',
    )!;
    mediaOption.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
    mediaOption.click();
    await vi.waitFor(() =>
      expect(pageCalls().some((call) => (call[0] as ListArgs)?.kind === 'media')).toBe(true),
    );
    await vi.waitFor(() => expect(host.textContent).toContain('1-1 of 1'));

    // Plugin select → server-side `plugin=<plugin id>`.
    host
      .querySelector<HTMLButtonElement>('button[aria-label="Plugin"]')!
      .dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }));
    await vi.waitFor(() =>
      expect(Array.from(document.querySelectorAll('[role="option"]')).some((o) => o.textContent?.includes('local_big'))).toBe(true),
    );
    const pluginOption = Array.from(document.querySelectorAll<HTMLElement>('[role="option"]')).find(
      (o) => o.textContent?.trim() === 'local_big',
    )!;
    pluginOption.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
    pluginOption.click();
    await vi.waitFor(() =>
      expect(
        pageCalls().some(
          (call) => (call[0] as ListArgs)?.plugin === 'local:big' && (call[0] as ListArgs)?.kind === 'media',
        ),
      ).toBe(true),
    );
    dispose();
  });

  it('opens the detail dialog with an exact-name fields=full fetch for summary rows', async () => {
    const host = document.createElement('div');
    document.body.appendChild(host);
    const dispose = render(() => <Tools />, host);
    await vi.waitFor(() => expect(host.querySelectorAll('tbody tr').length).toBe(3));
    const nameButton = Array.from(host.querySelectorAll('button')).find(
      (button) => button.textContent?.includes('local_big__tool0000'),
    )!;
    nameButton.click();
    await vi.waitFor(() =>
      expect(
        api.tools.list.mock.calls.some(
          (call) =>
            (call[0] as ListArgs)?.name === 'local_big__tool0000' &&
            (call[0] as ListArgs)?.fields === 'full',
        ),
      ).toBe(true),
    );
    await vi.waitFor(() => expect(document.body.textContent).toContain('schema 0'));
    dispose();
  });
});
