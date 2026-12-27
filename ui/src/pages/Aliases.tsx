import { For, Show, createMemo, createResource, createSignal } from 'solid-js';
import { ConfirmDialog } from '../components/ConfirmDialog';
import { DocsLink } from '../components/DocsLink';
import { PageHeader } from '../components/PageHeader';
import { Button, DataTable, Dialog, EmptyState, ErrorState, Icon, Input, Label, Spinner, type Column } from '../uikit';
import { adminApi, errorMessage, errorText } from '../lib/api';
import { formatRelative, formatTimestamp } from '../lib/format';
import { toast } from '../lib/toast';
import type { Alias } from '../lib/types';

export function Aliases() {
  const [aliases, { refetch }] = createResource(async () => (await adminApi.aliases.list()).items);
  const [models, { refetch: refetchModels }] = createResource(async () => (await adminApi.models.list()).items);

  const [editorOpen, setEditorOpen] = createSignal(false);
  const [editing, setEditing] = createSignal<Alias | null>(null);
  const [aliasInput, setAliasInput] = createSignal('');
  const [targetInput, setTargetInput] = createSignal('');
  const [saving, setSaving] = createSignal(false);
  const [formError, setFormError] = createSignal<string | null>(null);
  const [removeTarget, setRemoveTarget] = createSignal<Alias | null>(null);
  const [removing, setRemoving] = createSignal(false);
  const [refreshing, setRefreshing] = createSignal(false);

  const canonicalNames = createMemo(() => {
    const set = new Set<string>();
    for (const model of models() ?? []) set.add(model.name);
    return [...set].sort();
  });

  const reload = async () => {
    await Promise.all([refetch(), refetchModels()]);
  };

  const refresh = async () => {
    setRefreshing(true);
    try {
      await reload();
    } finally {
      setRefreshing(false);
    }
  };

  const openCreate = () => {
    setEditing(null);
    setAliasInput('');
    setTargetInput('');
    setFormError(null);
    void refetchModels();
    setEditorOpen(true);
  };

  const openEdit = (alias: Alias) => {
    setEditing(alias);
    setAliasInput(alias.alias);
    setTargetInput(alias.target);
    setFormError(null);
    void refetchModels();
    setEditorOpen(true);
  };

  const save = async () => {
    const alias = aliasInput().trim();
    const target = targetInput().trim();
    if (!alias || !target) {
      setFormError('Both alias and target are required.');
      return;
    }
    setSaving(true);
    setFormError(null);
    try {
      await adminApi.aliases.set(alias, target);
      toast.success(`Alias ${alias} → ${target}`);
      setEditorOpen(false);
      await reload();
    } catch (err) {
      setFormError(errorMessage(err));
    } finally {
      setSaving(false);
    }
  };

  const remove = async () => {
    const alias = removeTarget();
    if (!alias) return;
    setRemoving(true);
    try {
      await adminApi.aliases.remove(alias.alias);
      toast.success(`Removed alias ${alias.alias}`);
      setRemoveTarget(null);
      await reload();
    } catch (err) {
      toast.error(errorText(err));
    } finally {
      setRemoving(false);
    }
  };

  const columns: Column<Alias>[] = [
    {
      name: 'alias',
      label: 'Alias',
      render: (alias) => <span class="font-mono text-xs font-medium">{alias.alias}</span>,
    },
    {
      name: 'target',
      label: 'Target (canonical model)',
      render: (alias) => (
        <span class="inline-flex items-center gap-1.5 font-mono text-xs">
          <Icon name="ph:arrow-right" class="size-3.5 text-muted-foreground" />
          {alias.target}
        </span>
      ),
    },
    {
      name: 'updated_at',
      label: 'Updated',
      render: (alias) => (
        <span class="text-xs text-muted-foreground" title={formatTimestamp(alias.updated_at)}>
          {formatRelative(alias.updated_at)}
        </span>
      ),
    },
  ];

  return (
    <div>
      <PageHeader
        title="Aliases"
        description={
          <>
            Single-step renames applied before catalog lookup and fallback planning.{' '}
            <DocsLink to="aliases">Aliases &amp; failover →</DocsLink>
          </>
        }
        actions={
          <>
            <Button variant="outline" size="sm" loading={refreshing()} onClick={refresh}>
              <Icon name="ph:arrow-clockwise" />
              Refresh
            </Button>
            <Button size="sm" onClick={openCreate}>
              <Icon name="ph:plus" />
              New alias
            </Button>
          </>
        }
      />

      <div class="mb-4 flex items-start gap-2.5 rounded-lg border border-border bg-muted/30 px-3 py-2.5 text-xs text-muted-foreground">
        <Icon name="ph:info" class="mt-0.5 size-4 shrink-0" />
        <div class="space-y-1">
          <p>
            <span class="font-medium text-foreground">Routing:</span> requests resolve the alias once before the
            fallback chain is planned, so a request for either the alias or the target uses the target's chain.
          </p>
          <p>
            <span class="font-medium text-foreground">Shadowing a real model:</span> if the alias equals an existing
            model name, that model's rows are renamed to the target immediately. Both providers' rows then join one
            price-sorted fallback chain — the alias wins for requests, and a failure before the first response event
            fails over to the next provider.
          </p>
          <p>
            <span class="font-medium text-foreground">New name:</span> a name no model declares simply routes to the
            target's chain. The target must be an existing canonical model name and not another alias; removing an
            alias restores shadowed names immediately.
          </p>
        </div>
      </div>

      <Show when={aliases.error}>
        <ErrorState error={aliases.error} onRetry={() => void reload()} class="mb-4" />
      </Show>
      <Show when={aliases.loading && !aliases()}>
        <Spinner class="size-6 text-muted-foreground" text="Loading aliases…" />
      </Show>

      <Show when={aliases()}>
        {(list) => (
          <Show
            when={list().length > 0}
            fallback={
              <EmptyState
                icon="ph:link"
                title="No aliases"
                description="Create a single-step alias so clients can ask for a friendly model name instead of the canonical one."
                action={
                  <Button onClick={openCreate}>
                    <Icon name="ph:plus" />
                    New alias
                  </Button>
                }
              />
            }
          >
            <DataTable
              columns={columns}
              data={list()}
              rowKey={(alias) => alias.alias}
              actions={(alias) => (
                <>
                  <Button variant="outline" size="xs" onClick={() => openEdit(alias)}>
                    <Icon name="ph:pencil-simple" />
                    Edit
                  </Button>
                  <Button variant="danger" size="xs" onClick={() => setRemoveTarget(alias)}>
                    <Icon name="ph:trash" />
                    Delete
                  </Button>
                </>
              )}
            />
          </Show>
        )}
      </Show>

      <Dialog
        open={editorOpen()}
        onClose={() => setEditorOpen(false)}
        title={editing() ? 'Edit alias' : 'New alias'}
        description={
          editing()
            ? 'Change the canonical target. Routing and chain membership update immediately.'
            : 'Choose a client-facing name and an existing canonical model target. Saving takes effect immediately; shadowing a real model folds its provider rows into the target fallback chain.'
        }
        footer={
          <>
            <Button variant="outline" size="md" onClick={() => setEditorOpen(false)} disabled={saving()}>
              Cancel
            </Button>
            <Button size="md" loading={saving()} onClick={() => void save()}>
              Save alias
            </Button>
          </>
        }
      >
        <div class="flex flex-col gap-4">
          <div class="flex flex-col gap-1.5">
            <Label for="alias-name">Alias</Label>
            <Input
              id="alias-name"
              class="font-mono"
              placeholder="e.g. fast"
              value={aliasInput()}
              disabled={editing() !== null}
              onInput={(event) => setAliasInput(event.currentTarget.value)}
              onKeyDown={(event) => {
                if (event.key === 'Enter') void save();
              }}
            />
            <p class="text-xs text-muted-foreground">
              The name clients send as <code>model</code>. Renaming an existing alias creates a new one.
            </p>
          </div>
          <div class="flex flex-col gap-1.5">
            <Label for="alias-target">Target</Label>
            <Input
              id="alias-target"
              class="font-mono"
              list="canonical-models"
              placeholder="canonical model name"
              value={targetInput()}
              onInput={(event) => setTargetInput(event.currentTarget.value)}
              onKeyDown={(event) => {
                if (event.key === 'Enter') void save();
              }}
            />
            <datalist id="canonical-models">
              <For each={canonicalNames()}>{(name) => <option value={name} />}</For>
            </datalist>
            <p class="text-xs text-muted-foreground">
              Must be an existing canonical model name (not another alias). {canonicalNames().length} canonical names
              in the catalog.
            </p>
            <Show when={models.error}>
              <p class="text-xs text-destructive">Could not load canonical models: {errorMessage(models.error)}</p>
            </Show>
          </div>
          <Show when={formError()}>
            <div class="rounded-lg border border-destructive/40 bg-destructive/5 px-3 py-2 text-sm text-destructive">
              {formError()}
            </div>
          </Show>
        </div>
      </Dialog>

      <ConfirmDialog
        open={removeTarget() !== null}
        title="Delete alias"
        message={`Delete alias ${removeTarget()?.alias ?? ''} → ${removeTarget()?.target ?? ''}? Requests using it will resolve the canonical name directly again.`}
        confirmLabel="Delete"
        destructive
        busy={removing()}
        onConfirm={() => void remove()}
        onClose={() => setRemoveTarget(null)}
      />
    </div>
  );
}
