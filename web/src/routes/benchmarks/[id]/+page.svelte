<script lang="ts">
	import { page } from '$app/state';
	import { goto } from '$app/navigation';
	import { untrack } from 'svelte';
	import { toast } from 'svelte-sonner';
	import ArrowLeft from '@lucide/svelte/icons/arrow-left';
	import Scale from '@lucide/svelte/icons/scale';
	import Download from '@lucide/svelte/icons/download';
	import Trash2 from '@lucide/svelte/icons/trash-2';
	import RefreshCw from '@lucide/svelte/icons/refresh-cw';
	import ExternalLink from '@lucide/svelte/icons/external-link';
	import CheckCircle2 from '@lucide/svelte/icons/check-circle-2';
	import AlertTriangle from '@lucide/svelte/icons/alert-triangle';
	import XCircle from '@lucide/svelte/icons/x-circle';
	import Sparkles from '@lucide/svelte/icons/sparkles';
	import { Button } from '#lib/components/ui/button';
	import AgentIcon from '#lib/sf/ui/AgentIcon.svelte';
	import StatusDot from '#lib/sf/ui/StatusDot.svelte';
	import { fleet } from '#lib/sf/state.svelte';
	import { agentName, ago, repoLabel } from '#lib/sf/format';
	import { fmtTokens, fmtUsd } from '#lib/sf/usage';
	import {
		benchmarkIsActive,
		checksSummary,
		deleteBenchmark,
		downloadTrajectories,
		fmtDurationMs,
		getBenchmark,
		verdictLabel,
		type BenchmarkDetail,
		type BenchmarkEntry
	} from '#lib/sf/benchmarks';

	const id = $derived(page.params.id ?? '');
	let benchmark = $state<BenchmarkDetail | null>(null);
	let loading = $state(false);
	let error = $state('');
	let exporting = $state<'trajectories' | 'preferences' | null>(null);
	let deleting = $state(false);

	let reqSeq = 0;
	async function load() {
		if (!id) return;
		const seq = ++reqSeq;
		loading = true;
		try {
			const res = await getBenchmark(id);
			if (seq !== reqSeq) return;
			benchmark = res;
			error = '';
		} catch (e) {
			if (seq !== reqSeq) return;
			error = (e as Error).message || 'Could not load benchmark';
		} finally {
			if (seq === reqSeq) loading = false;
		}
	}

	$effect(() => {
		const ready = fleet.loaded && !fleet.needsSignIn;
		void fleet.orgId;
		void id;
		if (ready && id) untrack(() => void load());
	});

	$effect(() => {
		if (!benchmark || !benchmarkIsActive(benchmark)) return;
		const timer = setInterval(() => void load(), 3000);
		return () => clearInterval(timer);
	});

	const baseline = $derived(benchmark?.entries.find((e) => e.is_baseline) ?? null);

	/** Highlight the cheapest candidate that earned a `ship` verdict compared to the baseline. */
	const cheaperShip = $derived.by(() => {
		if (!benchmark || !baseline || baseline.cost_usd == null || baseline.cost_usd <= 0) return null;
		const ships = benchmark.entries.filter(
			(e) => !e.is_baseline && e.verdict?.verdict === 'ship' && e.cost_usd != null && e.cost_usd < baseline.cost_usd!
		);
		if (!ships.length) return null;
		ships.sort((a, b) => (a.cost_usd ?? Infinity) - (b.cost_usd ?? Infinity));
		const best = ships[0];
		const pct = Math.round(((baseline.cost_usd - best.cost_usd!) / baseline.cost_usd) * 100);
		return { entry: best, savingsPct: pct };
	});

	async function exportJsonl(format: 'trajectories' | 'preferences') {
		if (!benchmark) return;
		exporting = format;
		try {
			const count = await downloadTrajectories({ format, benchmarkId: benchmark.id });
			toast.success(
				count ? `Exported ${count} ${format === 'preferences' ? 'preference pair' : 'trajectory'}${count === 1 ? '' : 's'}` : `No ${format} ready to export yet`
			);
		} catch (e) {
			toast.error('Export failed', { description: (e as Error).message });
		} finally {
			exporting = null;
		}
	}

	async function remove() {
		if (!benchmark || deleting) return;
		deleting = true;
		try {
			await deleteBenchmark(benchmark.id);
			toast.success('Benchmark removed');
			await goto('#/benchmarks');
		} catch (e) {
			toast.error('Could not delete benchmark', { description: (e as Error).message });
			deleting = false;
		}
	}

	function totalTokens(e: BenchmarkEntry): number {
		return e.input_tokens + e.output_tokens + e.cache_read_tokens + e.cache_write_tokens + e.reasoning_tokens;
	}

	function costDelta(e: BenchmarkEntry): string | null {
		if (e.is_baseline || !baseline || baseline.cost_usd == null || baseline.cost_usd <= 0 || e.cost_usd == null) {
			return null;
		}
		const pct = Math.round(((e.cost_usd - baseline.cost_usd) / baseline.cost_usd) * 100);
		if (pct === 0) return 'same';
		return pct < 0 ? `${pct}%` : `+${pct}%`;
	}
