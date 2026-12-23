import { expect, test } from 'bun:test';
import { formatRecordingTime, recordingDuration } from '../../src/lib/recording-time';

test('long transcript links match the hour clock and never seek past speech', () => {
  expect(formatRecordingTime(undefined)).toBe('--:--');
  expect(formatRecordingTime(8.99)).toBe('00:08');
  expect(formatRecordingTime(3599.99)).toBe('59:59');
  expect(formatRecordingTime(3600)).toBe('1:00:00');
  expect(formatRecordingTime(14384.76)).toBe('3:59:44');
});

test('duration rounds before splitting into hours and minutes', () => {
  expect(recordingDuration(59, '<1 min')).toBe('<1 min');
  expect(recordingDuration(90)).toBe('2 min');
  expect(recordingDuration(3599)).toBe('1 h');
  expect(recordingDuration(14392.33)).toBe('4 h');
  expect(recordingDuration(14400)).toBe('4 h');
  expect(recordingDuration(14470)).toBe('4 h 1 min');
});
