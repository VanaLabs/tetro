import { expect, test } from 'bun:test';
import { childOwnsDismiss } from '../../src/lib/editor-dismiss';

class MenuTarget extends EventTarget {
  constructor(private menu: string) { super(); }
  closest(selector: string) { return selector.split(', ').includes(this.menu) ? this : null; }
}
Object.defineProperty(globalThis, 'Element', { value: MenuTarget, configurable: true });
const editor = (open: boolean) => ({ querySelector: () => open ? {} : null }) as unknown as HTMLElement;

test('closing a nested editor popup does not also close the selection toolbar', () => {
  for (const menu of ['.tetro-block-types', '.tetro-editor-popup', '.tetro-editor-popover']) {
    for (const type of ['keydown', 'pointerdown']) {
      const event = Object.assign(new Event(type), { key: 'Escape' });
      const target = new MenuTarget(menu);
      target.addEventListener(type, () => expect(childOwnsDismiss(event, editor(false))).toBe(true));
      target.dispatchEvent(event);
    }
  }
});

test('Escape belongs to the open child first, then the parent. Outside presses still dismiss', () => {
  const escape = Object.assign(new Event('keydown'), { key: 'Escape' });
  expect(childOwnsDismiss(escape, editor(true))).toBe(true);
  expect(childOwnsDismiss(escape, editor(false))).toBe(false);
  expect(childOwnsDismiss(new Event('pointerdown'), editor(true))).toBe(false);
  expect(childOwnsDismiss(undefined, editor(true))).toBe(false);
});
