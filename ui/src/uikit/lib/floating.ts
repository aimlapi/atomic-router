import {
  autoUpdate,
  computePosition,
  flip,
  hide,
  offset,
  shift,
  size,
  type Middleware,
  type Placement,
  type ReferenceElement,
} from '@floating-ui/dom';

export interface FloatingPosition {
  x: number;
  y: number;
  placement: Placement;
  /** Viewport space left on the chosen side (only when `maxHeight` is on). */
  availableHeight?: number;
  /** True when the floating element is fully clipped out of the viewport (`hideWhenDetached`). */
  escaped?: boolean;
}

export interface FloatingHelperOptions {
  placement: Placement;
  /** Preferred order of fallback sides when the chosen side overflows (flip). */
  fallbackPlacements?: Placement[];
  offsetPx?: number;
  /** Add the `size` middleware, report the available height and cap the panel. */
  maxHeight?: boolean;
  /** Add the `hide` middleware; reports `escaped` when both the reference and floating are hidden. */
  hideWhenDetached?: boolean;
  /** Viewport padding for shift/flip/size (default 8). */
  padding?: number;
  onPosition: (coords: FloatingPosition) => void;
}

/** Framework-free floating positioning helper (replaces @floating-ui/vue useFloating).
 * Always `strategy: 'fixed'`: callers portal the floating element to `document.body` so no
 * overflow/transform ancestor can clip it. Middleware order follows Floating UI docs:
 * offset → flip → shift → size → hide. `autoUpdate` runs only between `start` and `stop`. */
export function useFloatingHelper(options: FloatingHelperOptions) {
  let cleanup: (() => void) | null = null;
  let currentRef: ReferenceElement | null = null;
  let currentFloating: HTMLElement | null = null;

  const padding = options.padding ?? 8;
  const middleware: Middleware[] = [
    offset(options.offsetPx ?? 8),
    flip({ fallbackPlacements: options.fallbackPlacements ?? ['top', 'bottom'], padding }),
    shift({ padding }),
  ];
  if (options.maxHeight) middleware.push(size({ padding }));
  if (options.hideWhenDetached) middleware.push(hide({ strategy: 'referenceHidden' }));

  const update = async () => {
    if (!currentRef || !currentFloating) return;
    const coords = await computePosition(currentRef, currentFloating, {
      placement: options.placement,
      strategy: 'fixed',
      middleware,
    });
    const availableHeight = coords.middlewareData.size?.availableHeight;
    const hidden = coords.middlewareData.hide;
    options.onPosition({
      x: coords.x,
      y: coords.y,
      placement: coords.placement,
      availableHeight: typeof availableHeight === 'number' ? availableHeight : undefined,
      escaped: Boolean(hidden?.referenceHidden || hidden?.escaped),
    });
  };

  const start = (reference: ReferenceElement, floating: HTMLElement) => {
    stop();
    currentRef = reference;
    currentFloating = floating;
    cleanup = autoUpdate(reference, floating, () => void update(), {
      // jsdom has no ResizeObserver; guard so autoUpdate still works there.
      elementResize: typeof ResizeObserver !== 'undefined',
    });
  };

  const stop = () => {
    cleanup?.();
    cleanup = null;
    currentRef = null;
    currentFloating = null;
  };

  return { start, stop, update };
}
