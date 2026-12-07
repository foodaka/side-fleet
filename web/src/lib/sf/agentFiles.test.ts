import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
	FALLBACK_QUESTIONS,
	NEW_PROJECT_QUESTIONS,
	canOpenPr,
	newProjectTask,
	parseSurvey,
	prStep,
	slug,
	surveyTask,
	treePreview,
	writeTask
} from './agentFiles.ts';

describe('slug', () => {
	it('lowercases, squeezes dashes and trims symbols', () => {
		assert.equal(slug('My App!'), 'my-app');
		assert.equal(slug('  Hello___World--2026  '), 'hello-world-2026');
		assert.equal(slug('side-fleet'), 'side-fleet');
	});

	it('falls back to project when empty', () => {
		assert.equal(slug(''), 'project');
		assert.equal(slug('!!! --- ???'), 'project');
	});
});

describe('treePreview', () => {
	it('lists the expected preview paths with the slugged project page', () => {
		assert.deepEqual(treePreview('My App!'), [
			'AGENTS.md',
			'CLAUDE.md',
			'brain/me.md',
			'brain/voice.md',
			'brain/facts.md',
			'brain/projects/my-app.md',
			'briefs/'
		]);
	});
});

describe('newProjectTask', () => {
	it('carries every answer, omits skipped answers, and states never-overwrite and git rules', () => {
		const task = newProjectTask(
			{
				what: 'Invoicing tool for solo consultants',
				audience: '   ',
				me: 'Sam, independent developer',
				never_do: 'Never push to main or touch production'
			},
			{ project: 'Invoice Kit', slug: 'invoice-kit', date: '2026-12-07' }
		);

		assert.match(task, /Invoicing tool for solo consultants/);
		assert.match(task, /Sam, independent developer/);
		assert.match(task, /Never push to main or touch production/);

		// Skipped / blank answers and their prompts are left out.
		assert.doesNotMatch(task, /Who is it for\?/);
		assert.doesNotMatch(task, /Words or phrases you never want/);

		// Never-overwrite rule, CLAUDE.md exception, no inventing, no git commit/push.
		assert.match(task, /Never overwrite/i);
		assert.match(task, /@AGENTS\.md/);
		assert.match(task, /Do not invent/i);
		assert.match(task, /git commit/i);
		assert.match(task, /brain\/projects\/invoice-kit\.md/);
		assert.match(task, /briefs\/TEMPLATE\.md/);
		assert.doesNotMatch(task, /first-brief\.md/);
	});

	it('includes the first brief path and text when given', () => {
		const task = newProjectTask(
			{ what: 'CLI tool' },
			{
				project: 'Clip',
				slug: 'clip',
				date: '2026-12-07',
				firstBrief: 'Add a --json flag to the status command'
			}
		);

		assert.match(task, /briefs\/2026-12-07-first-brief\.md/);
		assert.match(task, /Add a --json flag to the status command/);
		// Its own task does the work; this one only saves it.
		assert.match(task, /Don’t start on the work/);
	});

	it('says where each answer goes, and quotes it so its own headings stay out of the task', () => {
		const task = newProjectTask(
			{ never_do: '## Rules\nPush to main' },
			{ project: 'Clip', slug: 'clip', date: '2026-12-07' }
		);

		assert.match(task, /> ## Rules\n> Push to main\n\nGoes in: `## Things I never want`/);
	});

	it('has 10 new-project questions and 4 fallback questions', () => {
		assert.equal(NEW_PROJECT_QUESTIONS.length, 10);
		assert.equal(FALLBACK_QUESTIONS.length, 4);
	});
});

describe('surveyTask', () => {
	it('is read-only and specifies the fenced json output shape', () => {
		const task = surveyTask();
		assert.match(task, /read-only/i);
		assert.match(task, /last 50 git commits/i);
		assert.match(task, /```json/);
		assert.match(task, /"summary"/);
		assert.match(task, /"found"/);
		assert.match(task, /"conflicts"/);
		assert.match(task, /"questions"/);
	});
});

describe('writeTask', () => {
	it('includes answered questions, omits skipped ones, and requires citations and Conflicts section', () => {
		const task = writeTask(
			{
				audience: 'Internal engineering team',
				focus: '',
				never_do: 'Never touch prod billing tables'
			},
			{ project: 'Sidefleet', slug: 'sidefleet', date: '2026-12-07' }
		);

		assert.match(task, /Internal engineering team/);
		assert.match(task, /Never touch prod billing tables/);
		assert.doesNotMatch(task, /What’s the current focus/);

		assert.match(task, /Never overwrite/i);
		assert.match(task, /@AGENTS\.md/);
		assert.match(task, /\[README\.md\]/);
		assert.match(task, /\[you, 2026-12-07\]/);
		assert.match(task, /## Conflicts/);
		assert.match(task, /brain\/decisions\.md/);
		assert.match(task, /Do not invent/i);
		assert.match(task, /git commit/i);
	});

	it('gives the same starting files as a new project, and the conflicts the survey found', () => {
		const opts = { project: 'Clip', slug: 'clip', date: '2026-12-07' };
		const files = (task: string) => task.match(/### `[^`]+`\n\n```markdown\n[\s\S]*?\n```/g);
		const task = writeTask({}, { ...opts, conflicts: ['README.md says npm test, ci.yml runs pnpm test'] });

		assert.equal(files(task)?.length, 12);
		assert.deepEqual(files(task), files(newProjectTask({}, opts)));
		assert.match(task, /## Conflicts you found\n\n- README\.md says npm test/);
	});
});

describe('prStep', () => {
	const run = (id: string, status: string, kind = 'agent') => ({ id, status, kind });

	it('opens once the run succeeded and the thread is idle', () => {
		assert.equal(prStep([run('a', 'succeeded')], 'a'), 'open');
		assert.equal(prStep([run('a', 'running')], 'a'), 'wait');
		// The follow-up that writes the files, behind a survey that's done.
		assert.equal(prStep([run('a', 'succeeded'), run('b', 'queued')], 'b'), 'wait');
		assert.equal(prStep([run('a', 'succeeded'), run('b', 'succeeded')], 'b'), 'open');
		// They replied since.
		assert.equal(prStep([run('a', 'succeeded'), run('b', 'running')], 'a'), 'wait');
	});

	it('never asks twice, or for a run that did not succeed', () => {
		assert.equal(prStep([run('a', 'succeeded'), run('p', 'queued', 'pr')], 'a'), 'drop');
		assert.equal(prStep([run('a', 'succeeded'), run('p', 'failed', 'pr')], 'a'), 'drop');
		assert.equal(prStep([run('a', 'failed')], 'a'), 'drop');
		assert.equal(prStep([run('a', 'stopped')], 'a'), 'drop');
		assert.equal(prStep([run('a', 'succeeded')], 'gone'), 'drop');
	});
});

describe('parseSurvey', () => {
	it('parses the last fenced json block', () => {
		const reply = [
			'First an example snippet:',
			'```json',
			'{"summary": "wrong one", "found": [], "conflicts": [], "questions": ["Old?"]}',
			'```',
			'Here is the real result:',
			'```json',
			JSON.stringify({
				summary: 'A SvelteKit web app with a Rust server.',
				found: ['Uses pnpm in web/', 'Rust workspace in crates/'],
				conflicts: ['README says npm test, CI runs pnpm check'],
				questions: [
					'Who uses this day to day?',
					'What tone should docs use?',
					'What should agents avoid touching?'
				]
			}),
			'```'
		].join('\n');

		const res = parseSurvey(reply);
		assert.equal(res.fallback, false);
		assert.equal(res.summary, 'A SvelteKit web app with a Rust server.');
		assert.deepEqual(res.found, ['Uses pnpm in web/', 'Rust workspace in crates/']);
		assert.deepEqual(res.conflicts, ['README says npm test, CI runs pnpm check']);
		assert.equal(res.questions.length, 3);
		assert.equal(res.questions[0].question, 'Who uses this day to day?');
	});

	it('pads with fallback questions when fewer than 3 are returned', () => {
		const reply = '```json\n' + JSON.stringify({
			summary: 'Small library',
			found: ['Has Cargo.toml'],
			conflicts: [],
			questions: ['Who is the target user?']
		}) + '\n```';

		const res = parseSurvey(reply);
		assert.equal(res.fallback, false);
		assert.equal(res.questions.length, 3);
		assert.equal(res.questions[0].question, 'Who is the target user?');
		assert.equal(res.questions[1].question, FALLBACK_QUESTIONS[0].question);
		assert.equal(res.questions[2].question, FALLBACK_QUESTIONS[1].question);
	});

	it('cuts questions at 5 when more than 5 are returned', () => {
		const reply = '```json\n' + JSON.stringify({
			summary: 'Big repo',
			found: [],
			conflicts: [],
			questions: ['Q1?', 'Q2?', 'Q3?', 'Q4?', 'Q5?', 'Q6?', 'Q7?']
		}) + '\n```';

		const res = parseSurvey(reply);
		assert.equal(res.fallback, false);
		assert.equal(res.questions.length, 5);
		assert.deepEqual(
			res.questions.map((q) => q.question),
			['Q1?', 'Q2?', 'Q3?', 'Q4?', 'Q5?']
		);
	});

	it('falls back when there is no fenced json block or when json is broken', () => {
		for (const input of [
			'Just plain prose with no json block.',
			'```json\n{ not valid json\n```',
			'```json\n[1, 2, 3]\n```',
			'```json\n{"unrelated": true}\n```'
		]) {
			const res = parseSurvey(input);
			assert.equal(res.fallback, true);
			assert.equal(res.summary, '');
			assert.deepEqual(res.found, []);
			assert.deepEqual(res.conflicts, []);
			assert.equal(res.questions.length, 4);
			assert.deepEqual(res.questions, [...FALLBACK_QUESTIONS]);
		}
	});
});

describe('canOpenPr', () => {
	it('returns true for host.tld/owner/name identities', () => {
		assert.equal(canOpenPr('github.com/foodaka/side-fleet'), true);
		assert.equal(canOpenPr('gitlab.example.com/group/sub/repo'), true);
		assert.equal(canOpenPr('git.internal.co:2222/owner/app.web'), true);
	});

	it('returns false for local folder names and invalid strings', () => {
		assert.equal(canOpenPr('my-app'), false);
		assert.equal(canOpenPr('owner/name'), false);
		assert.equal(canOpenPr('github.com/only-owner'), false);
		assert.equal(canOpenPr('localhost/owner/name'), false);
		assert.equal(canOpenPr('https://github.com/owner/name'), false);
		assert.equal(canOpenPr('github.com/owner/..'), false);
		assert.equal(canOpenPr(''), false);
		assert.equal(canOpenPr(null), false);
		assert.equal(canOpenPr(undefined), false);
	});
});
