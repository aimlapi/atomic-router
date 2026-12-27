import { describe, expect, it } from 'vitest';
import {
  CHAT_MODEL_PLACEHOLDER,
  CLIENT_TABS,
  DATA_TOKEN_PLACEHOLDER,
  claudeMcpCommand,
  codexSnippet,
  cursorConfig,
  cursorMcpJson,
  freehandCommands,
  freehandConfig,
  hermesSnippet,
  isClientTab,
  opencodeSnippet,
  piSnippet,
} from './connect';
import type { ConnectInfo } from './types';

function connectInfo(overrides: Partial<ConnectInfo> = {}): ConnectInfo {
  return {
    version: '0.5.0',
    data_url: 'http://127.0.0.1:8787',
    mcp_url: 'http://127.0.0.1:8788/mcp',
    admin_url: 'http://127.0.0.1:8789/api/v1/admin',
    ui_url: 'http://127.0.0.1:8789/',
    admin_token_path: '/tmp/admin.token',
    client_key: { mode: 'any', sample: 'atomic-router-local', note: '', required_keys_count: 0 },
    mcp_requires_token: false,
    models: {},
    counts: { plugins: 0, tools: 0 },
    skills_uri: 'skill://router/atomic-router/SKILL.md',
    snippets: {
      freehand: {
        title: 'Freehand',
        description: '',
        api_base: 'http://127.0.0.1:8787/v1',
        api_key: 'atomic-router-local',
        mcp_url: 'http://127.0.0.1:8788/mcp',
      },
      claude_code: { title: 'Claude Code', description: '', env: {}, shell: '' },
      cursor: {
        title: 'Cursor',
        description: '',
        base_url: 'http://127.0.0.1:8787/v1',
        api_key: 'atomic-router-local',
        mcp: { url: 'http://127.0.0.1:8788/mcp', headers: { Authorization: 'Bearer atomic-router-local' } },
      },
      openai_sdk: { title: 'OpenAI SDK', description: '', base_url: '', api_key: '', python: '', node: '' },
      mcp: {
        title: 'Generic MCP',
        description: '',
        config: {
          mcpServers: {
            'atomic-router': {
              url: 'http://127.0.0.1:8788/mcp',
              headers: { Authorization: 'Bearer atomic-router-local' },
            },
          },
        },
        json: JSON.stringify({
          mcpServers: {
            'atomic-router': {
              url: 'http://127.0.0.1:8788/mcp',
              headers: { Authorization: 'Bearer atomic-router-local' },
            },
          },
        }),
      },
    },
    ...overrides,
  };
}

function requiredInfo(mcpRequiresToken: boolean): ConnectInfo {
  const base = connectInfo();
  const mcpKey = mcpRequiresToken ? DATA_TOKEN_PLACEHOLDER : 'atomic-router-local';
  return connectInfo({
    client_key: { mode: 'required', sample: DATA_TOKEN_PLACEHOLDER, note: '', required_keys_count: 2 },
    mcp_requires_token: mcpRequiresToken,
    snippets: {
      ...base.snippets,
      cursor: {
        ...base.snippets.cursor,
        api_key: DATA_TOKEN_PLACEHOLDER,
        mcp: { url: base.mcp_url, headers: { Authorization: `Bearer ${mcpKey}` } },
      },
      mcp: {
        title: 'Generic MCP',
        description: '',
        config: {
          mcpServers: {
            'atomic-router': { url: base.mcp_url, headers: { Authorization: `Bearer ${mcpKey}` } },
          },
        },
        json: JSON.stringify({
          mcpServers: { 'atomic-router': { url: base.mcp_url, headers: { Authorization: `Bearer ${mcpKey}` } } },
        }),
      },
    },
  });
}

