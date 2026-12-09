import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { addDismissedPr, parseDismissedPrs, removeDismissedPr } from './prDismiss.ts';

describe('prDismiss', () => {
	it('parses valid lists and ignores invalid or duplicate entries', () => {
		assert.deepEqual(parseDismissedPrs(null), []);
		assert.deepEqual(parseDismissedPrs(''), []);
		assert.deepEqual(parseDismissedPrs('{broken'), []);
		assert.deepEqual(parseDismissedPrs('{"a":1}'), []);
		assert.deepEqual(parseDismissedPrs(JSON.stringify(['a', '', 42, 'b', 'a', null, 'c'])), ['a', 'b', 'c']);
	});

	it('caps parsed and added lists to the most recent entries', () => {
		assert.deepEqual(parseDismissedPrs(JSON.stringify(['a', 'b', 'c', 'd']), 2), ['c', 'd']);

		let ids: string[] = [];
		ids = addDismissedPr(ids, 'a', 3);
		ids = addDismissedPr(ids, 'b', 3);
		ids = addDismissedPr(ids, 'c', 3);
		ids = addDismissedPr(ids, 'a', 3); // moves 'a' to the end
		assert.deepEqual(ids, ['b', 'c', 'a']);
		ids = addDismissedPr(ids, 'd', 3); // evicts oldest ('b')
		assert.deepEqual(ids, ['c', 'a', 'd']);
	});

	it('restores a dismissed thread ID without touching others', () => {
		assert.deepEqual(removeDismissedPr(['a', 'b', 'c'], 'b'), ['a', 'c']);
		assert.deepEqual(removeDismissedPr(['a', 'c'], 'missing'), ['a', 'c']);
	});
});
