import { expect, test } from 'bun:test';
import { TOOLBAR_GAP, placeToolbar } from '../../src/lib/toolbar-placement';

const pane = { top: 100, bottom: 700, left: 400, right: 1000 };
const toolbar = { width: 420, height: 70 };
const line = (top: number, left = 450) => ({ top, bottom: top + 20, left });

test('goes above the selection when there is room', () => {
  const spot = placeToolbar(line(400), toolbar, pane);
  expect(spot.side).toBe('top');
  expect(spot.top).toBe(400 - TOOLBAR_GAP - 70);
});

test('first and second lines: goes below instead of under the header', () => {
  for (const top of [104, 125, 150]) {
    const spot = placeToolbar(line(top), toolbar, pane);
    expect(spot.side).toBe('bottom');
    expect(spot.top).toBe(top + 20 + TOOLBAR_GAP);
    expect(spot.top).toBeGreaterThanOrEqual(pane.top);
  }
});

test('never covers the selection when either side fits', () => {
  for (let top = pane.top; top <= pane.bottom - 20; top += 7) {
    const spot = placeToolbar(line(top), toolbar, pane);
    const overlaps = spot.top < top + 20 && spot.top + toolbar.height > top;
    expect(overlaps).toBe(false);
  }
});

test('stays inside the pane, even in a pane too short for either side', () => {
  const short = { top: 100, bottom: 200, left: 400, right: 1000 };
  const spot = placeToolbar(line(140), toolbar, short);
  expect(spot.top).toBeGreaterThanOrEqual(short.top);
  expect(spot.top + toolbar.height).toBeLessThanOrEqual(short.bottom);
});

test('a selection near the right edge pulls the toolbar left to keep it whole', () => {
  const spot = placeToolbar(line(400, 950), toolbar, pane);
  expect(spot.left + toolbar.width).toBeLessThanOrEqual(pane.right);
  expect(spot.left).toBeGreaterThanOrEqual(pane.left);
});

test('when the selection scrolls out of view, the toolbar goes with it instead of sticking to the edge', () => {
  const gone = placeToolbar(line(40), toolbar, pane);
  expect(gone.top + toolbar.height).toBeLessThan(pane.top);
  const below = placeToolbar(line(760), toolbar, pane);
  expect(below.top).toBeGreaterThan(pane.bottom - toolbar.height);
});
