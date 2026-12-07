import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
	DEFAULT_PAIRING,
	MAX_AUTO_REVIEWS,
	MAX_REVIEWS,
	canFix,
	defaultPairing,
	fixLabel,
	hasReviewOfLatestWork,
	isReviewEnabled,
	likelyReviewer,
	parseReviewCommand,
	reviewButtonLabel,
	reviewChoiceFor,
	reviewOffReason,
	reviewPillLabel,
	reviewState,
	reviewerBlocked,
	reviewerChoices,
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

describe('reviewButtonLabel', () => {
	it('says again once the latest work run has a review', () => {
		assert.equal(reviewButtonLabel(false), 'Review');
		assert.equal(reviewButtonLabel(true), 'Review again');
	});
});

describe('reviewOffReason', () => {
	it('is empty when a review can start', () => {
		assert.equal(reviewOffReason({}), '');
		assert.equal(reviewOffReason({ inReview: false, working: false, unsent: false, noReviewer: false }), '');
	});

	it('gives the reason it has to wait', () => {
		assert.equal(reviewOffReason({ working: true, inReview: true }), 'Waiting for the review to finish');
		assert.equal(reviewOffReason({ working: true }), 'Waiting for the agent to finish');
		assert.equal(reviewOffReason({ unsent: true }), "Your message hasn't been sent yet");
		assert.equal(reviewOffReason({ noReviewer: true }), 'No other agent can review on this machine');
	});

	it('says what is running before anything else', () => {
		assert.equal(reviewOffReason({ working: true, unsent: true, noReviewer: true }), 'Waiting for the agent to finish');
	});
});

describe('hasReviewOfLatestWork', () => {
	it('is false without a review', () => {
		assert.equal(hasReviewOfLatestWork(undefined), false);
		assert.equal(hasReviewOfLatestWork({}), false);
		assert.equal(hasReviewOfLatestWork({ review: null }), false);
		assert.equal(hasReviewOfLatestWork({ review: { setting: 'auto', state: null } }), false);
		assert.equal(hasReviewOfLatestWork({ review: { setting: 'auto', state: 'skipped' } }), false);
	});

	it('is true once a review of the latest work has started, however it ended', () => {
		assert.equal(hasReviewOfLatestWork({ review: { state: 'queued' } }), true);
		assert.equal(hasReviewOfLatestWork({ review: { state: 'done', verdict: 'fix' } }), true);
		assert.equal(hasReviewOfLatestWork({ review: { state: 'failed' } }), true);
		assert.equal(hasReviewOfLatestWork({ latest_work_id: 'work-1', review: { state: 'done', review_of: 'work-1' } }), true);
	});

	it('is false once newer work has run', () => {
		assert.equal(hasReviewOfLatestWork({ review: { state: 'done', stale: true } }), false);
		assert.equal(hasReviewOfLatestWork({ latest_work_id: 'work-2', review: { state: 'done', review_of: 'work-1' } }), false);
	});
});

describe('reviewerBlocked', () => {
	const now = Date.parse('2026-01-01T12:00:00Z');

	it('is empty when the agent can review', () => {
		assert.equal(reviewerBlocked({ installed: true }, 'box', now), '');
		assert.equal(
			reviewerBlocked({ installed: true, signedOut: false, limitedUntil: null, suspended: false }, 'box', now),
			''
		);
	});

	it('gives the reason when it cannot', () => {
		assert.equal(reviewerBlocked({ installed: false }, 'box', now), 'Not on box');
		assert.equal(reviewerBlocked({ installed: true, signedOut: true }, 'box', now), 'Signed out on box');
		assert.equal(
			reviewerBlocked({ installed: true, limitedUntil: '2026-01-01T13:00:00Z' }, 'box', now),
			'At its usage limit on box'
		);
		assert.equal(reviewerBlocked({ installed: true, suspended: true }, 'box', now), 'Suspended on box');
	});

	it('ignores a usage limit that has reset', () => {
		assert.equal(reviewerBlocked({ installed: true, limitedUntil: '2026-01-01T11:00:00Z' }, 'box', now), '');
	});

	it('names the first thing to sort out when several apply', () => {
		assert.equal(reviewerBlocked({ installed: false, signedOut: true, suspended: true }, 'box', now), 'Not on box');
	});
});

