import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { dropsSession, isTerminalStatus, mapLimit, nextRunStatus, reconcileLoadedRun } from './threadReplay.ts';
import type { Run } from './types.ts';

function makeRun(overrides: Partial<Run> = {}): Run {
	return {
		id: 'run-1',
		parent_id: null,
		kind: 'agent',
		task: 'Do work',
		agent: 'claude',
		model: 'claude-sonnet-5-5',
		effort: null,
		repo: 'github.com/acme/app',
		permission_mode: null,
		isolation: 'worktree',
		pinned_worker_id: null,
		failover: false,
		resume_from_branch: null,
		moved_from: null,
		status: 'queued',
		worker_id: null,
		stop_requested: false,
		session_id: null,
		resume_session_id: null,
		restore_to: null,
		forked_from: null,
		fork_commit: null,
		created_at: '2026-12-08T10:00:00Z',
		started_at: null,
		finished_at: null,
		result: null,
		...overrides
	};
}

describe('isTerminalStatus', () => {
	it('distinguishes terminal from live statuses', () => {
		assert.equal(isTerminalStatus('queued'), false);
		assert.equal(isTerminalStatus('running'), false);
		assert.equal(isTerminalStatus('succeeded'), true);
		assert.equal(isTerminalStatus('failed'), true);
		assert.equal(isTerminalStatus('stopped'), true);
	});
});

describe('nextRunStatus', () => {
	it('never regresses a terminal run back to queued or running during replay', () => {
		for (const terminal of ['succeeded', 'failed', 'stopped'] as const) {
			assert.equal(nextRunStatus(terminal, 'queued'), terminal);
			assert.equal(nextRunStatus(terminal, 'running'), terminal);
			assert.equal(nextRunStatus(terminal, 'queued', 'signed out'), terminal);
			assert.equal(nextRunStatus(terminal, terminal), terminal);
		}
	});

	it('does not flash a running run back to queued on historical queued events', () => {
		assert.equal(nextRunStatus('running', 'queued'), 'running');
		assert.equal(nextRunStatus('running', 'running'), 'running');
		assert.equal(nextRunStatus('running', 'succeeded'), 'succeeded');
		assert.equal(nextRunStatus('running', 'failed'), 'failed');
		assert.equal(nextRunStatus('running', 'stopped'), 'stopped');
	});

	it('allows a running run to return to queued when explicitly signed out', () => {
		assert.equal(nextRunStatus('running', 'queued', 'signed out'), 'queued');
	});

	it('allows normal forward transitions from queued', () => {
		assert.equal(nextRunStatus('queued', 'running'), 'running');
		assert.equal(nextRunStatus('queued', 'stopped'), 'stopped');
	});
});

describe('dropsSession', () => {
	it('forgets the session when the run goes back in the queue to start over', () => {
		assert.equal(dropsSession('queued', 'signed out'), true);
		assert.equal(dropsSession('queued', 'usage limit'), true);
	});

	it('keeps it otherwise', () => {
		assert.equal(dropsSession('queued'), false);
		assert.equal(dropsSession('running'), false);
		assert.equal(dropsSession('failed', 'worker restarted'), false);
	});
});

describe('reconcileLoadedRun', () => {
	it('keeps terminal status from snapshot if replay missed the terminal event', () => {
		const snapshot = makeRun({ status: 'succeeded' });
		const replayed = makeRun({ status: 'running' });
		const res = reconcileLoadedRun(snapshot, replayed);
		assert.equal(res.terminal, true);
		assert.equal(replayed.status, 'succeeded');
	});

	it('accepts a newer terminal status discovered during event replay', () => {
		const snapshot = makeRun({ status: 'running' });
		const replayed = makeRun({ status: 'succeeded' });
		const res = reconcileLoadedRun(snapshot, replayed);
		assert.equal(res.terminal, true);
		assert.equal(replayed.status, 'succeeded');
	});

	it('keeps running status from snapshot if batch events lagged behind claim', () => {
		const snapshot = makeRun({ status: 'running', worker_id: 'move37', started_at: '2026-12-08T10:01:00Z' });
		const replayed = makeRun({ status: 'queued', worker_id: null, started_at: null });
		const res = reconcileLoadedRun(snapshot, replayed);
		assert.equal(res.terminal, false);
		assert.equal(replayed.status, 'running');
		assert.equal(replayed.worker_id, 'move37');
		assert.equal(replayed.started_at, '2026-12-08T10:01:00Z');
	});
});

describe('mapLimit', () => {
	it('caps concurrency and processes every item', async () => {
		let active = 0;
		let peak = 0;
		const seen: number[] = [];
		await mapLimit([1, 2, 3, 4, 5, 6, 7, 8], 3, async (n) => {
			active++;
			peak = Math.max(peak, active);
			await new Promise((r) => setTimeout(r, 5));
			seen.push(n);
			active--;
		});
		assert.ok(peak <= 3, `peak concurrency ${peak} exceeded limit 3`);
		assert.deepEqual(seen.sort((a, b) => a - b), [1, 2, 3, 4, 5, 6, 7, 8]);
	});

	it('handles empty arrays', async () => {
		await mapLimit([], 4, async () => {
			throw new Error('should not run');
		});
	});
});
