// Three overlapping ribbons in a 360 × 128 viewBox. A whole number of
// oscillations in one summary cycle keeps the join continuous.
export const cycleMs = 4800;
export const signalRows = [0, 1, 2] as const;

function smooth(t: number) {
  const x = Math.max(0, Math.min(1, t));
  return x * x * (3 - 2 * x);
}

export function signalLevel(mic: number, system: number, muted: { microphone_muted: boolean; system_muted: boolean }) {
  return Math.max(muted.microphone_muted ? 0 : mic, muted.system_muted ? 0 : system);
}

export function ribbon(row: number, ms: number, amplitude: number, summary: boolean) {
  const t = (ms % cycleMs) / cycleMs;
  const note = summary ? smooth((t - .26 - row * .055) / .24) * (1 - smooth((t - .71 - row * .035) / .21)) : 0;
  const phase = 2 * Math.PI * (t * (row === 1 ? 2 : 3) + row / 3);
  const height = 58 * amplitude * (1 - note);
  const left = 5 + 104 * note;
  const width = 350 - [194, 226, 208][row] * note;
  const baseline = 64 + (row - 1) * 29 * note;
  // Use the same quadratic spline on both edges so the band can settle
  // into a single straight stroke with no change of topology.
  const upper: number[] = [], lower: number[] = [];
  for (let i = 1; i < 32; i += 2) {
    const u = i / 32;
    const envelope = Math.sin(Math.PI * u) ** 2 * height;
    const angle = 4 * Math.PI * u - phase;
    const y = baseline + envelope * (.76 * Math.sin(angle) + .24 * Math.sin(1.5 * angle + phase / 2));
    upper[i] = y;
    lower[i] = baseline + envelope * .44 * Math.sin(angle + 1.1);
  }
  // Midpoints on either side of each control point share a tangent.
  function edge(points: number[], reverse: boolean) {
    const path: string[] = [];
    for (let i = 1; i < 32; i += 2) {
      const j = reverse ? 32 - i : i;
      const end = reverse ? j - 1 : j + 1;
      const y = i === 31 ? baseline : (points[j] + points[reverse ? j - 2 : j + 2]) / 2;
      path.push((left + width * j / 32).toFixed(1), points[j].toFixed(1),
        (left + width * end / 32).toFixed(1), y.toFixed(1));
    }
    return ' Q' + path.join(' ');
  }
  const line = 'M' + left.toFixed(1) + ' ' + baseline.toFixed(1) + edge(upper, false);
  return { line, fill: line + edge(lower, true) + ' Z', note, baseline };
}
