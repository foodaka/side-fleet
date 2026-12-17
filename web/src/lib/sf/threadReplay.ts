import type { Run } from './types';

export const isTerminalStatus = (status: string): boolean => status !== 'queued' && status !== 'running';

/**
 * Resolve a run's status on a `status` event without regressing backwards during history replay.
 * Terminal runs stay terminal; a running run doesn't flash back to `queued` unless it was
 * explicitly re-queued because its agent signed out.
 */
export function nextRunStatus(current: Run['status'], incoming: Run['status'], reason?: string): Run['status'] {
	if (isTerminalStatus(current) && !isTerminalStatus(incoming)) return current;
	if (current === 'running' && incoming === 'queued' && reason !== 'signed out') return current;
	return incoming;
}

/**
 * Whether a `status` event means the run lost the session it had reported: the server forgets it
 * when a signed-out agent or a usage limit puts the run back in the queue.
 */
export function dropsSession(incoming: Run['status'], reason?: string): boolean {
	return incoming === 'queued' && (reason === 'signed out' || reason === 'usage limit');
}

/**
 * After replaying stored history off-screen, reconcile a run's replayed status against the
 * authoritative snapshot from `/thread` (for example if `/thread/events` read the database
 * milliseconds before a status transition committed).
 */
export function reconcileLoadedRun(snapshot: Run, replayed: Run): { terminal: boolean } {
	if (isTerminalStatus(snapshot.status) || isTerminalStatus(replayed.status)) {
		if (!isTerminalStatus(replayed.status)) replayed.status = snapshot.status;
		return { terminal: true };
	}
	if (snapshot.status === 'running' && replayed.status === 'queued') {
		replayed.status = snapshot.status;
		replayed.worker_id ??= snapshot.worker_id;
		replayed.started_at ??= snapshot.started_at;
	}
	return { terminal: false };
}

/** Run async work over `items` with at most `limit` in flight at once. */
export async function mapLimit<T>(items: readonly T[], limit: number, fn: (item: T) => Promise<void>): Promise<void> {
	if (!items.length) return;
	let next = 0;
	const workers = Array.from({ length: Math.min(limit, items.length) }, async () => {
		while (next < items.length) {
			const i = next++;
			await fn(items[i]);
		}
	});
	await Promise.all(workers);
}
