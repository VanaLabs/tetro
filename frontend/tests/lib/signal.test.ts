import { expect, test } from 'bun:test';
import { cycleMs, ribbon, signalLevel, signalRows } from '../../src/lib/signal';

test('muted sources never drive the listening animation', () => {
  for (const microphone_muted of [true, false]) for (const system_muted of [true, false]) {
    expect(signalLevel(.8, .4, { microphone_muted, system_muted }))
      .toBe(microphone_muted ? (system_muted ? 0 : .4) : .8);
  }
});

test('silence is flat and motion stays in bounds at full level', () => {
  for (const row of signalRows) {
    const flat = ribbon(row, 0, 0, false);
    expect(ribbon(row, 840, 0, false)).toEqual(flat);
    for (let t = 0; t < cycleMs; t += 50) {
      const wave = ribbon(row, t, 1, false);
      expect(wave.line).not.toBe(flat.line);
      const points = wave.fill.match(/-?\d+\.\d+/g)!.map(Number);
      expect(points.length).toBe(130);
      expect(points.every((value, i) => value >= 0 && value <= (i % 2 ? 128 : 360))).toBe(true);
    }
  }
});

test('summary loops seamlessly and holds three distinct straight notes', () => {
  for (const row of signalRows) {
    expect(ribbon(row, cycleMs, 1, true)).toEqual(ribbon(row, 0, 1, true));
    const still = ribbon(row, 3100, 0, true);
    expect(still.note).toBe(1);
    expect(still.baseline).toBe(35 + 29 * row);
    expect(still).toEqual(ribbon(row, 3200, 1, true));
  }
});
