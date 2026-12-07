import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
	activeBriefCount,
	BRIEF_ADD_CMD,
	BRIEF_GROUP_LABELS,
	BRIEF_GROUP_ORDER,
	BRIEF_QUEUE_CMD,
	briefAddCommand,
	briefFileName,
	briefGroupLabel,
	briefGroupOf,
	briefPrLabel,
	briefsHref,
	briefTitle,
	briefTitleFromPath,
	emptyBriefsCopy,
	emptyBriefsText,
	groupBriefs,
	groupBriefsByProject,
	repoFromUrl,
	runDisplayTitle,
	type BriefItem
} from './briefs.ts';

function row(overrides: Partial<BriefItem> = {}): BriefItem {
	return {
		repo: 'github.com/foodaka/side-fleet',
		path: 'briefs/2026-12-07-fix-login.md',
		title: 'Fix the login redirect',
		sha256: 'abc123',
		run_id: 'run-1',
		state: 'queued',
		agent: 'claude',
		model: 'sonnet',
		worker_id: 'mac-mini',
		created_at: '2026-12-07T09:00:00Z',
		finished_at: null,
		pr: null,
		...overrides
	};
}

describe('briefGroupOf', () => {
	it('places running and queued briefs in Running and Queued', () => {
		assert.equal(briefGroupOf({ state: 'running', pr: null }), 'running');
		assert.equal(briefGroupOf({ state: 'queued', pr: null }), 'queued');
		// Even if an earlier PR was merged, a newly queued or running task is active.
		assert.equal(briefGroupOf({ state: 'running', pr: { url: 'https://github.com/o/r/pull/1', state: 'merged' } }), 'running');
		assert.equal(briefGroupOf({ state: 'queued', pr: { url: 'https://github.com/o/r/pull/1', state: 'merged' } }), 'queued');
	});

	it('places succeeded briefs without a merged PR in Ready', () => {
		assert.equal(briefGroupOf({ state: 'succeeded', pr: null }), 'ready');
		assert.equal(briefGroupOf({ state: 'succeeded', pr: { url: 'https://github.com/o/r/pull/2', state: 'open' } }), 'ready');
		assert.equal(briefGroupOf({ state: 'succeeded', pr: { url: 'https://github.com/o/r/pull/3', state: 'closed' } }), 'ready');
	});

	it('places failed and stopped briefs in Failed', () => {
		assert.equal(briefGroupOf({ state: 'failed', pr: null }), 'failed');
		assert.equal(briefGroupOf({ state: 'stopped', pr: null }), 'failed');
		assert.equal(briefGroupOf({ state: 'failed', pr: { url: 'https://github.com/o/r/pull/4', state: 'open' } }), 'failed');
	});

	it('places merged PR briefs in Done, even if the run failed or stopped', () => {
		assert.equal(briefGroupOf({ state: 'succeeded', pr: { url: 'https://github.com/o/r/pull/5', state: 'merged' } }), 'done');
		assert.equal(briefGroupOf({ state: 'failed', pr: { url: 'https://github.com/o/r/pull/6', state: 'merged' } }), 'done');
		assert.equal(briefGroupOf({ state: 'stopped', pr: { url: 'https://github.com/o/r/pull/7', state: 'merged' } }), 'done');
	});
});

describe('labels and names', () => {
	it('returns the five group labels in order', () => {
		assert.deepEqual(
			BRIEF_GROUP_ORDER.map((id) => briefGroupLabel(id)),
			['Running', 'Queued', 'Ready', 'Failed', 'Done']
		);
		assert.equal(BRIEF_GROUP_LABELS.ready, 'Ready');
	});

	it('formats PR state labels including drafts', () => {
		assert.equal(briefPrLabel(null), '');
		assert.equal(briefPrLabel(undefined), '');
		assert.equal(briefPrLabel({ state: 'open' }), 'Open');
		assert.equal(briefPrLabel({ state: 'open', draft: true }), 'Draft');
		assert.equal(briefPrLabel({ state: 'open', draft: null }), 'Open');
		assert.equal(briefPrLabel({ state: 'merged' }), 'Merged');
		assert.equal(briefPrLabel({ state: 'closed' }), 'Closed');
	});

	it('extracts file names and fallback titles from paths', () => {
		assert.equal(briefFileName('briefs/2026-12-07-fix-login.md'), '2026-12-07-fix-login.md');
		assert.equal(briefFileName('2026-12-07-fix-login.md'), '2026-12-07-fix-login.md');
		assert.equal(briefFileName(''), '');
		assert.equal(briefTitleFromPath('briefs/2026-12-07-fix-login.md'), 'fix-login');
		assert.equal(briefTitleFromPath('briefs/no-date.md'), 'no-date');
		assert.equal(briefTitle(row({ title: '  Custom title  ' })), 'Custom title');
		assert.equal(briefTitle(row({ title: '' })), 'fix-login');
		assert.equal(briefTitle(row({ title: undefined })), 'fix-login');
	});

	it('prefers brief title over raw task text when present', () => {
		assert.equal(runDisplayTitle({ task: 'Work on the brief in briefs/a.md', brief: { title: 'Fix login' } }), 'Fix login');
		assert.equal(runDisplayTitle({ task: 'Work on the brief in briefs/a.md', brief: { title: '  ' } }), 'Work on the brief in briefs/a.md');
		assert.equal(runDisplayTitle({ task: 'Plain task', brief: null }), 'Plain task');
		assert.equal(runDisplayTitle({ task: 'Plain task' }), 'Plain task');
	});
});

