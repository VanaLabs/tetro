"use client";

import { Children, createContext, forwardRef, isValidElement, useContext, useRef, type ComponentProps, type ReactNode, type RefObject } from 'react';
import * as TooltipPrimitive from '@radix-ui/react-tooltip';

/**
 * Tooltips for the summary editor's selection toolbar. BlockNote's own appear instantly, always above
 * the button, and catch the pointer, so in a two-row toolbar a bottom-row hint covered the top row
 * and swallowed the next click. These wait like the rest of Tetro's hints, never take the pointer,
 * sit outside the toolbar (above it for the top row, below it for the bottom row) and skip
 * buttons whose label is already visible.
 */
const TriggerContext = createContext<RefObject<HTMLElement> | null>(null);

/** Which side of the toolbar a hint goes on, so it never covers another of its buttons. */
export function hintSide(trigger: { top: number; bottom: number }, toolbar: { top: number; bottom: number }): 'top' | 'bottom' {
  const middle = (toolbar.top + toolbar.bottom) / 2;
  return (trigger.top + trigger.bottom) / 2 > middle + 1 ? 'bottom' : 'top';
}

/** True when a hint has something to say (BlockNote passes empty spans for unlabeled hints). */
export function hasText(node: ReactNode): boolean {
  return Children.toArray(node).some(child =>
    typeof child === 'string' ? child.trim() !== ''
      : typeof child === 'number' ? true
        : isValidElement(child) && hasText((child.props as { children?: ReactNode }).children));
}

const Provider = (props: ComponentProps<typeof TooltipPrimitive.Provider>) =>
  <TooltipPrimitive.Provider {...props} delayDuration={420} disableHoverableContent />;

function Root(props: ComponentProps<typeof TooltipPrimitive.Root>) {
  const trigger = useRef<HTMLElement>(null);
  return <TriggerContext.Provider value={trigger}><TooltipPrimitive.Root {...props} disableHoverableContent /></TriggerContext.Provider>;
}

const Trigger = forwardRef<HTMLButtonElement, ComponentProps<typeof TooltipPrimitive.Trigger>>((props, ref) => {
  const own = useContext(TriggerContext);
  return <TooltipPrimitive.Trigger {...props} ref={node => {
    if (own) (own as { current: HTMLElement | null }).current = node;
    if (typeof ref === 'function') ref(node); else if (ref) ref.current = node;
  }} />;
});
Trigger.displayName = 'TetroEditorTooltipTrigger';

const Content = forwardRef<HTMLDivElement, ComponentProps<typeof TooltipPrimitive.Content>>(({ className, children, side, ...props }, ref) => {
  const trigger = useContext(TriggerContext)?.current;
  if (!hasText(children)) return null;
  const toolbar = trigger?.closest('.bn-toolbar');
  const chosen = side ?? (trigger && toolbar ? hintSide(trigger.getBoundingClientRect(), toolbar.getBoundingClientRect()) : 'top');
  return <TooltipPrimitive.Portal>
    <TooltipPrimitive.Content {...props} ref={ref} side={chosen} sideOffset={6} collisionPadding={8} className={`tetro-editor-tooltip ${className ?? ''}`}>
      {children}
    </TooltipPrimitive.Content>
  </TooltipPrimitive.Portal>;
});
Content.displayName = 'TetroEditorTooltipContent';

export const tetroEditorTooltip = {
  Tooltip: Root,
  TooltipContent: Content,
  TooltipProvider: Provider,
  TooltipTrigger: Trigger,
};
