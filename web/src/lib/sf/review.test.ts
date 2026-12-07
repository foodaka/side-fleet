import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
	DEFAULT_PAIRING,
	MAX_AUTO_REVIEWS,
	MAX_REVIEWS,
	defaultPairing,
	fixMessage,
	isReviewEnabled,
	reviewState,
	reviewerFor,
	settingChoice,
	stripVerdictBlock,
	toApiReview,
	verdictLabel,
	verdictTone
} from './review.ts';

describe('defaultPairing', () => {
	it('pairs every work agent with a different lab', () => {
		assert.equal(defaultPairing('claude'), 'codex');
		assert.equal(defaultPairing('antigravity'), 'codex');
		assert.equal(defaultPairing('codex'), 'claude');
		assert.equal(defaultPairing('opencode'), 'claude');
		assert.deepEqual(DEFAULT_PAIRING, {
			claude: 'codex',
			antigravity: 'codex',
			codex: 'claude',
			opencode: 'claude'
		});
	});
});

describe('reviewerFor', () => {
	it('returns null when review is off or absent', () => {
		assert.equal(reviewerFor('claude', 'off'), null);
		assert.equal(reviewerFor('claude', null), null);
		assert.equal(reviewerFor('claude', undefined), null);
	});

	it('uses default pairing for auto and stored auto ({ agent: null })', () => {
		assert.equal(reviewerFor('claude', 'auto'), 'codex');
		assert.equal(reviewerFor('codex', 'auto'), 'claude');
		assert.equal(reviewerFor('antigravity', { agent: null }), 'codex');
		assert.equal(reviewerFor('opencode', { agent: null, model: '', effort: null }), 'claude');
	});

	it('respects project pairing overrides when set to auto', () => {
		const pairing = { claude: 'opencode' as const, codex: 'antigravity' as const };
		assert.equal(reviewerFor('claude', 'auto', pairing), 'opencode');
		assert.equal(reviewerFor('codex', 'auto', pairing), 'antigravity');
		assert.equal(reviewerFor('opencode', 'auto', pairing), 'claude');
	});

	it('picks the named agent when different from the work agent', () => {
		assert.equal(reviewerFor('claude', { agent: 'antigravity', model: '', effort: null }), 'antigravity');
		assert.equal(reviewerFor('codex', { agent: 'opencode' }), 'opencode');
	});

	it('falls back to auto when a setting or pairing names the work agent itself', () => {
		assert.equal(reviewerFor('codex', { agent: 'codex' }), 'claude');
		assert.equal(reviewerFor('claude', { agent: 'claude' }, { claude: 'opencode' }), 'opencode');
		assert.equal(reviewerFor('claude', 'auto', { claude: 'claude' }), 'codex');
	});
});

describe('setting helpers', () => {
	it('normalises both wire and stored shapes', () => {
		assert.equal(settingChoice(null), 'off');
		assert.equal(settingChoice(undefined), 'off');
		assert.equal(settingChoice('off'), 'off');
		assert.equal(settingChoice('auto'), 'auto');
		assert.equal(settingChoice({ agent: null }), 'auto');
		assert.equal(settingChoice({ agent: 'codex', model: '', effort: null }), 'codex');

		assert.equal(isReviewEnabled('off'), false);
		assert.equal(isReviewEnabled(null), false);
		assert.equal(isReviewEnabled('auto'), true);
		assert.equal(isReviewEnabled({ agent: null }), true);
		assert.equal(isReviewEnabled({ agent: 'claude' }), true);

		assert.equal(toApiReview(null), 'off');
		assert.equal(toApiReview('off'), 'off');
		assert.equal(toApiReview('auto'), 'auto');
		assert.equal(toApiReview({ agent: null }), 'auto');
		assert.deepEqual(toApiReview({ agent: 'codex' }), { agent: 'codex', model: '', effort: null });
	});

	it('exports review caps matching the spec', () => {
		assert.equal(MAX_AUTO_REVIEWS, 3);
		assert.equal(MAX_REVIEWS, 6);
	});
});

describe('verdictLabel and verdictTone', () => {
	it('maps all verdict values to labels and tones', () => {
		assert.equal(verdictLabel('ship'), 'Ready to ship');
		assert.equal(verdictLabel('fix'), 'Needs fixes');
		assert.equal(verdictLabel('start_over'), 'Start over');
		assert.equal(verdictLabel('unknown'), 'Unknown');
		assert.equal(verdictLabel(null), 'Unknown');
		assert.equal(verdictLabel({ verdict: 'ship', summary: 'Looks good' }), 'Ready to ship');

		assert.equal(verdictTone('ship'), 'ok');
		assert.equal(verdictTone('fix'), 'warn');
		assert.equal(verdictTone('start_over'), 'err');
		assert.equal(verdictTone('unknown'), 'muted');
		assert.equal(verdictTone(undefined), 'muted');
		assert.equal(verdictTone({ verdict: 'fix', summary: '' }), 'warn');
	});
});

