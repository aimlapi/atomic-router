import { A, useParams } from '@solidjs/router';
import { For, Show, createResource } from 'solid-js';
import { DocsLink } from '../components/DocsLink';
import { PageHeader } from '../components/PageHeader';
import { Badge, Button, Card, CardContent, CardDescription, CardHeader, CardTitle, Copy, DataTable, EmptyState, ErrorState, Icon, Spinner, type Column } from '../uikit';
import { adminApi } from '../lib/api';
import { formatMs, formatTokens, formatUsd, prettyJson } from '../lib/format';
import { formatLocalTimestamp, localZoneLabel } from '../lib/time';
import { recordStatusColor } from '../lib/status';
import type { Attempt } from '../lib/types';

function Field(props: { label: string; children: any; mono?: boolean }) {
  return (
    <div class="flex flex-col gap-0.5">
      <span class="text-[11px] font-medium tracking-wide text-muted-foreground uppercase">{props.label}</span>
      <span class={`break-all text-sm ${props.mono ? 'font-mono text-xs' : ''}`}>{props.children}</span>
    </div>
  );
}

function attemptStatusColor(status: string) {
  if (status === 'ok') return 'green' as const;
  if (status === 'error') return 'red' as const;
  if (status === 'cancelled') return 'amber' as const;
  return 'gray' as const;
}

