import { For, Show, createEffect, createSignal } from 'solid-js';
import type { Plugin } from '../lib/types';
import { Button } from './ui/Button';
import { Dialog } from './ui/Dialog';
import { Icon } from './ui/Icon';
import { ErrorState } from './ui/States';

/** Remove-plugin confirmation: lists installed dependents and offers force removal (D148). */
export function RemovePluginDialog(props: {
  open: boolean;
  plugin: Plugin | null;
  dependents: string[];
  busy: boolean;
  error: Error | null;
  onConfirm: (force: boolean) => void;
  onClose: () => void;
}) {
  const [force, setForce] = createSignal(false);
  createEffect(() => {
    if (!props.open) setForce(false);
  });
  const hasDependents = () => props.dependents.length > 0;
  return (
    <Dialog
      open={props.open}
      onClose={props.onClose}
      title="Remove plugin"
      description={`Remove ${props.plugin?.slug ?? ''}? Its models, tools, skills, settings and data dir go with it; aliases pointing at its models stay stored.`}
      noClose
      class="max-w-lg"
      footer={
        <>
          <Button variant="outline" size="md" onClick={() => props.onClose()} disabled={props.busy}>
            Cancel
          </Button>
          <Button
            variant="destructive"
            size="md"
            loading={props.busy}
            disabled={hasDependents() && !force()}
            onClick={() => props.onConfirm(force())}
          >
            {hasDependents() && force() ? 'Force remove' : 'Remove'}
          </Button>
        </>
      }
    >
      <div class="flex flex-col gap-3 text-sm">
        <Show when={hasDependents()}>
          <div class="rounded-xl border border-warning/40 bg-warning/10 px-4 py-3">
            <div class="flex items-start gap-2">
              <Icon name="alert" class="mt-0.5 size-4 text-warning" />
              <div class="min-w-0 flex-1">
                <div class="font-semibold text-foreground">Installed plugins depend on this one</div>
                <ul class="mt-1.5 flex flex-col gap-1">
                  <For each={props.dependents}>
                    {(id) => <li class="font-mono text-xs break-all text-muted-foreground">{id}</li>}
                  </For>
                </ul>
                <p class="mt-2 text-xs text-muted-foreground">
                  Force removal leaves them installed with this dependency missing; their calls answer{' '}
                  <code>502 dependency_unavailable</code> until it is reinstalled.
                </p>
                <label class="mt-2 flex cursor-pointer items-center gap-2 text-sm">
                  <input
                    type="checkbox"
                    class="size-4 accent-destructive"
                    checked={force()}
                    onChange={(event) => setForce(event.currentTarget.checked)}
                  />
                  Remove anyway (force = true)
                </label>
              </div>
            </div>
          </div>
        </Show>
        <div class="text-xs text-muted-foreground">This action cannot be undone.</div>
        <Show when={props.error}>
          {(error) => <ErrorState error={error()} />}
        </Show>
      </div>
    </Dialog>
  );
}