describe('reviewerChoices', () => {
	const agents = [
		{ id: 'claude' as const, name: 'Claude Code' },
		{ id: 'codex' as const, name: 'Codex' },
		{ id: 'opencode' as const, name: 'opencode' }
	];

	it('leaves out the work agent and says why the others cannot review', () => {
		const choices = reviewerChoices(agents, 'claude', (a) => (a === 'opencode' ? 'Not on box' : ''));
		assert.deepEqual(choices, [
			{ id: 'codex', name: 'Codex', why: '' },
			{ id: 'opencode', name: 'opencode', why: 'Not on box' }
		]);
	});
});

describe('likelyReviewer', () => {
	it('is the preferred agent when it can review', () => {
		const choices = [
			{ id: 'codex' as const, why: '' },
			{ id: 'antigravity' as const, why: '' }
		];
		assert.equal(likelyReviewer('antigravity', choices), 'antigravity');
	});

	it('falls back in the order the server uses', () => {
		const choices = [
			{ id: 'opencode' as const, why: '' },
			{ id: 'antigravity' as const, why: '' },
			{ id: 'codex' as const, why: 'Signed out on box' }
		];
		assert.equal(likelyReviewer('codex', choices), 'antigravity');
	});

	it('is null when no agent can review', () => {
		assert.equal(likelyReviewer('codex', [{ id: 'codex', why: 'Not on box' }]), null);
		assert.equal(likelyReviewer('codex', []), null);
	});
});

describe('canFix', () => {
	it('is for fix and start over only', () => {
		assert.equal(canFix('fix', true, true), true);
		assert.equal(canFix('start_over', true, true), true);
		assert.equal(canFix({ verdict: 'fix', summary: 'One bug.' }, true, true), true);
		assert.equal(canFix('ship', true, true), false);
		assert.equal(canFix('unknown', true, true), false);
		assert.equal(canFix('something new', true, true), false);
		assert.equal(canFix(null, true, true), false);
	});

	it('needs the latest review and someone who can act', () => {
		assert.equal(canFix('fix', false, true), false);
		assert.equal(canFix('fix', true, false), false);
		assert.equal(canFix('start_over', false, false), false);
	});
});

