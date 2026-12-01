// Run with `pnpm test` (Node's own test runner; Node strips the types).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
	actionLabel, answeredLine, answers, back, canSubmit, digit, isQuestion, newDraft, next, outcomeText, parseQuestions,
	pick, placeholder, restoreDraft, timeLeft
} from './question.ts';

const input = {
	questions: [
		{
			question: 'Which colour should the button be?', header: 'Colour', multiSelect: false,
			options: [{ label: 'Red', description: 'Red button' }, { label: 'Teal', description: 'Calmer' }]
		},
		{
			question: 'Which style?', header: 'Style', multiSelect: true,
			options: [{ label: 'Flat' }, { label: 'Outline' }, { label: 'Raised', preview: '<button>' }]
		},
		{ question: 'Anything else?', header: '', multiSelect: false, options: [] }
	]
};
const qs = parseQuestions(input);

test('reads the questions, and copes with clipped or redacted input', () => {
	assert.equal(qs.length, 3);
	assert.deepEqual(qs[1].options[2], { label: 'Raised', description: '', preview: '<button>' });
	assert.deepEqual(parseQuestions({ questions: '[redacted]' }), []);
	assert.deepEqual(parseQuestions(null), []);
	const odd = parseQuestions({ questions: [null, { question: 7, options: [{ label: '' }, { label: 'Yes' }, 'x'] }] });
	assert.deepEqual(odd, [{ question: '', header: '', multiSelect: false, options: [{ label: 'Yes', description: '', preview: '' }] }]);
	assert.ok(isQuestion('AskUserQuestion'));
	assert.ok(!isQuestion('Bash'));
});

test('a single-select pick replaces the last one and moves on, except on the last question', () => {
	const d = newDraft(qs.length);
	assert.equal(pick(d, qs, 0), true);
	assert.equal(pick(d, qs, 1), true);
	assert.deepEqual(d.picks[0], ['Teal']);
	const one = parseQuestions({ questions: [input.questions[0]] });
	assert.equal(pick(newDraft(1), one, 0), false);
	assert.equal(pick(d, qs, 5), false, 'no such option');
});

test('a multi-select pick toggles, keeps the options order and waits', () => {
	const d = newDraft(qs.length);
	d.step = 1;
	assert.equal(pick(d, qs, 2), false);
	assert.equal(pick(d, qs, 0), false);
	assert.deepEqual(d.picks[1], ['Flat', 'Raised']);
	pick(d, qs, 2);
	assert.deepEqual(d.picks[1], ['Flat']);
});

test('typed text replaces the picks; a later pick clears the text', () => {
	const d = newDraft(qs.length);
	pick(d, qs, 1);
	d.text[0] = '  a darker teal ';
	assert.equal(answers(d, qs)[0], 'a darker teal');
	pick(d, qs, 0);
	assert.equal(d.text[0], '');
	assert.equal(answers(d, qs)[0], 'Red');
});

test('answers are one per question, in order, blank when skipped', () => {
	const d = newDraft(qs.length);
	assert.ok(!canSubmit(d, qs));
	pick(d, qs, 1);
	next(d, qs);
	pick(d, qs, 0);
	pick(d, qs, 1);
	next(d, qs);
	assert.deepEqual(answers(d, qs), ['Teal', 'Flat, Outline', '']);
	assert.ok(canSubmit(d, qs));
	d.text[2] = 'my own words';
	assert.deepEqual(answers(d, qs), ['Teal', 'Flat, Outline', 'my own words']);
	d.text[0] = '   ';
	assert.equal(answers(d, qs)[0], 'Teal', 'whitespace is not an answer');
});

test('the stepper: labels, Back keeps answers, no going past either end', () => {
	const d = newDraft(qs.length);
	assert.equal(actionLabel(d, qs), 'Next question');
	back(d);
	assert.equal(d.step, 0);
	pick(d, qs, 0);
	next(d, qs);
	next(d, qs);
	next(d, qs);
	assert.equal(d.step, 2);
	assert.equal(actionLabel(d, qs), 'Submit answers');
	back(d);
	back(d);
	assert.deepEqual(d.picks[0], ['Red']);
	assert.equal(actionLabel(newDraft(1), qs.slice(0, 1)), 'Submit answer');
});

test('keys 1 to 9 pick, held keys and shortcuts do not', () => {
	assert.equal(digit({ key: '1' }), 0);
	assert.equal(digit({ key: '9' }), 8);
	assert.equal(digit({ key: '0' }), null);
	assert.equal(digit({ key: 'a' }), null);
	assert.equal(digit({ key: '2', repeat: true }), null);
	assert.equal(digit({ key: '2', metaKey: true }), null);
	assert.equal(digit({ key: '2', ctrlKey: true }), null);
});

test('a stored draft comes back only if it still fits', () => {
	const d = restoreDraft({ step: 1, picks: [['Teal'], ['Flat', 'Gone'], []], text: ['', 'x', ''] }, qs);
	assert.deepEqual(d, { step: 1, picks: [['Teal'], ['Flat'], []], text: ['', 'x', ''] });
	assert.deepEqual(restoreDraft({ step: 9, picks: [[], [], []], text: ['', '', ''] }, qs).step, 2);
	assert.deepEqual(restoreDraft({ step: 0, picks: [[]], text: [''] }, qs), newDraft(3));
	assert.deepEqual(restoreDraft('junk', qs), newDraft(3));
	assert.deepEqual(restoreDraft(null, qs), newDraft(3));
});

test('the folded record says what happened', () => {
	assert.equal(outcomeText('approved', qs, ['Teal', 'Flat, Outline', '']), 'Answered: Colour → Teal · Style → Flat, Outline · Anything else? → no answer');
	assert.equal(outcomeText('approved', qs, null), 'Answered');
	assert.equal(outcomeText('denied', qs, null), 'Dismissed');
	assert.equal(outcomeText('expired', qs, null), 'Nobody answered in time');
	assert.equal(outcomeText('cancelled', qs, null), 'Not answered: the run ended');
	assert.equal(answeredLine(qs.slice(0, 1), ['Red']), 'Colour → Red');
});

test('placeholder and time left', () => {
	assert.equal(placeholder(qs[0]), 'Type your own answer, or leave this blank to use the selected option');
	assert.equal(placeholder(qs[2]), 'Type your answer');
	assert.equal(placeholder(qs[0], true), 'Or type your own answer');
	const now = Date.parse('2026-01-01T00:00:00Z');
	assert.equal(timeLeft('2026-01-01T00:11:30Z', now), '12 min left');
	assert.equal(timeLeft('2026-01-01T00:00:40Z', now), '40 s left');
	assert.equal(timeLeft('2025-12-31T00:00:00Z', now), '0 s left');
});
