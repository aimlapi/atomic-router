import { DialogShell, type DialogShellProps } from './Dialog';

export type ModalProps = Omit<DialogShellProps, 'variant'>;

/** Port of aimlapi-front kit/modals/Modal.vue (bg-card border shadow-lg z-[10000]). */
export function Modal(props: ModalProps) {
  return <DialogShell {...props} variant="modal" />;
}
