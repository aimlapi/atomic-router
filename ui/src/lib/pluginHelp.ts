// Static help for the eight shipped provider plugins (D210): display name, one-line purpose,
// price/free-limit summary, where to get the key, what leaves the machine. Matched by plugin
// key/slug tokens (`...provider_hirebase...`); unknown plugins fall back to their own label.

import type { Plugin } from './types';

export interface PluginHelp {
  /** Token used to match `provider_<token>` in a plugin key or slug. */
  token: string;
  name: string;
  purpose: string;
  price: string;
  keyHelp: string;
  keyUrl?: string;
  data: string;
}

export const PLUGIN_HELP: PluginHelp[] = [
  {
    token: 'aimlapi',
    name: 'AI/ML API',
    purpose: 'Chat, embedding, decision, audio, realtime and image models plus the Agent Tools catalog.',
    price:
      'Dynamic catalog prices come from AI/ML API: per-token chat/embedding/audio and per-call tools/media, listed on Models and Tools & media.',
    keyHelp: 'AI/ML API console → API keys',
    keyUrl: 'https://aimlapi.com/app/keys',
    data: 'Prompts, inputs and images go to api.aimlapi.com.',
  },
  {
    token: 'openrouter',
    name: 'OpenRouter',
    purpose:
      '625 models across six surfaces (chat, embedding, decision, realtime, TTS, STT) plus 133 image, video, 3D, rerank and server-tool entries.',
    price:
      'Priced per model from OpenRouter’s live catalog (per-token and per-unit); upstream-reported cost is recorded per request.',
    keyHelp: 'OpenRouter dashboard → Keys',
    keyUrl: 'https://openrouter.ai/keys',
    data: 'Prompts and inputs go to openrouter.ai.',
  },
  {
    token: 'fal',
    name: 'fal',
    purpose:
      '1,499 catalog entries: 1,497 per-model endpoints (62 tool, 1,435 media) plus the fal_schema and fal_request_get helpers.',
    price:
      'Each per-model entry lists its unit price + actual usd (1,447 priced, 50 unpriced — cost 0 unless reported); 1,465 have their own schema and 32 fall back to a generic schema (schema_unavailable).',
    keyHelp: 'fal dashboard → API keys',
    keyUrl: 'https://fal.ai/dashboard/keys',
    data: 'Prompts, images and media inputs go to queue.fal.run.',
  },
  {
    token: 'monid',
    name: 'Monid',
    purpose:
      'Pay-per-call gateway: 5,300 catalog entries (5,292 pinned endpoints + 8 static monid_* tools) and 9 embedding models.',
    price:
      'Each endpoint bills its own listed price as actual usd, capped by max_cost_usd; discovery and inspect are free.',
    keyHelp: 'Monid console',
    keyUrl: 'https://monid.ai',
    data: 'Tool arguments go to Monid endpoints; run cost is charged to your Monid wallet.',
  },
  {
    token: 'hirebase',
    name: 'Hirebase',
    purpose:
      '16 hirebase_* tools: live job and neural search, companies, insights, salary benchmarks, resume embed and hiring contacts.',
    price:
      'Free plan: 1,000 jobs, 100 companies, 25 insights, 5 salary benchmarks, 5 hiring-manager lookups (0 resume embeds). Then $0.005/job, $0.01/company, $0.01/insight, $0.25/salary benchmark, $0.002/resume embed; estimate/usage/status/categories/industries are free.',
    keyHelp: 'Hirebase account → Settings → API',
    keyUrl: 'https://app.hirebase.org/user/settings?section=api',
    data: 'Job queries and filters, and with consent resume text/file, go to api.hirebase.org.',
  },
  {
    token: 'atomic_mail_agentic',
    name: 'Atomic Mail',
    purpose: '14 mail_* tools: read, search and send email, list agents, calendar invites and usage.',
    price:
      'Free through the router (router cost $0). Free inbox: 100 messages/day, 100 MB storage, 50 recipients/message, 1 MB attachment.',
    keyHelp: 'No API key — connect your Atomic Mail account with OAuth on the Settings tab.',
    data: 'Email content and attachments (≤ 1 MB) go to mcp.atomicmail.ai. Sending is an external side effect — confirm first.',
  },
  {
    token: 'jev',
    name: 'Jev (TypeSafe)',
    purpose: 'Decision models (noul, choice, score, box) for judging and matching.',
    price: 'Input $0.042/Mtok (intro $0.021 through 2026-12-31), output free; 64k context per request.',
    keyHelp: 'TypeSafe console → API keys',
    data: 'State text (e.g. resume + job) and optional images go to api.typesafe.ai.',
  },
  {
    token: 'jobs',
    name: 'Jobs',
    purpose:
      '6 jobs_* tools for an end-to-end job hunt: profile, resume, job search and match, contacts, send application.',
    price:
      'Free through the router; composes Hirebase ($0.005/job and the meters above), Jev (< $0.001/batch) and Atomic Mail (free).',
    keyHelp: 'Uses the keys of its dependencies: hirebase and jev; Atomic Mail is connected with OAuth (no key).',
    data: 'Calls its dependencies: job data to Hirebase, resume/job text to Jev, email + attachment to Atomic Mail.',
  },
];

/** Help entry for a shipped plugin, matched on `provider_<token>` in key or slug; null otherwise. */
export function pluginHelp(plugin: Pick<Plugin, 'plugin_key' | 'slug'>): PluginHelp | null {
  const haystack = `${plugin.plugin_key} ${plugin.slug}`.toLowerCase();
  return (
    PLUGIN_HELP.find((help) => {
      const token = help.token.replace(/_/g, '[_-]');
      return new RegExp(`provider[_-]${token}(?![a-z0-9])`).test(haystack);
    }) ?? null
  );
}

/** Primary label for a plugin: the shipped plugin's display name when known. */
export function pluginLabel(plugin: Pick<Plugin, 'id' | 'plugin_key' | 'slug'>): string {
  const help = pluginHelp(plugin);
  if (help) return help.name;
  return plugin.id.startsWith('github:') ? plugin.id : plugin.slug;
}

/** One-line purpose for a plugin when known. */
export function pluginPurpose(plugin: Pick<Plugin, 'plugin_key' | 'slug'>): string | null {
  return pluginHelp(plugin)?.purpose ?? null;
}
