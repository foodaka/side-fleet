// What a batch replay's numbers say in words. Kept free of imports so `node --test`
// can load it directly.

/** The server's count for one model; see `Standing` in benchmark_batches.rs. */
export interface StandingFacts {
	shipped: number;
	judged: number;
	failed: number;
	pending: number;
	left_out: number;
	/** Tasks where the original was judged too, and what each side shipped of them. */
	paired: number;
	paired_shipped: number;
	original_shipped: number;
	cost_tasks: number;
	cost_usd: number;
	original_cost_usd: number;
	time_tasks: number;
	duration_ms: number;
	original_duration_ms: number;
	self_judged: boolean;
	original_self_judged: boolean;
	outcome: 'running' | 'too_few' | 'holds_up' | 'falls_short';
}

const tasks = (n: number) => `${n} task${n === 1 ? '' : 's'}`;

export const OUTCOME_LABEL: Record<StandingFacts['outcome'], string> = {
	running: 'Running',
	too_few: 'Too few to say',
	holds_up: 'Holds up',
	falls_short: 'Falls short'
};

/** The answer in one or two sentences. */
export function answer(s: StandingFacts): string {
	if (s.outcome === 'running') return `${tasks(s.judged)} judged so far, ${s.pending} still going.`;
	if (s.outcome === 'too_few') {
		return s.paired
			? `Only ${tasks(s.paired)} could be judged on both sides. It takes at least 5 for an answer.`
			: 'No task could be judged on both sides, so there is nothing to compare.';
	}
	return `Would have shipped ${s.paired_shipped} of ${tasks(s.paired)}. Your originals shipped ${s.original_shipped}.`;
}

/** `84% cheaper`, `12% more expensive`, or '' when the costs don't compare. */
export function costChange(s: StandingFacts): string {
	if (!s.cost_tasks || s.original_cost_usd <= 0) return '';
	const pct = Math.round((1 - s.cost_usd / s.original_cost_usd) * 100);
	return pct === 0 ? 'Same cost' : pct > 0 ? `${pct}% cheaper` : `${-pct}% more expensive`;
}

/** `1.8x faster`, `2x slower`, or '' without times. */
export function timeChange(s: StandingFacts): string {
	if (!s.time_tasks || s.duration_ms <= 0 || s.original_duration_ms <= 0) return '';
	const r = s.duration_ms / s.original_duration_ms;
	const x = Math.round((r >= 1 ? r : 1 / r) * 10) / 10;
	return x === 1 ? 'Same speed' : `${x}x ${r > 1 ? 'slower' : 'faster'}`;
}

/** What was counted against the model, left out or only partly known; '' when nothing was. */
export function footnote(s: StandingFacts): string {
	const notes: string[] = [];
	if (s.failed) notes.push(`${s.failed} failed to finish and count as not shipped.`);
	if (s.left_out) notes.push(`${s.left_out} left out: not judged on both sides, or not a fair comparison.`);
	// Only what is shown: without any costs or times there is nothing to explain.
	const cost = s.cost_tasks && s.cost_tasks < s.paired ? s.cost_tasks : 0;
	const time = s.time_tasks && s.time_tasks < s.paired ? s.time_tasks : 0;
	if (cost && cost === time) notes.push(`Cost and time cover the ${tasks(cost)} where both sides have them.`);
	else {
		if (cost) notes.push(`Cost covers the ${tasks(cost)} where both sides have one.`);
		if (time) notes.push(`Time covers the ${tasks(time)} where both sides have one.`);
	}
	if (s.self_judged) notes.push('The judge is this same model, so take its verdicts with care.');
	if (s.original_self_judged) notes.push('The judge is the same model that did some of your originals, so it may favour them.');
	return notes.join(' ');
}

interface JudgedEntry {
	status: string;
	review_status?: string;
	review_blind?: boolean;
	judge_matches?: boolean;
	same_start?: boolean;
	verdict?: unknown;
}

/** Why a verdict isn't counted, or '' when it is. Mirrors `outcome` in benchmark_batches.rs. */
export function leftOut(e: JudgedEntry): string {
	if (e.same_start === false) return 'It started from different files than the original.';
	if (!e.verdict) return '';
	if (e.judge_matches === false) return 'Another reviewer judged it, not the judge of this replay.';
	if (!e.review_blind) return 'Its reviewer knew who did the work.';
	return '';
}

/** Best first: an answer before none, then the most shipped, then the cheapest per task. */
export function ranked<S extends StandingFacts>(standings: S[]): S[] {
	const order = { holds_up: 0, falls_short: 1, too_few: 2, running: 3 };
	const rate = (s: S) => (s.paired ? s.paired_shipped / s.paired : 0);
	// Without a cost it can't win on price.
	const cost = (s: S) => (s.cost_tasks ? s.cost_usd / s.cost_tasks : Number.MAX_VALUE);
	return [...standings].sort((a, b) => order[a.outcome] - order[b.outcome] || rate(b) - rate(a) || cost(a) - cost(b));
}

interface Batched {
	id: string;
	batch_id?: string;
}
export type ListItem<B> = { key: string; batch: B[]; benchmark?: undefined } | { key: string; batch?: undefined; benchmark: B };

/** The Benchmarks list with each batch as one item, where its newest benchmark was. */
export function groupBatches<B extends Batched>(benchmarks: B[]): ListItem<B>[] {
	const batches = new Map<string, B[]>();
	const out: ListItem<B>[] = [];
	for (const b of benchmarks) {
		if (!b.batch_id) {
			out.push({ key: b.id, benchmark: b });
			continue;
		}
		const have = batches.get(b.batch_id);
		if (have) {
			have.push(b);
			continue;
		}
		const batch = [b];
		batches.set(b.batch_id, batch);
		out.push({ key: b.batch_id, batch });
	}
	return out;
}
