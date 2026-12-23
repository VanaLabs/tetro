/** Space between the selection and its toolbar, and between the toolbar and the pane's edges. */
export const TOOLBAR_GAP = 8;
const PANE_EDGE = 6;

type Box = { top: number; bottom: number; left: number; right: number };

/**
 * Where the summary's selection toolbar goes, in viewport pixels: above the selection when it fits inside
 * the visible pane, otherwise below; if neither fits, on the roomier side. Inside the pane while the
 * selection is in view.
 */
export function placeToolbar(reference: Pick<Box, 'top' | 'bottom' | 'left'>, toolbar: { width: number; height: number }, pane: Box) {
  // Selection scrolled out of view: let the toolbar go with it instead of pinning it over other text.
  if (reference.bottom < pane.top || reference.top > pane.bottom) {
    return { top: reference.top - TOOLBAR_GAP - toolbar.height, left: reference.left, side: 'top' as const };
  }
  const roomAbove = reference.top - pane.top, roomBelow = pane.bottom - reference.bottom;
  const need = toolbar.height + TOOLBAR_GAP + PANE_EDGE;
  const above = roomAbove >= need || (roomBelow < need && roomAbove > roomBelow);
  const clamp = (value: number, min: number, max: number) => Math.max(min, Math.min(value, max));
  const top = clamp(above ? reference.top - TOOLBAR_GAP - toolbar.height : reference.bottom + TOOLBAR_GAP, pane.top + PANE_EDGE, pane.bottom - PANE_EDGE - toolbar.height);
  const left = clamp(reference.left, pane.left + PANE_EDGE, pane.right - PANE_EDGE - toolbar.width);
  return { top, left, side: above ? 'top' as const : 'bottom' as const };
}