describe('empty state command', () => {
	it('provides the spec empty-state sentence and commands', () => {
		assert.equal(BRIEF_ADD_CMD, 'sidefleet brief add "<title>"');
		assert.equal(BRIEF_QUEUE_CMD, 'sidefleet brief queue');
		assert.equal(briefAddCommand('Fix the login redirect'), 'sidefleet brief add "Fix the login redirect"');
		assert.equal(
			emptyBriefsText(),
			'No briefs yet. Write one with `sidefleet brief add "<title>"`, then run `sidefleet brief queue`.'
		);
		const parts = emptyBriefsCopy();
		assert.equal(parts.add, BRIEF_ADD_CMD);
		assert.equal(parts.queue, BRIEF_QUEUE_CMD);
	});
});

describe('grouping and counts', () => {
	it('counts only running and queued briefs as active', () => {
		const list = [
			row({ run_id: '1', state: 'running' }),
			row({ run_id: '2', state: 'queued' }),
			row({ run_id: '3', state: 'succeeded' }),
			row({ run_id: '4', state: 'failed' }),
			row({ run_id: '5', state: 'stopped' }),
			row({ run_id: '6', state: 'succeeded', pr: { url: 'https://github.com/o/r/pull/1', state: 'merged' } })
		];
		assert.equal(activeBriefCount(list), 2);
	});

	it('groups into the five buckets in order, omits empty ones, and sorts newest first', () => {
		const list = [
			row({ run_id: 'done-1', path: 'briefs/a.md', state: 'succeeded', created_at: '2026-12-01T10:00:00Z', pr: { url: 'u', state: 'merged' } }),
			row({ run_id: 'fail-old', path: 'briefs/b.md', state: 'failed', created_at: '2026-12-02T10:00:00Z' }),
			row({ run_id: 'stop-new', path: 'briefs/c.md', state: 'stopped', created_at: '2026-12-05T10:00:00Z' }),
			row({ run_id: 'run-1', path: 'briefs/d.md', state: 'running', created_at: '2026-12-07T08:00:00Z' }),
			row({ run_id: 'ready-1', path: 'briefs/e.md', state: 'succeeded', created_at: '2026-12-06T10:00:00Z', pr: { url: 'u', state: 'open' } })
		];
		const groups = groupBriefs(list);
		assert.deepEqual(
			groups.map((g) => g.id),
			['running', 'ready', 'failed', 'done']
		);
		assert.deepEqual(
			groups.find((g) => g.id === 'failed')?.items.map((r) => r.run_id),
			['stop-new', 'fail-old']
		);
	});

	it('groups by project with most recently active project first', () => {
		const list = [
			row({ repo: 'github.com/acme/older', path: 'briefs/1.md', run_id: '1', state: 'succeeded', created_at: '2026-12-01T10:00:00Z', finished_at: '2026-12-01T11:00:00Z' }),
			row({ repo: 'github.com/acme/newer', path: 'briefs/2.md', run_id: '2', state: 'queued', created_at: '2026-12-07T08:00:00Z' }),
			row({ repo: 'github.com/acme/newer', path: 'briefs/3.md', run_id: '3', state: 'running', created_at: '2026-12-07T09:00:00Z' })
		];
		const projects = groupBriefsByProject(list);
		assert.deepEqual(
			projects.map((p) => p.repo),
			['github.com/acme/newer', 'github.com/acme/older']
		);
		assert.equal(projects[0].total, 2);
		assert.equal(projects[0].active, 2);
		assert.deepEqual(
			projects[0].groups.map((g) => g.id),
			['running', 'queued']
		);
		assert.equal(projects[1].total, 1);
		assert.equal(projects[1].active, 0);
	});
});

describe('URL helpers', () => {
	it('builds and parses repo filter URLs', () => {
		assert.equal(briefsHref(), '#/briefs');
		assert.equal(briefsHref(''), '#/briefs');
		const href = briefsHref('github.com/foodaka/side-fleet');
		assert.equal(href, '#/briefs?repo=github.com%2Ffoodaka%2Fside-fleet');
		assert.equal(repoFromUrl(href), 'github.com/foodaka/side-fleet');
		assert.equal(repoFromUrl('#/briefs'), '');
		assert.equal(repoFromUrl('#/briefs', '?repo=acme%2Fapp'), 'acme/app');
	});
});