</script>

<div class="mx-auto flex w-full max-w-5xl flex-col gap-6 px-4 py-6 sm:px-6">
	<div class="flex flex-wrap items-center justify-between gap-2">
		<a href="#/benchmarks" class="inline-flex items-center gap-1.5 text-xs text-muted-foreground hover:text-foreground">
			<ArrowLeft class="size-3.5" />All benchmarks
		</a>
		<div class="flex flex-wrap items-center gap-2">
			<Button variant="outline" size="sm" class="gap-1.5" disabled={exporting !== null} onclick={() => exportJsonl('trajectories')}>
				<Download class="size-3.5" />Trajectories JSONL
			</Button>
			<Button variant="outline" size="sm" class="gap-1.5" disabled={exporting !== null} onclick={() => exportJsonl('preferences')}>
				<Download class="size-3.5" />Preferences JSONL
			</Button>
			<Button variant="ghost" size="icon" class="size-8" aria-label="Refresh" onclick={() => void load()}>
				<RefreshCw class="size-4 {loading ? 'animate-spin' : ''}" />
			</Button>
			<Button variant="ghost" size="icon" class="size-8 text-muted-foreground hover:text-destructive" aria-label="Delete benchmark" disabled={deleting} onclick={remove}>
				<Trash2 class="size-4" />
			</Button>
		</div>
	</div>

	{#if error}
		<div class="rounded-lg border border-destructive/30 bg-destructive/5 px-4 py-3 text-sm text-destructive">
			{error}
		</div>
	{:else if !benchmark}
		<div class="h-40 animate-pulse rounded-xl bg-muted"></div>
	{:else}
		<header class="flex flex-col gap-2">
			<h1 class="flex items-center gap-2 text-xl font-semibold tracking-tight">
				<Scale class="size-5 shrink-0 text-muted-foreground" />
				<span>{benchmark.title || benchmark.task}</span>
			</h1>
			<div class="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
				<span>{repoLabel(benchmark.repo)}</span>
				<span>·</span>
				<span>Started {ago(benchmark.created_at)}</span>
				{#if benchmarkIsActive(benchmark)}
					<span>·</span>
					<span class="text-foreground">Running…</span>
				{/if}
			</div>
			{#if benchmark.title && benchmark.task !== benchmark.title}
				<p class="mt-1 rounded-lg border bg-muted/30 px-3 py-2 text-xs text-muted-foreground whitespace-pre-wrap line-clamp-4">
					{benchmark.task}
				</p>
			{/if}
		</header>

		{#if cheaperShip}
			<div class="flex items-center gap-2.5 rounded-xl border border-emerald-500/30 bg-emerald-500/10 px-4 py-3 text-sm text-emerald-700 dark:text-emerald-300">
				<Sparkles class="size-4 shrink-0" />
				<span>
					<strong>{cheaperShip.entry.model || agentName(cheaperShip.entry.agent)}</strong> earned a <strong>Ship</strong> verdict at
					<strong>{cheaperShip.savingsPct}% lower cost</strong> than baseline ({fmtUsd(cheaperShip.entry.cost_usd ?? 0)} vs {fmtUsd(baseline?.cost_usd ?? 0)}).
				</span>
			</div>
		{/if}

		<div class="overflow-x-auto rounded-xl border bg-card">
			<table class="w-full border-collapse text-left text-sm">
				<thead>
					<tr class="border-b text-xs text-muted-foreground">
						<th class="px-4 py-2.5 font-medium">Model</th>
						<th class="px-4 py-2.5 font-medium">Status</th>
						<th class="px-4 py-2.5 font-medium">Review</th>
						<th class="px-4 py-2.5 font-medium">Cost</th>
						<th class="px-4 py-2.5 font-medium">Tokens</th>
						<th class="px-4 py-2.5 font-medium">Time</th>
						<th class="px-4 py-2.5 font-medium">Diff</th>
						<th class="px-4 py-2.5 font-medium"></th>
					</tr>
				</thead>
				<tbody class="divide-y">
					{#each benchmark.entries as e (e.run_id)}
						{@const checks = checksSummary(e.verdict)}
						{@const delta = costDelta(e)}
						<tr class="hover:bg-muted/30">
							<td class="px-4 py-3">
								<div class="flex items-center gap-2">
									<AgentIcon agent={e.agent} class="size-4 shrink-0" />
									<div class="min-w-0">
										<div class="flex items-center gap-1.5 font-medium">
											<span class="truncate">{e.model || agentName(e.agent)}</span>
											{#if e.is_baseline}
												<span class="rounded bg-muted px-1.5 py-0.5 text-[10px] font-normal text-muted-foreground">Baseline</span>
											{/if}
										</div>
										<div class="text-xs text-muted-foreground">
											{agentName(e.agent)}{e.effort ? ` · ${e.effort}` : ''}{!e.used_snapshot ? ' · from HEAD' : ''}
										</div>
									</div>
								</div>
							</td>

							<td class="px-4 py-3">
								<div class="inline-flex items-center gap-1.5 text-xs capitalize">
									<StatusDot status={e.status} />
									<span>{e.status}</span>
								</div>
							</td>

							<td class="px-4 py-3">
								{#if e.verdict}
									<div class="flex flex-col gap-0.5">
										<span
											class="inline-flex items-center gap-1 text-xs font-medium {e.verdict.verdict === 'ship'
												? 'text-emerald-600 dark:text-emerald-400'
												: e.verdict.verdict === 'fix'
													? 'text-amber-600 dark:text-amber-400'
													: 'text-red-600 dark:text-red-400'}"
										>
											{#if e.verdict.verdict === 'ship'}
												<CheckCircle2 class="size-3.5" />
											{:else if e.verdict.verdict === 'fix'}
												<AlertTriangle class="size-3.5" />
											{:else}
												<XCircle class="size-3.5" />
											{/if}
											{verdictLabel(e.verdict.verdict)}
										</span>
										{#if checks}
											<span class="text-[11px] text-muted-foreground">{checks.pass}/{checks.total} checks passed</span>
										{/if}
									</div>
								{:else if e.review_status === 'queued' || e.review_status === 'running'}
									<span class="text-xs text-muted-foreground">Reviewing…</span>
								{:else}
									<span class="text-xs text-muted-foreground">—</span>
								{/if}
							</td>

							<td class="tnum px-4 py-3 text-xs">
								{#if e.cost_usd != null}
									<div class="font-medium">{fmtUsd(e.cost_usd)}</div>
									{#if delta}
										<div class="text-[11px] {delta.startsWith('-') ? 'text-emerald-600 dark:text-emerald-400' : 'text-muted-foreground'}">
											{delta}
										</div>
									{/if}
								{:else}
									<span class="text-muted-foreground">—</span>
								{/if}
							</td>

							<td class="tnum px-4 py-3 text-xs text-muted-foreground">
								{totalTokens(e) > 0 ? fmtTokens(totalTokens(e)) : '—'}
							</td>

							<td class="tnum px-4 py-3 text-xs text-muted-foreground">
								{fmtDurationMs(e.duration_ms)}
							</td>

							<td class="tnum px-4 py-3 text-xs">
								{#if e.diff_files > 0}
									<span class="text-muted-foreground">{e.diff_files}f</span>
									<span class="ml-1 text-emerald-600 dark:text-emerald-400">+{e.diff_added}</span>
									<span class="ml-1 text-red-600 dark:text-red-400">-{e.diff_removed}</span>
								{:else}
									<span class="text-muted-foreground">—</span>
								{/if}
							</td>

							<td class="px-4 py-3 text-right">
								<a
									href="#/runs/{e.run_id}"
									class="inline-flex items-center gap-1 text-xs text-muted-foreground hover:text-foreground"
								>
									Open <ExternalLink class="size-3" />
								</a>
							</td>
						</tr>
						{#if e.verdict?.summary}
							<tr class="bg-muted/20">
								<td colspan="8" class="px-4 py-2 text-xs text-muted-foreground">
									<span class="font-medium text-foreground/80">
										{e.review_agent ? `${agentName(e.review_agent)} review:` : 'Review:'}
									</span>
									{e.verdict.summary}
								</td>
							</tr>
						{/if}
					{/each}
				</tbody>
			</table>
		</div>
	{/if}
</div>
