// Shapes of the admin REST API (spec/data-shapes.md §6). Every body is snake_case.

export interface PriceRule {
  measure: string;
  rate: number;
  per: number;
}

export interface Price {
  currency: string;
  rules: PriceRule[];
}

export type PluginSource = 'github' | 'local';
export type PluginStatus = 'active' | 'error' | 'incompatible';

export interface Plugin {
  id: string;
  plugin_key: string;
  slug: string;
  source: PluginSource;
  source_ref: string;
  version: string | null;
  sha256: string;
  status: PluginStatus;
  status_error: string | null;
  contract: string;
  hosts: string[];
  installed_at: number;
  updated_at: number;
  described_at: number;
  /** Declared dependency ids, as written in describe() (D148). */
  dependencies: string[];
  /** Declared ids not satisfied by an installed (non-incompatible) plugin (D148). */
  missing_dependencies: string[];
  /** Seconds between syncs; 0 = static catalog (D147). */
  catalog_ttl_s: number;
  /** Unix ms of the last successful sync(); 0 = never (D147). */
  synced_at: number;
  /** Last sync failure message; null when the last sync succeeded or never ran (D147). */
  sync_error: string | null;
  /** Required settings with no operator value and no default; a dynamic plugin with one
   * cannot sync (D184). */
  missing_settings: string[];
  /** Standardized-surface model rows in the catalog for this plugin (D186). */
  models_count: number;
  /** Tool/media entry rows in the catalog for this plugin (D186). */
  entries_count: number;
}

export type SettingKind = 'string' | 'secret' | 'bool' | 'number' | 'url';

export interface SettingDesc {
  name: string;
  kind: SettingKind;
  required: boolean;
  default: string | null;
  description: string | null;
}

export interface Setting extends SettingDesc {
  plugin_id: string;
  plugin_key: string;
  value: string | null;
}

export interface Alias {
  alias: string;
  target: string;
  updated_at: number;
}

export interface Model {
  plugin_id: string;
  plugin_key: string;
  surface: string;
  declared_name: string;
  name: string;
  capabilities: string[];
  plugin_price: Price;
  price: Price;
  price_source: 'plugin' | 'operator';
  sort_price: number;
  refreshed_at: number;
}

export type EntryKind = 'tool' | 'media';

export interface ToolEntry {
  plugin_id: string;
  plugin_key: string;
  kind: EntryKind;
  local_name: string;
  mcp_name: string;
  description: string;
  input_schema: Record<string, unknown>;
  output_schema: Record<string, unknown> | null;
  tags: string[];
  plugin_price: Price;
  price: Price;
  price_source: 'plugin' | 'operator';
  sort_price: number;
  refreshed_at: number;
}

export interface SearchItem {
  name: string;
  description: string;
  plugin_id: string;
  score: number;
  price: Price;
  sort_price: number;
}

export type RequestStatus = 'ok' | 'error' | 'cancelled';

export interface PromptBreakdown {
  router_prompt: number;
  merged_tools: number;
  client: number;
}

export interface MediaOutput {
  url: string;
  kind: string;
  content_type?: string | null;
  width?: number | null;
  height?: number | null;
}

export interface RecordRow {
  id: string;
  started_at: number;
  finished_at: number;
  kind: string;
  wire_format: string;
  model: string | null;
  /** Tool/entry name for `mcp_tool` records (null for model requests); optional while older rows lack it. */
  entry?: string | null;
  status: RequestStatus;
  http_status: number | null;
  latency_ms: number;
  tokens_in: number;
  tokens_out: number;
  cached_tokens_in: number;
  cost_usd: number;
  error_code: string | null;
  error_message: string | null;
  attempts: number;
  tool_rounds: number;
  prompt_breakdown: PromptBreakdown | null;
  media_output: MediaOutput[] | null;
}

export interface RecordCountGroup {
  requests: number;
  cost_usd: number;
}

