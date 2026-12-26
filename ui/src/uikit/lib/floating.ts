import {
  autoUpdate,
  computePosition,
  flip,
  offset,
  shift,
  type Middleware,
  type Placement,
  type ReferenceElement,
} from '@floating-ui/dom';

/** Framework-free floating positioning helper (replaces @floating-ui/vue useFloating). */
export function useFloatingHelper(options: {
  placement: Placement;
  offsetPx?: number;
  onPosition: (coords: { x: number; y: number; placement: Placement }) => void;
}) {
  let cleanup: (() => void) | null = null;
  let currentRef: ReferenceElement | null = null;
  let currentFloating: HTMLElement | null = null;

  const middleware: Middleware[] = [
    offset(options.offsetPx ?? 8),
    flip({ fallbackPlacements: ['top', 'bottom'] }),
    shift({ padding: 8 }),
  ];

  const update = async () => {
    if (!currentRef || !currentFloating) return;
    const coords = await computePosition(currentRef, currentFloating, {
      placement: options.placement,
      strategy: 'fixed',
      middleware,
    });
    options.onPosition({ x: coords.x, y: coords.y, placement: coords.placement });
  };

  const start = (reference: ReferenceElement, floating: HTMLElement) => {
    stop();
    currentRef = reference;
    currentFloating = floating;
    cleanup = autoUpdate(reference, floating, () => void update());
  };

  const stop = () => {
    cleanup?.();
    cleanup = null;
    currentRef = null;
    currentFloating = null;
  };

  return { start, stop, update };
}
