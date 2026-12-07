// Pure helpers for the briefs backlog: grouping, labels, file names and empty-state commands.
// Kept free of imports so `node --test` can run `briefs.test.ts` straight against it.

export type BriefGroupId = 'running' | 'queued' | 'ready' | 'failed' | 'done';

/** Structural shape of a brief row from `GET /v1/briefs` (mirrors `BriefRow` in `types.ts`). */
export interface BriefItem {
	repo: string;
	path: string;
	title?: string | null;
	sha256?: string | null;
	run_id: string;
	state: string;
	agent?: string | null;
	model?: string | null;
	worker_id?: string | null;
	created_at: string;
	finished_at?: string | null;
	pr?: { url: string; state: string; number?: number | null; draft?: boolean | null } | null;
}

export interface BriefGroup<T extends BriefItem = BriefItem> {
	id: BriefGroupId;
	label: string;
	items: T[];
}

export interface ProjectBriefs<T extends BriefItem = BriefItem> {
	repo: string;
	total: number;
	active: number;
	latest: string;
	groups: BriefGroup<T>[];
}

/** Order the five groups appear in under each project. */
export const BRIEF_GROUP_ORDER: readonly BriefGroupId[] = ['running', 'queued', 'ready', 'failed', 'done'];

/** Group headings, sentence case. */
export const BRIEF_GROUP_LABELS: Record<BriefGroupId, string> = {
	running: 'Running',
	queued: 'Queued',
	ready: 'Ready',
	failed: 'Failed',
	done: 'Done'
};

/** Short labels for a pull request's state. */
export const PR_STATE_LABELS: Record<string, string> = {
	open: 'Open',
	merged: 'Merged',
	closed: 'Closed'
};

/** Commands shown when there are no briefs yet. */
export const BRIEF_ADD_CMD = 'sidefleet brief add "<title>"';
export const BRIEF_QUEUE_CMD = 'sidefleet brief queue';

/** Build the `brief add` command for a title (defaults to the placeholder). */
export function briefAddCommand(title = '<title>'): string {
	return `sidefleet brief add "${title}"`;
}

/** Pieces of the empty-state sentence, so the UI can style the two commands in monospace. */
export function emptyBriefsCopy(): { beforeAdd: string; add: string; between: string; queue: string; after: string } {
	return {
		beforeAdd: 'No briefs yet. Write one with ',
		add: BRIEF_ADD_CMD,
		between: ', then run ',
		queue: BRIEF_QUEUE_CMD,
		after: '.'
	};
}

/** Full empty-state sentence in plain text. */
export function emptyBriefsText(): string {
	const c = emptyBriefsCopy();
	return `${c.beforeAdd}\`${c.add}\`${c.between}\`${c.queue}\`${c.after}`;
}

/** Which of the five groups a brief belongs to. */
export function briefGroupOf(row: Pick<BriefItem, 'state' | 'pr'>): BriefGroupId {
	if (row.state === 'running') return 'running';
	if (row.state === 'queued') return 'queued';
	if (row.pr?.state === 'merged') return 'done';
	if (row.state === 'succeeded') return 'ready';
	return 'failed';
}

/** Heading for a group id. */
export function briefGroupLabel(id: BriefGroupId): string {
	return BRIEF_GROUP_LABELS[id];
}

/** Short label for a row's PR state (`Draft`, `Open`, `Merged`, `Closed`). */
export function briefPrLabel(pr: { state: string; draft?: boolean | null } | null | undefined): string {
	if (!pr) return '';
	if (pr.state === 'open' && pr.draft) return 'Draft';
	return PR_STATE_LABELS[pr.state] ?? pr.state;
}

/** Just the file name from a brief path (`briefs/2026-12-07-fix-login.md` -> `2026-12-07-fix-login.md`). */
export function briefFileName(path: string | null | undefined): string {
	if (!path) return '';
	const parts = path.split('/').filter(Boolean);
	return parts[parts.length - 1] ?? path;
}

/** Fallback title from a brief path when `title` is absent: drop folder, date prefix and `.md`. */
export function briefTitleFromPath(path: string | null | undefined): string {
	const name = briefFileName(path);
	if (!name) return '';
	const stripped = name.replace(/^\d{4}-\d{2}-\d{2}-/, '').replace(/\.md$/i, '');
	return stripped || name.replace(/\.md$/i, '');
}

/** Title to show for a brief row: its explicit title, else derived from its path. */
export function briefTitle(row: Pick<BriefItem, 'path' | 'title'>): string {
	const t = row.title?.trim();
	return t || briefTitleFromPath(row.path) || row.path;
}

/** Display title for a run: its brief title when present, else the task text. */
export function runDisplayTitle(run: { task: string; brief?: { title?: string | null } | null }): string {
	return run.brief?.title?.trim() || run.task;
}

/** How many briefs are running or queued (for the sidebar count). */
export function activeBriefCount(rows: readonly Pick<BriefItem, 'state'>[]): number {
	let n = 0;
	for (const r of rows) {
		if (r.state === 'running' || r.state === 'queued') n++;
	}
	return n;
}

/** Group briefs into the five buckets in order, omitting empty groups; newest first inside each group. */
export function groupBriefs<T extends BriefItem>(rows: readonly T[]): BriefGroup<T>[] {
	const buckets: Record<BriefGroupId, T[]> = {
		running: [],
		queued: [],
		ready: [],
		failed: [],
		done: []
	};
	for (const r of rows) buckets[briefGroupOf(r)].push(r);
	const out: BriefGroup<T>[] = [];
	for (const id of BRIEF_GROUP_ORDER) {
		const items = buckets[id];
		if (!items.length) continue;
		items.sort((a, b) => b.created_at.localeCompare(a.created_at));
		out.push({ id, label: BRIEF_GROUP_LABELS[id], items });
	}
	return out;
}

/** Group briefs by project (`repo`), then into the five groups inside each project. Most recently active first. */
export function groupBriefsByProject<T extends BriefItem>(rows: readonly T[]): ProjectBriefs<T>[] {
	const byRepo = new Map<string, T[]>();
	for (const r of rows) {
		const list = byRepo.get(r.repo);
		if (list) list.push(r);
		else byRepo.set(r.repo, [r]);
	}
	const out: ProjectBriefs<T>[] = [];
	for (const [repo, list] of byRepo) {
		let latest = '';
		for (const r of list) {
			const t = r.finished_at || r.created_at;
			if (t > latest) latest = t;
		}
		out.push({
			repo,
			total: list.length,
			active: activeBriefCount(list),
			latest,
			groups: groupBriefs(list)
		});
	}
	return out.sort((a, b) => b.latest.localeCompare(a.latest) || a.repo.localeCompare(b.repo));
}

/** Link to the Briefs page, optionally filtered to one repo. */
export function briefsHref(repo?: string | null): string {
	return repo ? `#/briefs?repo=${encodeURIComponent(repo)}` : '#/briefs';
}

/** Read the `?repo=` filter from a hash URL (`#/briefs?repo=...`) or regular search string. */
export function repoFromUrl(hash: string, search = ''): string {
	const raw = hash.replace(/^#/, '');
	const q = raw.indexOf('?');
	if (q >= 0) {
		const v = new URLSearchParams(raw.slice(q + 1)).get('repo');
		if (v) return v;
	}
	if (search) {
		const v = new URLSearchParams(search).get('repo');
		if (v) return v;
	}
	return '';
}
