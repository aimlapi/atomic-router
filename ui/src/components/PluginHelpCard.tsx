import { Show, type JSX } from 'solid-js';
import { Card, CardContent, CardHeader, CardTitle, Icon } from '../uikit';
import { DocsLink } from './DocsLink';
import type { PluginHelp } from '../lib/pluginHelp';

function HelpRow(props: { label: string; children: JSX.Element }) {
  return (
    <div>
      <div class="text-[11px] font-medium tracking-wide text-muted-foreground uppercase">{props.label}</div>
      <div class="mt-0.5 text-sm text-foreground">{props.children}</div>
    </div>
  );
}

/** Per-plugin help for the eight shipped plugins: purpose, price/free limits, key source, data flow (D210). */
export function PluginHelpCard(props: { help: PluginHelp }) {
  return (
    <Card class="mb-6">
      <CardHeader>
        <div class="flex items-center gap-2">
          <Icon name="ph:info" class="size-4 text-brand" />
          <CardTitle>{props.help.name} — what it does, what it costs, where the key comes from</CardTitle>
        </div>
      </CardHeader>
      <CardContent>
        <div class="grid grid-cols-1 gap-4 lg:grid-cols-2">
          <div class="flex flex-col gap-3">
            <HelpRow label="What it does">{props.help.purpose}</HelpRow>
            <HelpRow label="Price / free limits">{props.help.price}</HelpRow>
            <HelpRow label="What leaves the machine">{props.help.data}</HelpRow>
          </div>
          <div class="flex flex-col gap-3">
            <HelpRow label="Where to get the key">
              <Show when={props.help.keyUrl} fallback={<span>{props.help.keyHelp}</span>}>
                <a
                  href={props.help.keyUrl}
                  target="_blank"
                  rel="noreferrer noopener"
                  class="inline-flex items-center gap-1 font-medium text-brand hover:underline"
                >
                  {props.help.keyHelp}
                  <Icon name="ph:arrow-square-out" class="size-3.5" />
                </a>
              </Show>
            </HelpRow>
            <HelpRow label="How to set the key">
              In the Settings tab on this page, click Edit on <code class="text-foreground">api_key</code>, paste
              the key and save. Secrets are masked in the API unless “Reveal secrets” is on; saving a required key
              on a dynamic plugin starts its catalog sync automatically.{' '}
              <DocsLink to="settingsKeys">Settings &amp; keys →</DocsLink>
            </HelpRow>
          </div>
        </div>
      </CardContent>
    </Card>
  );
}
