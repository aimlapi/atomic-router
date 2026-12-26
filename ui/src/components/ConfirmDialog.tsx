import { Show } from 'solid-js';
import { Button, Modal } from '../uikit';

/** Confirm composition: kit Modal + Button. */
export function ConfirmDialog(props: {
  open: boolean;
  title: string;
  message: string;
  confirmLabel?: string;
  destructive?: boolean;
  busy?: boolean;
  onConfirm: () => void;
  onClose: () => void;
}) {
  return (
    <Modal
      open={props.open}
      onClose={props.onClose}
      title={props.title}
      description={props.message}
      noClose
      class="max-w-md"
      footer={
        <>
          <Button variant="outline" size="md" onClick={() => props.onClose()} disabled={props.busy}>
            Cancel
          </Button>
          <Button
            variant={props.destructive ? 'destructive' : 'default'}
            size="md"
            loading={props.busy}
            onClick={() => props.onConfirm()}
          >
            {props.confirmLabel ?? 'Confirm'}
          </Button>
        </>
      }
    >
      <Show when={props.destructive}>
        <div class="text-sm text-muted-foreground">This action cannot be undone.</div>
      </Show>
    </Modal>
  );
}
