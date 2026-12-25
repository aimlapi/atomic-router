import { focusRing } from './ui/button-variants';
import { Show, createEffect, createSignal } from 'solid-js';
import { ApiError, errorMessage } from '../lib/api';
import { cn } from '../lib/cn';
import type { Setting } from '../lib/types';
import { Badge } from './ui/Badge';
import { Button } from './ui/Button';
import { Dialog } from './ui/Dialog';
import { Icon } from './ui/Icon';
import { Input } from './ui/Input';
import { Label } from './ui/Label';
import { Switch } from './ui/Switch';

const SECRET_MASK = '••••';

export function SettingEditorDialog(props: {
  open: boolean;
  setting: Setting | null;
  onClose: () => void;
  onSave: (value: string | null) => Promise<Setting>;
  onSaved: (setting: Setting) => void;
}) {
  const [text, setText] = createSignal('');
  const [boolValue, setBoolValue] = createSignal(false);
  const [reveal, setReveal] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  const [saving, setSaving] = createSignal(false);

  const setting = () => props.setting;
  const isMasked = () => setting()?.kind === 'secret' && setting()?.value === SECRET_MASK;

  createEffect(() => {
    if (props.open) {
      const current = props.setting;
      setError(null);
      setSaving(false);
      setReveal(false);
      if (!current) return;
      if (current.kind === 'bool') {
        setBoolValue(current.value ? current.value === 'true' : current.default === 'true');
        setText('');
      } else {
        setText(current.value !== null && current.value !== SECRET_MASK ? current.value : '');
        setBoolValue(false);
      }
    }
  });

  const save = async (next: string | null) => {
    setError(null);
    setSaving(true);
    try {
      const updated = await props.onSave(next);
      props.onSaved(updated);
      props.onClose();
    } catch (err) {
      const details = err instanceof ApiError && err.details ? ` (${JSON.stringify(err.details)})` : '';
      setError(`${errorMessage(err)}${details}`);
    } finally {
      setSaving(false);
    }
  };

  const submit = () => {
    const current = setting();
    if (!current) return;
    if (current.kind === 'bool') {
      void save(boolValue() ? 'true' : 'false');
      return;
    }
    if (isMasked() && text() === '') {
      // Keep the stored secret untouched when the operator did not type a replacement.
      props.onClose();
      return;
    }
    void save(text());
  };

  const inputType = () => {
    switch (setting()?.kind) {
      case 'secret':
        return reveal() ? 'text' : 'password';
      case 'number':
        return 'number';
      case 'url':
        return 'url';
      default:
        return 'text';
    }
  };

  return (
    <Dialog
      open={props.open}
      onClose={props.onClose}
      title={
        <span class="flex items-center gap-2">
          <span class="font-mono text-lg">{setting()?.name ?? 'Setting'}</span>
          <Show when={setting()}>
            {(current) => (
              <Badge color={current().kind === 'secret' ? 'amber' : 'gray'}>{current().kind}</Badge>
            )}
          </Show>
        </span>
      }
      description={setting()?.description ?? undefined}
      footer={
        <>
          <Button
            variant="ghost"
            size="md"
            class="mr-auto text-muted-foreground"
            disabled={saving() || setting()?.value === null}
            onClick={() => void save(null)}
          >
            Clear value
          </Button>
          <Button variant="outline" size="md" onClick={() => props.onClose()} disabled={saving()}>
            Cancel
          </Button>
          <Button size="md" loading={saving()} onClick={submit}>
            Save
          </Button>
        </>
      }
    >
      <div class="flex flex-col gap-4">
        <Show when={setting()}>
          {(current) => (
            <div class="grid grid-cols-1 gap-2 rounded-lg border border-border bg-muted/30 p-3 text-xs sm:grid-cols-2">
              <div>
                <span class="text-muted-foreground">Plugin: </span>
                <span class="font-medium">{current().plugin_id}</span>
              </div>
              <div>
                <span class="text-muted-foreground">Required: </span>
                <span class="font-medium">{current().required ? 'yes' : 'no'}</span>
              </div>
              <div class="sm:col-span-2">
                <span class="text-muted-foreground">Default: </span>
                <span class="font-mono">{current().default ?? '—'}</span>
              </div>
              <div class="sm:col-span-2">
                <span class="text-muted-foreground">Operator value: </span>
                <span class="font-mono">{current().value === null ? 'unset (using default)' : current().value}</span>
              </div>
            </div>
          )}
        </Show>

        <Show when={setting()?.kind === 'bool'} fallback={
          <div class="flex flex-col gap-1.5">
            <Label for="setting-value">
              {isMasked() ? 'New secret value' : 'Value'}
            </Label>
            <div class="relative">
              <Input
                id="setting-value"
                type={inputType()}
                value={text()}
                placeholder={
                  isMasked()
                    ? '•••• (keep or type a new secret)'
                    : setting()?.default
                      ? `Default: ${setting()!.default}`
                      : 'Unset — leave empty for default'
                }
                class={setting()?.kind === 'secret' ? 'pr-10 font-mono' : 'font-mono'}
                onInput={(event) => setText(event.currentTarget.value)}
                onKeyDown={(event) => {
                  if (event.key === 'Enter') submit();
                }}
              />
              <Show when={setting()?.kind === 'secret'}>
                <button
                  type="button"
                  class={cn('absolute top-1/2 right-2 -translate-y-1/2 rounded-md p-1 text-muted-foreground hover:bg-accent hover:text-foreground', focusRing)}
                  aria-label={reveal() ? 'Hide secret' : 'Show secret'}
                  onClick={() => setReveal((value) => !value)}
                >
                  <Icon name={reveal() ? 'eye-off' : 'eye'} class="size-4" />
                </button>
              </Show>
            </div>
            <p class="text-xs text-muted-foreground">
              {{
                string: 'Any text.',
                secret: 'Stored as-is; masked in the list unless “Reveal secrets” is on.',
                number: 'A finite number, e.g. 30 or 0.5.',
                url: 'An absolute URL with a scheme, e.g. https://api.example.com.',
                bool: '',
              }[setting()?.kind ?? 'string']}
            </p>
            <Show when={isMasked()}>
              <p class="text-xs text-muted-foreground">
                A secret is already set. Leave the field empty to keep it, or type a value to replace it.
              </p>
            </Show>
          </div>
        }>
          <div class="flex items-center justify-between gap-4 rounded-lg border border-border p-3">
            <div>
              <div class="text-sm font-medium">Value</div>
              <div class="text-xs text-muted-foreground">
                Default: <span class="font-mono">{setting()?.default ?? '—'}</span>
              </div>
            </div>
            <div class="flex items-center gap-2">
              <span class="text-sm text-muted-foreground">{boolValue() ? 'true' : 'false'}</span>
              <Switch checked={boolValue()} onChange={setBoolValue} label="Boolean value" />
            </div>
          </div>
        </Show>

        <Show when={error()}>
          <div class="rounded-lg border border-destructive/40 bg-destructive/5 px-3 py-2 text-sm text-destructive">
            {error()}
          </div>
        </Show>
      </div>
    </Dialog>
  );
}