export interface RecordCounts {
  requests: number;
  tokens_in: number;
  tokens_out: number;
  cached_tokens_in: number;
  cost_usd: number;
  by_model: (RecordCountGroup & { model: string | null })[];
  by_alias: (RecordCountGroup & { alias: string | null })[];
  by_plugin: (RecordCountGroup & { plugin_id: string | null })[];
}

export interface BudgetStatus {
  budget_usd: number;
  period: string;
  spent_usd: number;
  remaining_usd: number | null;
}

export interface RecordListResponse {
  items: RecordRow[];
  counts: RecordCounts;
  budget: BudgetStatus;
}

export interface Attempt {
  id: string;
  request_id: string;
  attempt_index: number;
  kind: string;
  plugin_id: string | null;
  provider_model: string | null;
  entry: string | null;
  status: string;
  http_status: number | null;
  latency_ms: number;
  tokens_in: number;
  tokens_out: number;
  cached_tokens_in: number;
  cost_usd: number;
  usage: unknown | null;
  error_code: string | null;
  error_message: string | null;
  started_at: number;
}

export interface DescriptorModel {
  declared_name: string;
  surface: string;
  capabilities: string[];
  price: Price;
}

export interface DescriptorEntry {
  kind: EntryKind;
  manifest: {
    name: string;
    description: string;
    input_schema: Record<string, unknown>;
    output_schema: Record<string, unknown> | null;
    tags: string[];
    price: Price;
  };
}

export interface DescriptorSkill {
  name: string;
  description: string;
  files: { path: string; contents: string }[];
}

export interface Descriptor {
  contract: string;
  models?: DescriptorModel[];
  entries?: DescriptorEntry[];
  skills?: DescriptorSkill[];
  settings?: SettingDesc[];
  hosts?: string[];
}

export interface PluginDetail {
  plugin: Plugin;
  descriptor: Descriptor | null;
  settings: SettingDesc[];
}

export interface RecordDetail {
  request: RecordRow;
  attempts: Attempt[];
}

export interface Items<T> {
  items: T[];
}

export interface ErrorBody {
  error: {
    code: string;
    message: string;
    details?: unknown;
  };
}

export interface ConnectClientKey {
  mode: 'any' | 'required';
  sample: string;
  note: string;
  required_keys_count: number;
}

export interface ConnectFreehandSnippet {
  title: string;
  description: string;
  api_base: string;
  api_key: string;
  mcp_url: string;
}

export interface ConnectClaudeCodeSnippet {
  title: string;
  description: string;
  env: Record<string, string>;
  shell: string;
}

export interface ConnectCursorSnippet {
  title: string;
  description: string;
  base_url: string;
  api_key: string;
  mcp: { url: string; headers: Record<string, string> };
}

export interface ConnectOpenAiSdkSnippet {
  title: string;
  description: string;
  base_url: string;
  api_key: string;
  python: string;
  node: string;
}

export interface ConnectMcpConfig {
  mcpServers: {
    'atomic-router': {
      url: string;
      headers: { Authorization: string };
    };
  };
}

export interface ConnectMcpSnippet {
  title: string;
  description: string;
  config: ConnectMcpConfig;
  json: string;
}

/** `GET /api/v1/admin/connect` (`admin_connect_info`, D190): bound URLs, client key rule, counts, snippets. */
export interface ConnectInfo {
  version: string;
  data_url: string;
  mcp_url: string;
  admin_url: string;
  ui_url: string;
  admin_token_path: string;
  client_key: ConnectClientKey;
  /** `[mcp] require_token` (D211): every `/mcp` request needs a configured data token. */
  mcp_requires_token: boolean;
  models: Record<string, number>;
  counts: { plugins: number; tools: number };
  skills_uri: string;
  snippets: {
    freehand: ConnectFreehandSnippet;
    claude_code: ConnectClaudeCodeSnippet;
    cursor: ConnectCursorSnippet;
    openai_sdk: ConnectOpenAiSdkSnippet;
    mcp: ConnectMcpSnippet;
  };
}

