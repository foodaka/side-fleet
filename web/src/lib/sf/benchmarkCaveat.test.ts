import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { caveatFor } from './benchmarkCaveat.ts';

const label = (agent: string | undefined, model?: string) => `${agent} · ${model || 'default model'}`;
const judge = { agent: 'codex', model: '' };
const entry = { agent: 'claude', is_baseline: false, review_agent: 'codex', review_model: '', judge_matches: true, same_start: true };

describe('caveatFor', () => {
	it('says nothing for an entry the judge reviewed from the same start', () => {
		assert.equal(caveatFor(entry, judge, label), null);
	});

	it('flags a different start first', () => {
		const c = caveatFor({ ...entry, same_start: false, judge_matches: false }, judge, label);
		assert.equal(c?.label, 'Different start');
	});

	it('never flags the baseline for its own start', () => {
		assert.equal(caveatFor({ ...entry, is_baseline: true, same_start: false }, judge, label), null);
	});

	it('names both reviewers when the judge was replaced', () => {
		const c = caveatFor({ ...entry, review_agent: 'antigravity', review_model: 'gemini-4-neon-high', judge_matches: false }, judge, label);
		assert.equal(c?.label, 'Other reviewer');
		assert.match(c!.detail, /antigravity · gemini-4-neon-high, not the judge \(codex · default model\)/);
	});

	it('ignores judge_matches without a judge', () => {
		assert.equal(caveatFor({ ...entry, judge_matches: false }, undefined, label), null);
	});

	it('flags a judge grading its own work', () => {
		assert.equal(caveatFor({ ...entry, agent: 'codex', self_judged: true }, judge, label)?.label, 'Reviewed itself');
	});

	it("leaves an unknown start alone, as in benchmarks from older workers", () => {
		assert.equal(caveatFor({ ...entry, same_start: undefined }, judge, label), null);
	});
});
