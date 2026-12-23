import React, { useState } from 'react';
import { afterEach, expect, mock, test } from 'bun:test';
import { act, create, type ReactTestRenderer } from 'react-test-renderer';
import { MeetingDetailsSplitView, type MeetingDetailsTab } from '../../src/components/MeetingDetails/MeetingDetailsSplitView';

function transition(update: () => void) {
  let finish!: () => void;
  const finished = new Promise<void>(resolve => { finish = resolve; });
  return { update, finish, finished, ready: Promise.resolve(), skipTransition: mock(() => {}) };
}

let view: ReactTestRenderer;
const toggle = () => view.root.findByProps({ 'aria-label': 'Side by side' }).props.onClick();
const split = () => view.root.findByProps({ className: 'tetro-reading' }).props['data-split'];

function Meeting() {
  const [tab, setTab] = useState<MeetingDetailsTab>('transcript');
  return <MeetingDetailsSplitView activeTab={tab} onTabChange={setTab} transcript="Speech" summary="Notes" />;
}

// Each component fixture runs in its own Bun process.
async function render(reduced = false) {
  const motions: ReturnType<typeof transition>[] = [];
  const animate = mock(() => ({ cancel() {} }));
  const surface = { clientWidth: 950, dataset: {} as DOMStringMap, querySelector: () => ({ animate }) };
  Object.assign(globalThis, {
    IS_REACT_ACT_ENVIRONMENT: true,
    window: { matchMedia: () => ({ matches: reduced }) },
    document: {
      getElementById: () => null,
      startViewTransition(update: () => void) {
        const motion = transition(update);
        motions.push(motion);
        return motion;
      },
    },
    localStorage: { getItem: () => null, setItem() {} },
    ResizeObserver: class { observe() {} disconnect() {} },
    requestAnimationFrame: () => 1,
    cancelAnimationFrame() {},
  });
  await act(async () => { view = create(<Meeting />, { createNodeMock: () => surface }); });
  return { motions, animate, surface };
}

afterEach(async () => { await act(async () => view.unmount()); });

test('opening and closing use one transition each and never replay the tab reveal', async () => {
  const { motions, animate, surface } = await render();
  for (const next of [false, true, false]) {
    await act(async () => { toggle(); });
    const motion = motions.at(-1)!;
    await act(async () => { motion.update(); motion.finish(); });
    expect(split()).toBe(next);
    expect(surface.dataset.switching).toBeUndefined();
  }
  expect(motions).toHaveLength(3);
  expect(animate).not.toHaveBeenCalled();
  await act(async () => view.root.findByProps({ id: 'tetro-notes-tab' }).props.onClick());
  expect(animate).toHaveBeenCalledTimes(1);
});

test('double toggle before the first snapshot ignores the stale update and cleanup', async () => {
  const { motions, surface } = await render();
  await act(async () => { toggle(); toggle(); });
  expect(motions[0].skipTransition).toHaveBeenCalledTimes(1);
  await act(async () => { motions[0].update(); motions[0].finish(); });
  expect(split()).toBe(true);
  expect(surface.dataset.switching).toBeDefined();
  await act(async () => { motions[1].update(); motions[1].finish(); });
  expect(split()).toBe(true);
  expect(surface.dataset.switching).toBeUndefined();
});

test('reduced motion switches layouts and tabs immediately', async () => {
  const { motions, animate } = await render(true);
  await act(async () => { toggle(); });
  expect(split()).toBe(false);
  await act(async () => view.root.findByProps({ id: 'tetro-notes-tab' }).props.onClick());
  expect(view.root.findByProps({ id: 'tetro-notes' }).props.hidden).toBe(false);
  expect(motions).toHaveLength(0);
  expect(animate).not.toHaveBeenCalled();
});