// --- v0.4: UpdateInfo (spec/data-shapes.md §6, admin_update_info) ---

export type UpdateStatus = 'idle' | 'checking' | 'available' | 'downloading' | 'staged' | 'applying' | 'error';

export interface UpdateLatest {
  version: string;
  tag: string;
  release_url: string;
  asset: string;
  size: number;
  sha256: string;
  signature_verified: boolean;
}

export interface UpdateDownload {
  bytes: number;
  total: number | null;
  started_at: string;
}

export type UpdateErrorKind =
  | 'network'
  | 'rate_limited'
  | 'not_found_or_private'
  | 'unsupported_platform'
  | 'checksum'
  | 'signature'
  | 'version_mismatch'
  | 'disk_full'
  | 'permission'
  | 'managed_externally'
  | 'other';

export interface UpdateError {
  at: string;
  kind: UpdateErrorKind;
  message: string;
  retry_at: string | null;
}

export interface UpdateInfo {
  current_version: string;
  enabled: boolean;
  channel: 'stable' | 'prerelease';
  status: UpdateStatus;
  checked_at: string | null;
  last_success_at: string | null;
  latest: UpdateLatest | null;
  staged: boolean;
  download: UpdateDownload | null;
  ignored_version: string | null;
  applying: boolean;
  rolled_back: boolean;
  restart_required: boolean;
  last_error: UpdateError | null;
  plugin_error: { at: string; message: string } | null;
}

export interface UpdateApplyResponse {
  status: 'applying';
  from_version: string;
  to_version: string;
  restart: 'service' | 'foreground';
  restart_in_ms: number;
}

// --- v0.4: Analytics (spec/data-shapes.md §6, admin_analytics_query) ---

export type AnalyticsSource = 'requests' | 'attempts';
export type AnalyticsRange = '24h' | '7d' | '30d' | '90d' | 'all';
export type AnalyticsBucket = 'none' | 'hour' | 'day' | 'week' | 'month';
export type AnalyticsOrderBy =
  | 'bucket_start'
  | 'requests'
  | 'errors'
  | 'error_rate'
  | 'tokens_in'
  | 'tokens_out'
  | 'cached_tokens_in'
  | 'cost_usd'
  | 'latency_ms_avg'
  | 'latency_ms_max';

export interface AnalyticsQuery {
  source?: AnalyticsSource;
  range?: AnalyticsRange;
  from?: string | number;
  to?: string | number;
  bucket?: AnalyticsBucket;
  group_by?: string;
  order_by?: AnalyticsOrderBy;
  order?: 'asc' | 'desc';
  limit?: number;
  percentiles?: string;
  model?: string;
  kind?: string;
  request_kind?: string;
  status?: string;
  wire_format?: string;
  error_code?: string;
  plugin_id?: string;
  provider_model?: string;
  entry?: string;
}

export interface AnalyticsMetrics {
  requests: number;
  errors: number;
  error_rate: number;
  tokens_in: number;
  tokens_out: number;
  cached_tokens_in: number;
  cost_usd: number;
  latency_ms_avg: number | null;
  latency_ms_max: number | null;
  attempts?: number;
  latency_ms_p50?: number;
  latency_ms_p95?: number;
  latency_ms_p99?: number;
}

export type AnalyticsRow = AnalyticsMetrics & {
  bucket_start?: string;
  [key: string]: unknown;
};

export interface AnalyticsResponse {
  source: AnalyticsSource;
  from: string;
  to: string;
  from_ms: number;
  to_ms: number;
  bucket: AnalyticsBucket;
  group_by: string[];
  currency: 'USD';
  totals: AnalyticsMetrics;
  rows: AnalyticsRow[];
  row_count: number;
  truncated: boolean;
  generated_at: string;
}
