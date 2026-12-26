// One map of every documentation link the admin UI renders (D277).
// Targets are `https://github.com/aimlapi/atomic-router/blob/main/<path>#<anchor>`;
// `docs.test.ts` checks every anchor against the local docs headings (GitHub slug rules)
// and fails on a mismatch. Entries marked `pending` are anchors the v0.5 docs truth pass
// adds during integration (see the S7 report for the full list).

export const REPO_BLOB = 'https://github.com/aimlapi/atomic-router/blob/main/';
export const DOCS_BASE = `${REPO_BLOB}docs/`;
/** Sidebar "Docs ↗" target. */
export const DOCS_TREE_URL = 'https://github.com/aimlapi/atomic-router/tree/main/docs';

/** Docs files that live under `docs/<file>.md`. */
export type DocFile = 'usage' | 'plugins' | 'registry' | 'self-hosting' | 'keys-needed' | 'privacy';
/** Docs-like files outside `docs/` addressed by repo path. */
export type RepoDoc = 'spec/security.md' | 'spec/provider-contract.md' | 'skills/atomic-router-security/SKILL.md' | 'README.md';

export const docsUrl = (file: DocFile, anchor?: string): string =>
  `${DOCS_BASE}${file}.md${anchor ? `#${anchor}` : ''}`;

export const repoUrl = (path: RepoDoc, anchor?: string): string =>
  `${REPO_BLOB}${path}${anchor ? `#${anchor}` : ''}`;

export interface DocLinkDef {
  file: DocFile | RepoDoc;
  anchor?: string;
  label: string;
  /** Anchor (or whole file) is added by the integration docs pass; either state passes. */
  pending?: true;
}

