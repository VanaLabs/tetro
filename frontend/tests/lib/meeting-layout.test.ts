import { expect, test } from 'bun:test';
import { DEFAULT_TRANSCRIPT_RATIO, DIVIDER, meetingLayout } from '../../src/lib/meeting-layout';

test('split depends on the reading surface after sidebar and gutter, not window width', () => {
  expect(meetingLayout(0, .36).canSplit).toBe(false);
  expect(meetingLayout(740 - 232 - 16, .36).canSplit).toBe(false);
  expect(meetingLayout(740 - 16, .36).canSplit).toBe(true);
  expect(meetingLayout(639 + DIVIDER, .5).canSplit).toBe(false);
  expect(meetingLayout(640 + DIVIDER, .5).canSplit).toBe(true);
});

test('neither pane sacrifices controls when resized to a saved extreme', () => {
  for (const width of [650, 675, 724, 854, 1030, 1320, 2000]) {
    for (const saved of [.28, .36, DEFAULT_TRANSCRIPT_RATIO, .65]) {
      const { ratio, space, min, max } = meetingLayout(width, saved);
      expect(space + DIVIDER).toBe(width);
      expect(ratio * space).toBeGreaterThanOrEqual(307.99);
      expect((1 - ratio) * space).toBeGreaterThanOrEqual(331.99);
      expect(ratio).toBeGreaterThanOrEqual(min);
      expect(ratio).toBeLessThanOrEqual(max);
    }
  }
  expect(meetingLayout(724, .36).ratio).toBeGreaterThan(.36);
  expect(meetingLayout(1200, .36).ratio).toBe(.36);
});
