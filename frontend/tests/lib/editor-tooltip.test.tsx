import React from 'react';
import { expect, test } from 'bun:test';
import { hasText, hintSide } from '../../src/components/AISummary/TetroEditorTooltip';

const toolbar = { top: 100, bottom: 170 };

test('hints for the top row go above the toolbar, bottom row below it', () => {
  expect(hintSide({ top: 103, bottom: 131 }, toolbar)).toBe('top');
  expect(hintSide({ top: 139, bottom: 167 }, toolbar)).toBe('bottom');
});

test('a one-row toolbar puts hints above it', () => {
  expect(hintSide({ top: 103, bottom: 131 }, { top: 100, bottom: 134 })).toBe('top');
});

test('empty hints are skipped, real ones kept', () => {
  expect(hasText([<span key="a">{undefined}</span>, false])).toBe(false);
  expect(hasText(<span>{'  '}</span>)).toBe(false);
  expect(hasText([<span key="a">Create link</span>, <span key="b">⌘+K</span>])).toBe(true);
  expect(hasText(<span>{3}</span>)).toBe(true);
});
