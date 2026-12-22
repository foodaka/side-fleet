import assert from 'node:assert/strict';
import { test } from 'node:test';
import { answer, costChange, groupBatches, ranked, timeChange, type StandingFacts } from './benchmarkBatch.ts';

const s = (over: Partial<StandingFacts> = {}): StandingFacts => ({
	shipped: 7, judged: 10, failed: 0, pending: 0, left_out: 0, paired: 10, paired_shipped: 7, original_shipped: 7,
	cost_tasks: 10, cost_usd: 1, original_cost_usd: 5, time_tasks: 10, duration_ms: 2000, original_duration_ms: 1000,
	self_judged: false, outcome: 'holds_up', ...over
});

test('the answer compares only tasks judged on both sides', () => {
	assert.equal(answer(s({ judged: 10, shipped: 8, paired: 9 })), 'Would have shipped 7 of 9 tasks. Your originals shipped 7.');
	assert.match(answer(s({ outcome: 'too_few', paired: 1 })), /^Only 1 task could/);
	assert.match(answer(s({ outcome: 'too_few', paired: 0 })), /nothing to compare/);
	assert.equal(answer(s({ outcome: 'running', judged: 3, pending: 4 })), '3 tasks judged so far, 4 still going.');
});

test('cost and time say which way they went', () => {
	assert.equal(costChange(s()), '80% cheaper');
	assert.equal(costChange(s({ cost_usd: 6 })), '20% more expensive');
	assert.equal(costChange(s({ cost_tasks: 0 })), '');
	assert.equal(timeChange(s()), '2x slower');
	assert.equal(timeChange(s({ duration_ms: 500 })), '2x faster');
	assert.equal(timeChange(s({ duration_ms: 1010 })), 'Same speed');
	assert.equal(timeChange(s({ time_tasks: 0 })), '');
});

test('models that hold up come first, then the cheaper one', () => {
	const pricey = s({ cost_usd: 3 });
	const cheap = s({ cost_usd: 1 });
	const short = s({ outcome: 'falls_short', paired_shipped: 5, cost_usd: 0 });
	assert.deepEqual(ranked([short, pricey, cheap]), [cheap, pricey, short]);
});

test('a batch is one item in the list', () => {
	const items = groupBatches([{ id: 'a' }, { id: 'b', batch_id: 'x' }, { id: 'c', batch_id: 'x' }, { id: 'd' }]);
	assert.deepEqual(items.map((i) => i.key), ['a', 'x', 'd']);
	assert.equal(items[1].batch?.length, 2);
});