describe('connect client snippets', () => {
  it('orders the client tabs with Freehand last among agents', () => {
    expect([...CLIENT_TABS]).toEqual([
      'claude-code',
      'codex',
      'cursor',
      'opencode',
      'hermes',
      'pi',
      'freehand',
      'openai-sdk',
      'mcp',
    ]);
    expect(isClientTab('codex')).toBe(true);
    expect(isClientTab('nope')).toBe(false);
    expect(isClientTab(null)).toBe(false);
  });

  it('carries the data plane URL/key and the MCP key across builders', () => {
    const any = connectInfo();
    const model = 'deepseek/deepseek-v4.1-flash';
    expect(codexSnippet(any, model)).toContain('base_url = "http://127.0.0.1:8787/v1"');
    expect(codexSnippet(any, model)).toContain('wire_api = "responses"');
    expect(codexSnippet(any, model)).toContain('url = "http://127.0.0.1:8788/mcp"');
    expect(codexSnippet(any, model)).toContain(model);
    expect(codexSnippet(any, CHAT_MODEL_PLACEHOLDER)).toContain(`"${CHAT_MODEL_PLACEHOLDER}"`);

    const opencode = JSON.parse(opencodeSnippet(any, model)) as {
      provider: { 'atomic-router': { options: { baseURL: string; apiKey: string }; models: Record<string, unknown> } };
    };
    expect(opencode.provider['atomic-router'].options.baseURL).toBe('http://127.0.0.1:8787/v1');
    expect(opencode.provider['atomic-router'].options.apiKey).toBe('atomic-router-local');
    expect(opencode.provider['atomic-router'].models[model]).toBeDefined();

    const pi = JSON.parse(piSnippet(any, model)) as {
      providers: { 'atomic-router': { baseUrl: string; api: string; apiKey: string; models: { id: string }[] } };
    };
    expect(pi.providers['atomic-router'].baseUrl).toBe('http://127.0.0.1:8787/v1');
    expect(pi.providers['atomic-router'].api).toBe('openai-completions');
    expect(pi.providers['atomic-router'].apiKey).toBe('atomic-router-local');
    expect(pi.providers['atomic-router'].models[0]!.id).toBe(model);

    expect(hermesSnippet(any, model)).toContain('hermes model');
    expect(hermesSnippet(any, model)).toContain('http://127.0.0.1:8787/v1');
    expect(hermesSnippet(any, model)).toContain(model);

    expect(cursorConfig(any)).toContain('http://127.0.0.1:8787/v1');
    expect(cursorConfig(any)).toContain('atomic-router-local');
    expect(JSON.parse(cursorMcpJson(any))).toEqual(JSON.parse(any.snippets.mcp.json));
    expect(claudeMcpCommand(any)).toContain('claude mcp add --transport http atomic-router http://127.0.0.1:8788/mcp');
    expect(claudeMcpCommand(any)).toContain('Authorization: Bearer atomic-router-local');
    expect(freehandCommands(any, model)).toContain('--model deepseek/deepseek-v4.1-flash');
    expect(freehandConfig(any, model)).toContain('"url": "http://127.0.0.1:8788/mcp"');
  });

  it('required data tokens use the placeholder while MCP keeps its own key rule (D231)', () => {
    const dataOnly = requiredInfo(false);
    expect(codexSnippet(dataOnly, 'm')).toContain(`ATOMIC_ROUTER_API_KEY=${DATA_TOKEN_PLACEHOLDER}`);
    expect(cursorConfig(dataOnly)).toContain(DATA_TOKEN_PLACEHOLDER);
    expect(claudeMcpCommand(dataOnly)).toContain('Bearer atomic-router-local');
    expect(JSON.parse(cursorMcpJson(dataOnly)).mcpServers['atomic-router'].headers.Authorization).toBe(
      'Bearer atomic-router-local',
    );
    expect(JSON.parse(piSnippet(dataOnly, 'm')).providers['atomic-router'].apiKey).toBe(DATA_TOKEN_PLACEHOLDER);
    expect(JSON.parse(opencodeSnippet(dataOnly, 'm')).provider['atomic-router'].options.apiKey).toBe(
      DATA_TOKEN_PLACEHOLDER,
    );

    const both = requiredInfo(true);
    expect(claudeMcpCommand(both)).toContain(`Bearer ${DATA_TOKEN_PLACEHOLDER}`);
    expect(JSON.parse(cursorMcpJson(both)).mcpServers['atomic-router'].headers.Authorization).toBe(
      `Bearer ${DATA_TOKEN_PLACEHOLDER}`,
    );
  });
});
