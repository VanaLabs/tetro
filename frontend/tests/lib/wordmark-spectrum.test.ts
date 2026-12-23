import { expect, test } from 'bun:test';
import { columns, createSpectrum, spectrumTarget } from '../../src/lib/wordmark-spectrum';

test('the meter ignores noise and invalid readings and leaves room for loud syllables', () => {
  for (const level of [-1, 0, .12, NaN, Infinity]) expect(spectrumTarget(level)).toBe(0);
  expect(spectrumTarget(.5)).toBeGreaterThan(.3);
  expect(spectrumTarget(.97) - spectrumTarget(.9)).toBeGreaterThan(.15);
  expect(spectrumTarget(2)).toBe(1);
});

test('a brief peak travels across the letters and completely drains in silence', () => {
  const meter = createSpectrum();
  expect(meter.advance(0, 20)).toBe(false);
  for (let i = 0; i < 5; i++) meter.advance(1, 20);
  expect(meter.heights.at(-1)!).toBeGreaterThan(meter.heights[0]);
  for (let i = 0; i < 30; i++) meter.advance(0, 20);
  expect(meter.heights[0]).toBeGreaterThan(meter.heights.at(-1)!);
  for (let i = 0; i < 40; i++) meter.advance(0, 20);
  expect(meter.advance(0, 20)).toBe(false);
  expect(meter.heights).toEqual(new Float32Array(columns));
});

test('pausing or hiding the logo clears the whole trail', () => {
  const meter = createSpectrum();
  for (let i = 0; i < 40; i++) meter.advance(1, 20);
  expect(meter.heights.every(value => value > 0 && value <= 1)).toBe(true);
  meter.reset();
  expect(meter.advance(0, 20)).toBe(false);
  expect(meter.heights).toEqual(new Float32Array(columns));
});

test('motion preserves timing between refresh rates and caps long frame gaps', () => {
  function run(hz: number) {
    const meter = createSpectrum();
    for (let i = 0; i < hz; i++) meter.advance(i < hz / 2 ? .8 : .3, 1000 / hz);
    return meter.heights;
  }
  const sixty = run(60), fast = run(120);
  for (let i = 0; i < columns; i++) expect(fast[i]).toBeCloseTo(sixty[i], 5);
  const a = createSpectrum(), b = createSpectrum();
  a.advance(.5, 5000);
  b.advance(.5, 80);
  expect(a.heights).toEqual(b.heights);
});
