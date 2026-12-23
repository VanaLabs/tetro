import React from 'react';
import { expect, test } from 'bun:test';
import { act, create } from 'react-test-renderer';
import { setPlaybackAvailable, usePlaybackAvailable } from '../../src/lib/playback-availability';

let seen: (boolean | null)[] = [];
function Probe({ id }: { id?: string }) { seen.push(usePlaybackAvailable(id)); return null; }

test('the summary learns whether the recording can play, per meeting', () => {
  seen = [];
  act(() => { create(<Probe id="m1" />); });
  expect(seen.at(-1)).toBeNull();
  act(() => setPlaybackAvailable('m1', false));
  expect(seen.at(-1)).toBe(false);
  act(() => setPlaybackAvailable('m2', true));
  expect(seen.at(-1)).toBe(false);
  act(() => setPlaybackAvailable('m1', true));
  expect(seen.at(-1)).toBe(true);
  act(() => setPlaybackAvailable('m1', null));
  expect(seen.at(-1)).toBeNull();
});

test('no meeting means unknown', () => {
  seen = [];
  act(() => { create(<Probe />); });
  expect(seen.at(-1)).toBeNull();
});
