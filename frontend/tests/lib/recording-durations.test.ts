import { afterAll, expect, mock, test } from 'bun:test';

let query: (ids: string[]) => Promise<[string, number][]>;
mock.module('@tauri-apps/api/core', () => ({
  invoke: (_: string, { meetingIds }: { meetingIds: string[] }) => query(meetingIds),
}));
const { loadMissingDurations } = await import('../../src/lib/recording-durations');
afterAll(() => mock.restore());

test('a late drive response cannot change a newer meeting list or start another batch', async () => {
  let current = true;
  let calls = 0;
  let finish!: () => void;
  query = ids => new Promise(resolve => {
    calls++;
    finish = () => resolve([[ids[0], 125]]);
  });
  const apply = mock(() => {});
  const task = loadMissingDurations(Array(50).fill('a'), () => current, apply);
  current = false;
  finish();
  await task;
  expect(calls).toBe(1);
  expect(apply).not.toHaveBeenCalled();
});

test('a failed batch does not prevent later recordings from getting lengths', async () => {
  query = async ids => {
    if (ids[0] === '0') throw new Error('Unavailable');
    return ids.map(id => [id, 125]);
  };
  const seen = new Map<string, number>();
  await loadMissingDurations(Array.from({ length: 50 }, (_, i) => String(i)), () => true,
    values => values.forEach((seconds, id) => seen.set(id, seconds)));
  expect(seen.has('0')).toBe(false);
  expect(seen.get('49')).toBe(125);
});
