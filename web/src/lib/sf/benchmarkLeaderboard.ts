import type { BenchmarkEntry } from './benchmarks';

type Entry = Pick<BenchmarkEntry, 'run_id' | 'agent' | 'model' | 'effort' | 'status' |
	'review_status' | 'verdict' | 'cost_usd' | 'cost_source' | 'duration_ms'>;

function mean(values: (number | undefined)[]) {
	const known = values.filter((x): x is number => x != null && Number.isFinite(x) && x >= 0);
	return known.length ? known.reduce((sum, x) => sum + x, 0) / known.length : undefined;
}

export function benchmarkLeaderboard(benchmarks: { entries: Entry[] }[]) {
	const seen = new Set<string>();
	const groups = new Map<string, Entry[]>();
	for (const { entries } of benchmarks) {
		for (const e of entries) {
			if (e.status !== 'succeeded' || e.review_status !== 'succeeded') continue;
			if (!['ship', 'fix', 'start_over'].includes(e.verdict?.verdict ?? '')) continue;
			// A replay can reuse the same baseline in several benchmarks.
			if (seen.has(e.run_id)) continue;
			seen.add(e.run_id);
			const key = JSON.stringify([e.agent, e.model, e.effort || '']);
			if (!groups.has(key)) groups.set(key, []);
			groups.get(key)!.push(e);
		}
	}

	return Array.from(groups, ([key, runs]) => {
		const { agent, model, effort } = runs[0];
		const shipped = runs.filter((e) => e.verdict?.verdict === 'ship').length;
		return {
			key, agent, model, effort, shipped, reviewed: runs.length, rate: shipped / runs.length,
			cost: mean(runs.map((e) => e.cost_usd)),
			allActualCost: runs.length > 0 && runs.every((e) => e.cost_source === 'openrouter_key'),
			duration: mean(runs.map((e) => e.duration_ms))
		};
	}).sort((a, b) => b.rate - a.rate || b.reviewed - a.reviewed || a.key.localeCompare(b.key));
}
