import { For, Show, createEffect, createSignal } from 'solid-js';
import { ApiError, errorMessage } from '../lib/api';
import type { Price, PriceRule } from '../lib/types';
import { Button } from './ui/Button';
import { Dialog } from './ui/Dialog';
import { Icon } from './ui/Icon';
import { Input } from './ui/Input';
import { Label } from './ui/Label';
import { Select } from './ui/Select';

const MEASURES = ['input_tokens', 'output_tokens', 'cached_input_tokens', 'requests', 'seconds', 'images', 'calls'];

function blankRule(): PriceRule {
  return { measure: 'input_tokens', rate: 0, per: 1000000 };
}

function defaultPer(measure: string) {
  return measure.endsWith('_tokens') ? 1000000 : 1;
}

export function PriceEditorDialog(props: {
  open: boolean;
  title: string;
  subtitle?: string;
  initial: Price | null;
  pluginPrice?: Price | null;
  onClose: () => void;
  onSave: (price: Price) => Promise<void>;
}) {
  const [rules, setRules] = createSignal<PriceRule[]>([]);
  const [error, setError] = createSignal<string | null>(null);
  const [saving, setSaving] = createSignal(false);

  createEffect(() => {
    if (props.open) {
      const source = props.initial?.rules ?? [];
      setRules(source.map((rule) => ({ ...rule })));
      setError(null);
      setSaving(false);
    }
  });

  const update = (index: number, patch: Partial<PriceRule>) => {
    setRules((current) => current.map((rule, i) => (i === index ? { ...rule, ...patch } : rule)));
  };

  const save = async () => {
    setError(null);
    const cleaned = rules().map((rule) => ({
      measure: rule.measure.trim(),
      rate: Number(rule.rate),
      per: Number(rule.per),
    }));
    for (const [index, rule] of cleaned.entries()) {
      if (!rule.measure) return setError(`Rule ${index + 1}: measure must not be empty`);
      if (!Number.isFinite(rule.rate) || rule.rate < 0) return setError(`Rule ${index + 1}: rate must be >= 0`);
      if (!Number.isFinite(rule.per) || rule.per <= 0) return setError(`Rule ${index + 1}: per must be > 0`);
    }
    setSaving(true);
    try {
      await props.onSave({ currency: 'USD', rules: cleaned });
    } catch (err) {
      const details = err instanceof ApiError && err.details ? ` (${JSON.stringify(err.details)})` : '';
      setError(`${errorMessage(err)}${details}`);
    } finally {
      setSaving(false);
    }
  };

  return (
    <Dialog
      open={props.open}
      onClose={props.onClose}
      title={props.title}
      description={props.subtitle}
      class="max-w-2xl"
      footer={
        <>
          <Show when={props.pluginPrice}>
            {(price) => (
              <Button
                variant="ghost"
                size="md"
                class="mr-auto"
                onClick={() => setRules(price().rules.map((rule) => ({ ...rule })))}
              >
                Copy plugin price
              </Button>
            )}
          </Show>
          <Button variant="outline" size="md" onClick={() => props.onClose()} disabled={saving()}>
            Cancel
          </Button>
          <Button size="md" loading={saving()} onClick={save}>
            Save price
          </Button>
        </>
      }
    >
      <div class="flex flex-col gap-3">
        <Show when={props.pluginPrice}>
          {(price) => (
            <div class="rounded-lg border border-border bg-muted/40 px-3 py-2 text-xs text-muted-foreground">
              Plugin price: <span class="font-medium text-foreground">{price().rules.length === 0 ? 'free' : price().rules.map((r) => `${r.rate} USD / ${r.per} ${r.measure}`).join(' · ')}</span>
            </div>
          )}
        </Show>
        <div class="text-xs font-semibold tracking-wide text-muted-foreground uppercase">Rules (USD)</div>
        <Show
          when={rules().length > 0}
          fallback={
            <div class="rounded-lg border border-dashed border-border px-3 py-4 text-center text-sm text-muted-foreground">
              No rules — a price without rules is free for every measure.
            </div>
          }
        >
          <div class="flex flex-col gap-2">
            <For each={rules()}>
              {(rule, index) => (
                <div class="flex items-center gap-2">
                  <div class="min-w-0 flex-1">
                    <Select
                      value={rule.measure}
                      onChange={(event) => {
                        const measure = event.currentTarget.value;
                        const previous = rule.measure;
                        update(index(), {
                          measure,
                          per: rule.per === defaultPer(previous) ? defaultPer(measure) : rule.per,
                        });
                      }}
                    >
                      <For each={[...new Set([...MEASURES, rule.measure])]}>
                        {(measure) => <option value={measure}>{measure}</option>}
                      </For>
                    </Select>
                  </div>
                  <Input
                    type="number"
                    step="any"
                    min="0"
                    class="w-28"
                    size="sm"
                    aria-label="Rate"
                    value={rule.rate}
                    onInput={(event) => update(index(), { rate: event.currentTarget.valueAsNumber })}
                  />
                  <span class="text-xs text-muted-foreground">USD per</span>
                  <Input
                    type="number"
                    step="any"
                    min="0"
                    class="w-28"
                    size="sm"
                    aria-label="Per"
                    value={rule.per}
                    onInput={(event) => update(index(), { per: event.currentTarget.valueAsNumber })}
                  />
                  <button
                    type="button"
                    class="flex size-9 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-accent hover:text-destructive"
                    aria-label="Remove rule"
                    onClick={() => setRules((current) => current.filter((_, i) => i !== index()))}
                  >
                    <Icon name="trash" class="size-4" />
                  </button>
                </div>
              )}
            </For>
          </div>
        </Show>
        <div>
          <Button variant="outline" size="sm" onClick={() => setRules((current) => [...current, blankRule()])}>
            <Icon name="plus" />
            Add rule
          </Button>
        </div>
        <Show when={error()}>
          <div class="rounded-lg border border-destructive/40 bg-destructive/5 px-3 py-2 text-sm text-destructive">
            {error()}
          </div>
        </Show>
        <div class="flex flex-col gap-1 pt-1">
          <Label class="text-xs text-muted-foreground">Measures</Label>
          <p class="text-xs text-muted-foreground">
            Common: <code>input_tokens</code>, <code>output_tokens</code>, <code>cached_input_tokens</code> (per 1M),{' '}
            <code>requests</code>, <code>call(s)</code>, <code>images</code>, <code>seconds</code>. A measure without a
            rule costs 0.
          </p>
        </div>
      </div>
    </Dialog>
  );
}