export function RecordDetail() {
  const params = useParams();
  const recordId = () => decodeURIComponent(params.id ?? '');
  const [data, { refetch }] = createResource(recordId, async (id) => await adminApi.records.get(id));

  const columns: Column<Attempt>[] = [
    {
      name: 'attempt_index',
      label: '#',
      render: (attempt) => <span class="tabular-nums">{attempt.attempt_index}</span>,
    },
    {
      name: 'kind',
      label: 'Kind',
      render: (attempt) => <Badge color="gray">{attempt.kind}</Badge>,
    },
    {
      name: 'status',
      label: 'Status',
      render: (attempt) => <Badge color={attemptStatusColor(attempt.status)}>{attempt.status}</Badge>,
    },
    {
      name: 'plugin_id',
      label: 'Plugin',
      render: (attempt) => (
        <span class="block max-w-[160px] truncate text-xs text-muted-foreground" title={attempt.plugin_id ?? ''}>
          {attempt.plugin_id ?? '—'}
        </span>
      ),
    },
    {
      name: 'target',
      label: 'Target',
      render: (attempt) => (
        <div class="max-w-[180px]">
          <div class="truncate font-mono text-xs">{attempt.provider_model ?? attempt.entry ?? '—'}</div>
          <Show when={attempt.provider_model && attempt.entry}>
            <div class="truncate font-mono text-[11px] text-muted-foreground">{attempt.entry}</div>
          </Show>
        </div>
      ),
    },
    {
      name: 'http_status',
      label: 'HTTP',
      align: 'right',
      render: (attempt) => <span class="tabular-nums">{attempt.http_status ?? '—'}</span>,
    },
    {
      name: 'latency_ms',
      label: 'Latency',
      align: 'right',
      render: (attempt) => <span class="tabular-nums">{formatMs(attempt.latency_ms)}</span>,
    },
    {
      name: 'tokens',
      label: 'Tokens in / out',
      align: 'right',
      render: (attempt) => (
        <span class="tabular-nums">
          {formatTokens(attempt.tokens_in)} / {formatTokens(attempt.tokens_out)}
        </span>
      ),
    },
    {
      name: 'cost_usd',
      label: 'Cost',
      align: 'right',
      render: (attempt) => <span class="tabular-nums">{formatUsd(attempt.cost_usd)}</span>,
    },
    {
      name: 'error',
      label: 'Error',
      render: (attempt) => (
        <div class="max-w-[200px]">
          <Show when={attempt.error_code || attempt.error_message}>
            <div class="truncate font-mono text-[11px] text-destructive" title={attempt.error_message ?? ''}>
              {attempt.error_code ?? ''}
            </div>
            <div class="truncate text-[11px] text-muted-foreground" title={attempt.error_message ?? ''}>
              {attempt.error_message}
            </div>
          </Show>
        </div>
      ),
    },
    {
      name: 'usage',
      label: 'Usage',
      render: (attempt) => (
        <Show when={attempt.usage} fallback={<span class="text-xs text-muted-foreground">—</span>}>
          <details class="text-xs">
            <summary class="cursor-pointer text-muted-foreground hover:text-foreground">JSON</summary>
            <pre class="custom-scrollbar mt-1 max-h-48 max-w-[260px] overflow-auto rounded-md border border-border bg-muted/40 p-2 font-mono text-[11px]">
              {prettyJson(attempt.usage)}
            </pre>
          </details>
        </Show>
      ),
    },
  ];

  return (
    <div>
      <A href="/records" class="mb-3 inline-flex items-center gap-1.5 text-sm text-muted-foreground hover:text-foreground">
        <Icon name="ph:arrow-left" class="size-4" />
        Records
      </A>

      <Show when={data.error}>
        <ErrorState error={data.error} onRetry={() => void refetch()} class="mb-4" />
      </Show>
      <Show when={data.loading && !data()}>
        <Spinner class="size-6 text-muted-foreground" text="Loading record…" />
      </Show>

      <Show when={data()}>
        {(detail) => {
          const record = () => detail().request;
          const attempts = () => detail().attempts;
          return (
            <>
              <PageHeader
                title="Request record"
                eyebrow={
                  <div class="mb-1 flex flex-wrap items-center gap-2">
                    <Badge color={recordStatusColor(record().status)}>{record().status}</Badge>
                    <Badge color="gray">{record().kind}</Badge>
                    <Badge color="gray">{record().wire_format}</Badge>
                    <span class="font-mono text-xs text-muted-foreground">{record().id}</span>
                    <Copy value={record().id} label="Copy request id" />
                  </div>
                }
                description={
                  <>
                    {record().model ?? undefined}{' '}
                    <DocsLink to="records">Records &amp; budgets →</DocsLink>{' '}
                    <DocsLink to="tools">Tools &amp; media →</DocsLink>
                  </>
                }
                actions={
                  <Button variant="outline" size="sm" onClick={() => void refetch()}>
                    <Icon name="ph:arrow-clockwise" />
                    Refresh
                  </Button>
                }
              />

              <Card class="mb-6">
                <CardHeader>
                  <CardTitle>Request</CardTitle>
                  <CardDescription>
                    Started / finished timestamps are shown in local time ({localZoneLabel()}); Analytics and the
                    API report UTC.
                  </CardDescription>
                </CardHeader>
                <CardContent>
                  <div class="grid grid-cols-2 gap-x-8 gap-y-4 sm:grid-cols-3 lg:grid-cols-4">
                    <Field label="Status">{record().status}</Field>
                    <Field label="HTTP status">{record().http_status ?? '—'}</Field>
                    <Field label="Kind">{record().kind}</Field>
                    <Field label="Wire format">{record().wire_format}</Field>
                    <Field label="Model" mono>{record().model ?? '—'}</Field>
                    <Field label="Latency">{formatMs(record().latency_ms)}</Field>
                    <Field label="Started (local)">{formatLocalTimestamp(record().started_at)}</Field>
                    <Field label="Finished (local)">{formatLocalTimestamp(record().finished_at)}</Field>
                    <Field label="Tokens in">{formatTokens(record().tokens_in)}</Field>
                    <Field label="Tokens out">{formatTokens(record().tokens_out)}</Field>
                    <Field label="Cached tokens in">{formatTokens(record().cached_tokens_in)}</Field>
                    <Field label="Cost">{formatUsd(record().cost_usd)}</Field>
                    <Field label="Attempts">{record().attempts}</Field>
                    <Field label="Tool rounds">{record().tool_rounds}</Field>
                    <Field label="Error code" mono>{record().error_code ?? '—'}</Field>
                    <Field label="Error message">{record().error_message ?? '—'}</Field>
                  </div>
                  <Show when={record().media_output && (record().media_output ?? []).length > 0}>
                    <div class="mt-6 border-t border-border pt-4">
                      <div class="mb-2 text-xs font-medium tracking-wide text-muted-foreground uppercase">
                        Media output
                      </div>
                      <div class="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
                        <For each={record().media_output ?? []}>
                          {(item) => (
                            <div class="overflow-hidden rounded-lg border border-border bg-muted/30">
                              <Show when={item.kind === 'image'}>
                                <a href={item.url} target="_blank" rel="noreferrer noopener">
                                  <img
                                    src={item.url}
                                    alt="media output"
                                    class="h-36 w-full bg-card object-contain"
                                    loading="lazy"
                                  />
                                </a>
                              </Show>
                              <Show when={item.kind === 'video'}>
                                <video src={item.url} controls class="h-36 w-full bg-card" />
                              </Show>
                              <Show when={item.kind === 'audio'}>
                                <audio src={item.url} controls class="w-full p-2" />
                              </Show>
                              <div class="flex flex-col gap-1 p-2 text-xs">
                                <div class="flex items-center gap-1.5">
                                  <Badge color="gray">{item.kind}</Badge>
                                  <Show when={item.width && item.height}>
                                    <span class="text-[11px] text-muted-foreground">
                                      {item.width}×{item.height}
                                    </span>
                                  </Show>
                                  <Show when={item.content_type}>
                                    <span class="text-[11px] text-muted-foreground">{item.content_type}</span>
                                  </Show>
                                </div>
                                <a
                                  href={item.url}
                                  target="_blank"
                                  rel="noreferrer noopener"
                                  class="truncate font-mono text-[11px] text-brand hover:underline"
                                  title={item.url}
                                >
                                  {item.url}
                                </a>
                              </div>
                            </div>
                          )}
                        </For>
                      </div>
                    </div>
                  </Show>
                  <Show when={record().prompt_breakdown}>
                    {(breakdown) => (
                      <div class="mt-6 border-t border-border pt-4">
                        <div class="mb-2 flex flex-wrap items-baseline justify-between gap-2">
                          <span class="text-xs font-medium tracking-wide text-muted-foreground uppercase">
                            Prompt breakdown (estimated tokens)
                          </span>
                          <span class="text-[11px] text-muted-foreground">
                            serialized JSON chars / 4 — estimates, not upstream tokenizer counts (D140)
                          </span>
                        </div>
                        <div class="grid grid-cols-2 gap-x-8 gap-y-2 sm:grid-cols-4">
                          <Field label="Router prompt">
                            <span class="tabular-nums">{breakdown().router_prompt}</span>
                          </Field>
                          <Field label="Merged tools">
                            <span class="tabular-nums">{breakdown().merged_tools}</span>
                          </Field>
                          <Field label="Client payload">
                            <span class="tabular-nums">{breakdown().client}</span>
                          </Field>
                          <Field label="Total estimate">
                            <span class="tabular-nums">
                              {breakdown().router_prompt + breakdown().merged_tools + breakdown().client}
                            </span>
                          </Field>
                        </div>
                      </div>
                    )}
                  </Show>
                </CardContent>
              </Card>

              <div class="mb-3 flex flex-wrap items-center justify-between gap-2">
                <h2 class="text-base font-semibold">Attempts</h2>
                <span class="text-xs text-muted-foreground">
                  {attempts().length} rows · ordered by attempt_index
                </span>
              </div>
              <Show
                when={attempts().length > 0}
                fallback={
                  <EmptyState
                    icon="ph:clock-counter-clockwise"
                    title="No attempts recorded"
                    description="This request has no request_attempts rows (for example a record written without a provider call)."
                  />
                }
              >
                <DataTable columns={columns} data={attempts()} rowKey={(attempt) => attempt.id} />
              </Show>
            </>
          );
        }}
      </Show>
    </div>
  );
}
