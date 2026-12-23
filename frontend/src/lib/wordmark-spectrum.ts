// Tetro supplies peak levels, not frequency bands. The columns show the
// most recent 600 ms of speech, with the newest reading on the right.
export const columns = 36;
const stepMs = 1000 / 60;

export function spectrumTarget(level: number) {
  if (!Number.isFinite(level) || level <= .12) return 0;
  // Leave headroom for strong syllables on the shared logarithmic meter.
  const x = Math.min(1, (level - .12) / .88);
  return .65 * x ** .65 + .35 * x ** 8;
}

export function createSpectrum() {
  const history = new Float32Array(columns + 1);
  const heights = new Float32Array(columns);
  let remainder = 0, energy = 0, phase = 0;

  function reset() {
    history.fill(0);
    heights.fill(0);
    remainder = energy = phase = 0;
  }

  function advance(target: number, deltaMs: number) {
    // Fixed steps keep the trail the same length at 60 and 120 Hz.
    remainder += Math.min(80, Math.max(0, deltaMs));
    while (remainder >= stepMs) {
      remainder -= stepMs;
      phase = (phase + energy * .026) % (2 * Math.PI);
      energy += (target - energy) * (1 - Math.exp(-stepMs / (target > energy ? 48 : 105)));
      if (!target && energy < .004) energy = 0;
      history.copyWithin(0, 1);
      history[columns] = energy;
    }

    const fraction = remainder / stepMs;
    const angle = phase + energy * .026 * fraction;
    const current = history[columns - 1] * (1 - fraction) + energy * fraction;
    let moving = target > 0 || energy > 0;
    for (let i = 0; i < columns; i++) {
      const sample = history[i] + (history[i + 1] - history[i]) * fraction;
      const weight = .65 + .28 * Math.sin(1.9 * i + 4 * angle) + .18 * Math.sin(.67 * i - 8 * angle);
      // Lift the bottom strokes for soft speech without lighting them in silence.
      const base = .12 * Math.min(1, 3 * sample + current);
      heights[i] = Math.min(1, base + sample * weight + .2 * current);
      if (heights[i] > 0) moving = true;
    }
    return moving;
  }
  return { heights, advance, reset };
}