export const DOCS_LINKS = {
  // docs/usage.md — existing sections
  listeners: { file: 'usage', anchor: '1-listeners-and-urls', label: 'Listeners & URLs' },
  connect: { file: 'usage', anchor: '2-connect-clients', label: 'Connect guide' },
  models: { file: 'usage', anchor: '3-models-and-standardized-surfaces', label: 'Models & surfaces' },
  aliases: { file: 'usage', anchor: '4-fallback-aliases-and-failover', label: 'Aliases & failover' },
  tools: { file: 'usage', anchor: '5-tools-and-media-over-mcp', label: 'Tools & media' },
  media: { file: 'usage', anchor: '6-images-and-fal-media-entries', label: 'fal media' },
  pluginsKeys: { file: 'usage', anchor: '7-plugins-and-keys', label: 'Plugins & keys' },
  adminApi: { file: 'usage', anchor: '8-admin-ui-and-admin-api', label: 'Admin API' },
  records: { file: 'usage', anchor: '9-records-costs-and-budgets', label: 'Records & budgets' },
  agents: { file: 'usage', anchor: '11-built-for-agents', label: 'Agent skills' },
  caveats: { file: 'usage', anchor: '12-caveats-and-risks', label: 'Caveats & risks' },
  timeouts: { file: 'usage', anchor: '13-streaming-keepalive-and-timeouts', label: 'Timeouts' },
  updates: { file: 'usage', anchor: '14-updates', label: 'Updates' },
  analytics: { file: 'usage', anchor: '15-usage-analytics', label: 'Analytics' },
  telemetry: { file: 'usage', anchor: '16-telemetry-planned-d255', label: 'Telemetry' },
  // docs/usage.md — v0.5 additions (integration)
  pluginUpdates: { file: 'usage', anchor: 'plugin-updates', label: 'Plugin updates', pending: true },
  oauth: { file: 'usage', anchor: '17-oauth-connections', label: 'OAuth connections', pending: true },
  claudeCode: { file: 'usage', anchor: 'claude-code', label: 'Claude Code guide', pending: true },
  codex: { file: 'usage', anchor: 'codex', label: 'Codex guide', pending: true },
  cursor: { file: 'usage', anchor: 'cursor', label: 'Cursor guide', pending: true },
  opencode: { file: 'usage', anchor: 'opencode', label: 'OpenCode guide', pending: true },
  hermes: { file: 'usage', anchor: 'hermes', label: 'Hermes guide', pending: true },
  pi: { file: 'usage', anchor: 'pi', label: 'Pi guide', pending: true },
  freehand: { file: 'usage', anchor: 'freehand', label: 'Freehand guide', pending: true },
  openaiSdk: { file: 'usage', anchor: 'openai-sdk', label: 'OpenAI SDK guide', pending: true },
  genericMcp: { file: 'usage', anchor: 'generic-mcp', label: 'MCP guide', pending: true },

  // docs/plugins.md
  plugins: { file: 'plugins', anchor: 'the-plugins', label: 'What is a plugin?', pending: true },
  pluginsShipped: { file: 'plugins', anchor: 'the-eight-shipped-plugins', label: 'Shipped plugins' },
  installUpdateRemove: { file: 'plugins', anchor: 'install-update-remove', label: 'Install & sources' },
  settingsKeys: { file: 'plugins', anchor: 'settings-and-keys', label: 'Settings & keys' },
  catalogs: { file: 'plugins', anchor: 'dynamic-catalogs-and-sync', label: 'Dynamic catalogs & sync' },
  dependencies: { file: 'plugins', anchor: 'dependencies-and-combo-plugins', label: 'Dependencies' },
  writePlugin: { file: 'plugins', anchor: 'write-your-own-plugin', label: 'Write a plugin' },
  registries: { file: 'plugins', anchor: 'registries', label: 'Registries', pending: true },
  oauthSettings: { file: 'plugins', anchor: 'oauth-settings', label: 'OAuth settings', pending: true },
  pluginsCaveats: { file: 'plugins', anchor: 'caveats', label: 'Trust & sandbox' },

  // docs/registry.md (new in v0.5)
  registryIndexSchema: { file: 'registry', anchor: 'registry-index-schema', label: 'Index schema', pending: true },
  publishingRegistry: { file: 'registry', anchor: 'publishing-a-registry', label: 'Publishing a registry', pending: true },
  installSources: { file: 'registry', anchor: 'install-sources', label: 'Install sources', pending: true },
  registryAdminOps: { file: 'registry', anchor: 'admin-ops', label: 'Registry admin ops', pending: true },
  registryTrust: { file: 'registry', anchor: 'caching-offline-and-trust', label: 'Trust & offline', pending: true },

  // docs/self-hosting.md
  ports: { file: 'self-hosting', anchor: 'ports-fallback-and-the-readiness-line', label: 'Ports & readiness' },
  selfHostConnect: { file: 'self-hosting', anchor: 'connect-clients', label: 'Connect clients' },
  exposing: { file: 'self-hosting', anchor: 'exposing-beyond-loopback', label: 'Access control' },
  adminTokenRotation: { file: 'self-hosting', anchor: 'admin-token-rotation', label: 'Rotate token' },
  backup: { file: 'self-hosting', anchor: 'backup-and-restore', label: 'Backup & restore' },
  healthMetrics: { file: 'self-hosting', anchor: 'health-and-metrics-quick-check', label: 'Health & metrics' },
  releaseSigning: { file: 'self-hosting', anchor: 'releases-and-update-signing', label: 'Signing' },
  analyticsRetention: { file: 'self-hosting', anchor: 'usage-analytics-retention', label: 'Retention' },
  defaultPlugins: { file: 'self-hosting', anchor: 'default-plugins', label: 'Default plugins' },

  // other docs and repo files
  keysNeeded: { file: 'keys-needed', label: 'Keys needed' },
  privacyPayload: { file: 'privacy', anchor: 'planned-payload', label: 'Planned payload' },
  security: { file: 'spec/security.md', label: 'Security model' },
  providerContract: { file: 'spec/provider-contract.md', label: 'Provider contract' },
  securitySkill: { file: 'skills/atomic-router-security/SKILL.md', label: 'Security skill' },
  quickstart: { file: 'README.md', anchor: '60-second-quickstart', label: '60-second quickstart' },
} as const satisfies Record<string, DocLinkDef>;

export type DocKey = keyof typeof DOCS_LINKS;

export function isDocsFile(file: DocLinkDef['file']): file is DocFile {
  return !file.endsWith('.md');
}

/** Full URL for one `DOCS_LINKS` entry. */
export function linkUrl(def: Pick<DocLinkDef, 'file' | 'anchor'>): string {
  return isDocsFile(def.file) ? docsUrl(def.file, def.anchor) : repoUrl(def.file, def.anchor);
}
