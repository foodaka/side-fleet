// What the repo menu lists, and in what order. Kept free of Svelte so it can be tested on its own;
// the Mac app has a port of it in SidefleetKit/Format/RepoSearch.swift.

export type RepoSection = 'recent' | 'pinned' | 'all' | 'other' | 'matches';

export interface RepoRow {
	repo: string;
	section: RepoSection;
}

export interface RepoMenuInput {
	/** Every repo the menu can offer, as keys (`host/owner/repo` or a folder name). */
	repos: string[];
	/** The repos you pinned (the ones you chose to work on). */
	pinned: ReadonlySet<string>;
	/** Repos you started tasks in, newest first. */
	recent: string[];
	/** What was typed in the search box. */
	query: string;
	/** The repo chosen now: always listed, with the recent ones if nothing else lists it. */
	current?: string;
	/** The readable name of a repo (`owner/repo`). */
	label: (repo: string) => string;
	/** Other names to search a repo by, like each machine's folder name for it. */
	aliases?: (repo: string) => string[];
}

/** How many recent repos sit above the pinned ones. */
export const RECENT = 3;

/** What was typed, as lowercase words: a repo must hold every one. */
export function terms(query: string): string[] {
	return query.trim().toLowerCase().split(/\s+/).filter(Boolean);
}

/** Repos of these runs, newest first and each once. */
export function recentRepos(runs: { repo: string; created_at: string }[], limit = RECENT): string[] {
	const out: string[] = [];
	for (const r of [...runs].sort((a, b) => b.created_at.localeCompare(a.created_at))) {
		if (r.repo && !out.includes(r.repo)) out.push(r.repo);
		if (out.length >= limit) break;
	}
	return out;
}

const byLabel = (label: (r: string) => string) => (a: string, b: string) => label(a).localeCompare(label(b));

/**
 * The menu's rows. With nothing typed: up to three recent repos, then the other pinned ones, then
 * the rest (only when nothing is pinned; with pins, search reaches them). Each repo appears once.
 * With a search: every match in one list, names that start with a word you typed first, then the
 * repos you use.
 */
export function repoRows({ repos, pinned, recent, query, label, aliases, current }: RepoMenuInput): RepoRow[] {
	const known = new Set(repos);
	const ts = terms(query);
	if (ts.length) {
		const hay = (r: string) => [label(r), ...(aliases?.(r) ?? [])].join(' ').toLowerCase();
		const name = (r: string) => label(r).toLowerCase().split('/').pop() ?? '';
		const starts = (r: string) => ts.some((t) => name(r).startsWith(t));
		const used = new Set([...pinned, ...recent]);
		return repos
			.filter((r) => ts.every((t) => hay(r).includes(t)))
			.sort(
				(a, b) =>
					Number(!starts(a)) - Number(!starts(b)) ||
					Number(!used.has(a)) - Number(!used.has(b)) ||
					byLabel(label)(a, b)
			)
			.map((repo) => ({ repo, section: 'matches' }));
	}
	const rows: RepoRow[] = [];
	const seen = new Set<string>();
	const add = (repo: string, section: RepoSection) => {
		if (seen.has(repo) || !known.has(repo)) return;
		seen.add(repo);
		rows.push({ repo, section });
	};
	const anyPinned = repos.some((r) => pinned.has(r));
	const shown = (r: string) => recent.slice(0, RECENT).includes(r) || pinned.has(r) || !anyPinned;
	if (current && !shown(current)) add(current, 'recent');
	recent.slice(0, RECENT).forEach((r) => add(r, 'recent'));
	[...pinned].sort(byLabel(label)).forEach((r) => add(r, 'pinned'));
	const rest: RepoSection = rows.length ? 'other' : 'all';
	if (!anyPinned) [...repos].sort(byLabel(label)).forEach((r) => add(r, rest));
	return rows;
}

/** How many repos only a search finds: the ones the list leaves out while nothing is typed. */
export function hiddenCount(input: RepoMenuInput): number {
	if (terms(input.query).length) return 0;
	return input.repos.length - repoRows(input).length;
}

/**
 * A name cut into runs for display: `dim` on the owner part (`acme/`), `mark` where a term matched.
 * Each term marks where it first appears.
 */
export function labelParts(name: string, query: string): { t: string; mark: boolean; dim: boolean }[] {
	const lower = name.toLowerCase();
	const marks = new Array<boolean>(name.length).fill(false);
	for (const t of terms(query)) {
		const i = lower.indexOf(t);
		if (i >= 0) for (let k = i; k < i + t.length; k++) marks[k] = true;
	}
	const owner = name.lastIndexOf('/') + 1;
	const out: { t: string; mark: boolean; dim: boolean }[] = [];
	for (let i = 0; i < name.length; i++) {
		const dim = i < owner;
		const last = out[out.length - 1];
		if (last && last.mark === marks[i] && last.dim === dim) last.t += name[i];
		else out.push({ t: name[i], mark: marks[i], dim });
	}
	return out;
}