describe('fixLabel', () => {
	it('names the action for the verdict', () => {
		assert.equal(fixLabel('fix'), 'Fix this');
		assert.equal(fixLabel('start_over'), 'Start over');
		assert.equal(fixLabel({ verdict: 'start_over', summary: '' }), 'Start over');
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

describe('reviewChoiceFor', () => {
	it('returns off when the setting is off or absent', () => {
		assert.equal(reviewChoiceFor('off', 'claude', ['claude', 'codex']), 'off');
		assert.equal(reviewChoiceFor(null, 'claude', ['claude', 'codex']), 'off');
		assert.equal(reviewChoiceFor(undefined, 'claude', ['claude', 'codex']), 'off');
	});

	it('returns off when no other agent is ready on the machine', () => {
		assert.equal(reviewChoiceFor('auto', 'claude', []), 'off');
		assert.equal(reviewChoiceFor('auto', 'claude', ['claude']), 'off');
		assert.equal(reviewChoiceFor({ agent: 'codex' }, 'claude', ['claude']), 'off');
	});

	it('returns auto for auto, stored auto, or a setting naming the work agent', () => {
		assert.equal(reviewChoiceFor('auto', 'claude', ['claude', 'codex']), 'auto');
		assert.equal(reviewChoiceFor({ agent: null }, 'claude', ['codex']), 'auto');
		assert.equal(reviewChoiceFor({ agent: 'claude' }, 'claude', ['claude', 'codex']), 'auto');
	});

	it('keeps a named reviewer when ready and falls back to auto when unavailable', () => {
		assert.equal(reviewChoiceFor({ agent: 'codex' }, 'claude', ['codex', 'opencode']), 'codex');
		assert.equal(reviewChoiceFor({ agent: 'opencode' }, 'claude', ['codex']), 'auto');
	});
});

describe('reviewPillLabel', () => {
	it('formats off, auto, and specific agents for the composer pill', () => {
		assert.equal(reviewPillLabel('off', 'codex'), 'Review: Off');
		assert.equal(reviewPillLabel('auto', 'codex'), 'Review: Auto');
		assert.equal(reviewPillLabel('auto', undefined), 'Review: Auto');
		assert.equal(reviewPillLabel('auto', null), 'Review: Off');
		assert.equal(reviewPillLabel('codex', 'codex'), 'Review: Codex');
		assert.equal(reviewPillLabel('claude', 'claude'), 'Review: Claude Code');
		assert.equal(reviewPillLabel('opencode', 'codex'), 'Review: opencode');
		assert.equal(reviewPillLabel('antigravity', 'codex'), 'Review: Antigravity');
	});
});

describe('parseReviewCommand', () => {
	const known = [
		{ id: 'claude' as const, name: 'Claude Code' },
		{ id: 'codex' as const, name: 'Codex' },
		{ id: 'opencode' as const, name: 'opencode' },
		{ id: 'antigravity' as const, name: 'Antigravity' }
	];

	it('returns null when text is not the /review command', () => {
		assert.equal(parseReviewCommand('', known), null);
		assert.equal(parseReviewCommand('hello', known), null);
		assert.equal(parseReviewCommand('please /review', known), null);
		assert.equal(parseReviewCommand('/reviewer', known), null);
		assert.equal(parseReviewCommand('/reviewer codex', known), null);
		assert.equal(parseReviewCommand('/review-now', known), null);
	});

	it('parses bare /review with or without extra whitespace', () => {
		assert.deepEqual(parseReviewCommand('/review', known), {});
		assert.deepEqual(parseReviewCommand('  /review   ', known), {});
		assert.deepEqual(parseReviewCommand('/REVIEW', known), {});
	});

	it('matches an agent by id or display name, ignoring case', () => {
		assert.deepEqual(parseReviewCommand('/review codex', known), { agent: 'codex' });
		assert.deepEqual(parseReviewCommand('/review CODEX', known), { agent: 'codex' });
		assert.deepEqual(parseReviewCommand('/review claude', known), { agent: 'claude' });
		assert.deepEqual(parseReviewCommand('/review claude code', known), { agent: 'claude' });
		assert.deepEqual(parseReviewCommand('/review Claude Code', known), { agent: 'claude' });
		assert.deepEqual(parseReviewCommand('/review opencode', known), { agent: 'opencode' });
		assert.deepEqual(parseReviewCommand('/review Antigravity', known), { agent: 'antigravity' });
	});

	it('parses agent plus focus note, including extra spaces and two-word names', () => {
		assert.deepEqual(parseReviewCommand('/review codex focus on the migration', known), {
			agent: 'codex',
			focus: 'focus on the migration'
		});
		assert.deepEqual(parseReviewCommand('  /review   codex   check the tests  ', known), {
			agent: 'codex',
			focus: 'check the tests'
		});
		assert.deepEqual(parseReviewCommand('/review claude code check the migration', known), {
			agent: 'claude',
			focus: 'check the migration'
		});
		assert.deepEqual(parseReviewCommand('/review  claude   code   check auth ', known), {
			agent: 'claude',
			focus: 'check auth'
		});
	});

	it('treats everything after /review as the focus note when the first word is not an agent', () => {
		assert.deepEqual(parseReviewCommand('/review focus on the migration', known), {
			focus: 'focus on the migration'
		});
		assert.deepEqual(parseReviewCommand('/review   check error handling  ', known), {
			focus: 'check error handling'
		});
		assert.deepEqual(parseReviewCommand('/review codex-cli check diff', known), {
			focus: 'codex-cli check diff'
		});
		assert.deepEqual(parseReviewCommand('/review claudecode check diff', known), {
			focus: 'claudecode check diff'
		});
	});
});
