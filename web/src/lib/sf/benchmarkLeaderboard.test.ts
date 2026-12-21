import { test } from 'node:test';
import assert from 'node:assert/strict';
import { benchmarkLeaderboard } from './benchmarkLeaderboard.ts';

const base = {
	run_id: 'a', agent: 'claude', model: 'sonnet', status: 'succeeded',
	review_status: 'succeeded', verdict: { verdict: 'ship' }, cost_usd: 0.4, duration_ms: 3000
} as const;

test('counts a shared baseline once and averages only recorded values, including zero', () => {
	const [row] = benchmarkLeaderboard([{ entries: [base] }, { entries: [
		base,
		{ ...base, run_id: 'b', cost_usd: 0, duration_ms: undefined, verdict: { verdict: 'fix' } },
		{ ...base, run_id: 'c', cost_usd: undefined, duration_ms: 1000, verdict: { verdict: 'start_over' } }
	] }]);
	assert.equal(row.reviewed, 3);
	assert.equal(row.rate, 1 / 3);
	assert.equal(row.cost, 0.2);
	assert.equal(row.duration, 2000);
});

test('excludes incomplete runs, failed reviews and unknown verdicts', () => {
	assert.deepEqual(benchmarkLeaderboard([{ entries: [
		{ ...base, status: 'running' }, { ...base, review_status: 'failed' },
		{ ...base, verdict: undefined }, { ...base, verdict: { verdict: 'unknown' } }
	] }]), []);
});

test('ranks distinct model, agent and effort combinations by rate then sample size', () => {
	const rows = benchmarkLeaderboard([{ entries: [
		{ ...base, run_id: 'x', effort: 'high', verdict: { verdict: 'fix' } },
		{ ...base, run_id: 'y', agent: 'opencode', cost_usd: undefined },
		base, { ...base, run_id: 'b' }, { ...base, run_id: 'z', model: 'opus' }
	] }]);
	assert.equal(rows.length, 4);
	assert.equal(rows[0].reviewed, 2);
	assert.equal(rows[3].rate, 0);
	assert.equal(rows.find((r) => r.agent === 'opencode')?.cost, undefined);
});