describe('fixMessage', () => {
	it('lists reasons for a fix verdict', () => {
		const msg = fixMessage(
			{
				verdict: 'fix',
				summary: 'Two small issues.',
				reasons: ['Handle empty input in parser', 'Add a test for null settings']
			},
			'Codex'
		);
		assert.equal(
			msg,
			'A review by Codex found these. Fix them, then run the checks again:\n\n- Handle empty input in parser\n- Add a test for null settings'
		);
	});

	it('falls back to summary when a fix verdict has no reasons', () => {
		const msg = fixMessage({ verdict: 'fix', summary: 'Tests fail on empty repos.', reasons: [] }, 'Claude Code');
		assert.ok(msg.includes('A review by Claude Code'));
		assert.ok(msg.includes('Tests fail on empty repos.'));
	});

	it('formats start_over verdicts with reasons', () => {
		const msg = fixMessage(
			{
				verdict: 'start_over',
				summary: 'Wrong layer.',
				reasons: ['Put validation in the API handler, not the client']
			},
			'Codex'
		);
		assert.ok(msg.includes('A review by Codex recommended starting over'));
		assert.ok(msg.includes('- Put validation in the API handler, not the client'));
	});
});

describe('reviewState', () => {
	it('returns null when review is absent or off with no activity', () => {
		assert.equal(reviewState(null), null);
		assert.equal(reviewState({}), null);
		assert.equal(reviewState({ review: null }), null);
		assert.equal(reviewState({ review: { setting: 'off', state: null, agent: null, verdict: null } }), null);
	});

	it('marks queued and running reviews as inReview', () => {
		const running = reviewState({ review: { setting: 'auto', state: 'running', agent: 'codex', verdict: null } });
		assert.deepEqual(running, {
			state: 'running',
			inReview: true,
			agent: 'codex',
			verdict: null,
			summary: '',
			setting: 'auto'
		});

		const queued = reviewState({ review: { state: 'queued', agent: 'claude' } });
		assert.equal(queued?.inReview, true);
		assert.equal(queued?.state, 'queued');
		assert.equal(queued?.agent, 'claude');
	});

	it('extracts verdict whether sent as a string or full object', () => {
		const asString = reviewState({
			review: { state: 'done', agent: 'codex', verdict: 'ship' }
		});
		assert.equal(asString?.inReview, false);
		assert.equal(asString?.verdict, 'ship');
		assert.equal(asString?.summary, '');

		const asObject = reviewState({
			review: {
				state: 'done',
				agent: 'claude',
				verdict: { verdict: 'fix', summary: 'One test fails.' }
			}
		});
		assert.equal(asObject?.inReview, false);
		assert.equal(asObject?.verdict, 'fix');
		assert.equal(asObject?.summary, 'One test fails.');
	});

	it('hides stale verdicts after newer work starts or finishes', () => {
		const runningWork = reviewState({
			thread_status: 'running',
			review: { setting: 'auto', state: 'done', agent: 'codex', verdict: 'fix' }
		});
		assert.equal(runningWork?.inReview, false);
		assert.equal(runningWork?.verdict, null);

		const olderReview = reviewState({
			thread_status: 'succeeded',
			latest_work_id: 'work-2',
			review: { setting: 'auto', state: 'done', agent: 'codex', verdict: 'fix', review_of: 'work-1' }
		});
		assert.equal(olderReview?.verdict, null);

		const matchingReview = reviewState({
			thread_status: 'succeeded',
			latest_work_id: 'work-2',
			review: { setting: 'auto', state: 'done', agent: 'codex', verdict: 'ship', review_of: 'work-2' }
		});
		assert.equal(matchingReview?.verdict, 'ship');

		const flaggedStale = reviewState({
			thread_status: 'succeeded',
			review: { setting: 'auto', state: 'done', agent: 'codex', verdict: 'fix', stale: true }
		});
		assert.equal(flaggedStale?.verdict, null);
	});
});

describe('stripVerdictBlock', () => {
	it('removes the trailing fenced json block and keeps preceding prose', () => {
		const text = [
			'Checked the diff and ran `pnpm check`.',
			'',
			'```json',
			'{"verdict": "ship", "summary": "Looks good.", "reasons": []}',
			'```'
		].join('\n');
		assert.equal(stripVerdictBlock(text), 'Checked the diff and ran `pnpm check`.');
	});

	it('returns empty string when the text is only the json block', () => {
		const text = '```json\n{"verdict": "fix", "summary": "One bug."}\n```';
		assert.equal(stripVerdictBlock(text), '');
	});

	it('keeps earlier code blocks and removes only the last fenced json block', () => {
		const text = [
			'Example payload:',
			'',
			'```json',
			'{"example": true}',
			'```',
			'',
			'And code:',
			'',
			'```ts',
			'const x = 1;',
			'```',
			'',
			'```JSON',
			'{"verdict": "ship", "summary": "Ready."}',
			'```'
		].join('\n');
		assert.equal(
			stripVerdictBlock(text),
			[
				'Example payload:',
				'',
				'```json',
				'{"example": true}',
				'```',
				'',
				'And code:',
				'',
				'```ts',
				'const x = 1;',
				'```'
			].join('\n')
		);
	});

	it('leaves text untouched when there is no fenced json block', () => {
		const text = 'Looks good.\n\n```ts\nconst ok = true;\n```';
		assert.equal(stripVerdictBlock(text), text);
	});
});
