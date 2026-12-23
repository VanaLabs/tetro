/** An inner editor menu owns the first Escape. Its trigger may already
 * have reverted to closed by the time Floating UI handles the same key. */
export function childOwnsDismiss(event: Event | undefined, root: HTMLElement | null) {
  if (!event || !root) return false;
  const target = event.target;
  if (target instanceof Element && target.closest('.tetro-block-types, .tetro-editor-popup, .tetro-editor-popover')) return true;
  if (event.type !== 'keydown' || (event as KeyboardEvent).key !== 'Escape') return false;
  return !!root.querySelector('.bn-formatting-toolbar [aria-expanded="true"], .bn-formatting-toolbar [data-state="open"], .bn-popover-content');
}
