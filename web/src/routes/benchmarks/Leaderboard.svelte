<script lang="ts">
	import { benchmarkLeaderboard } from '#lib/sf/benchmarkLeaderboard';
	import { fmtDurationMs, type BenchmarkDetail } from '#lib/sf/benchmarks';
	import { fmtUsd } from '#lib/sf/usageFormat';
	import { agentName } from '#lib/sf/format';
	import AgentIcon from '#lib/sf/ui/AgentIcon.svelte';

	let { benchmarks }: { benchmarks: BenchmarkDetail[] } = $props();
	const rows = $derived(benchmarkLeaderboard(benchmarks));
	let expanded = $state(false);
</script>

{#if rows.length}
	<section class="rounded-xl border bg-card" aria-label="Model leaderboard">
		<div class="flex flex-wrap items-baseline justify-between gap-1 px-4 py-3">
			<h2 class="text-base font-semibold tracking-tight">Model leaderboard</h2>
			<span class="text-xs text-muted-foreground">
				{benchmarks.length === 1 ? 'Latest benchmark' : `Latest ${benchmarks.length} benchmarks`}
			</span>
		</div>
		<div class="hidden grid-cols-[2fr_1.5fr_1fr_1fr] gap-3 px-4 pb-2 text-right text-xs text-muted-foreground md:grid" aria-hidden="true">
			<span class="text-left">Model</span><span class="text-left">Ship rate</span>
			<span>Avg. cost</span><span>Avg. time</span>
		</div>
		<ol>
			{#each expanded ? rows : rows.slice(0, 5) as row (row.key)}
				{@const pct = Math.round(row.rate * 100)}
				<li class="grid grid-cols-[1.4fr_1fr_1fr] items-center gap-3 border-t px-4 py-3 text-sm tabular-nums md:grid-cols-[2fr_1.5fr_1fr_1fr]">
					<div class="col-span-3 flex min-w-0 items-center gap-2.5 md:col-span-1">
						<AgentIcon agent={row.agent} class="size-5" />
						<div class="min-w-0 [overflow-wrap:anywhere]">
							<div class="font-medium">{row.model || 'Default model'}</div>
							<div class="text-xs text-muted-foreground">{agentName(row.agent)}{row.effort ? ' · ' + row.effort : ''}</div>
						</div>
					</div>
					<div>
						<span class="text-xs text-muted-foreground md:sr-only">Ship rate</span>
						<div class="flex flex-wrap items-baseline gap-x-2">
							<strong class="font-semibold">{pct}%</strong>
							<span class="text-xs text-muted-foreground">{row.shipped}/{row.reviewed}</span>
						</div>
						<div class="mt-1.5 h-1.5 overflow-hidden rounded-full bg-muted">
							<div class="h-full rounded-full bg-emerald-500" style:width={row.rate * 100 + '%'}></div>
						</div>
					</div>
					<div class="text-right">
						<span class="block text-xs text-muted-foreground md:sr-only">Avg. cost</span>
						{fmtUsd(row.cost)}
						{#if row.hasActualCost}
							<span class="ml-1 rounded bg-emerald-500/10 px-1 py-0.5 text-[10px] font-medium text-emerald-700 dark:text-emerald-400" title="Includes authoritative OpenRouter billed cost">Actual</span>
						{/if}
					</div>
					<div class="text-right">
						<span class="block text-xs text-muted-foreground md:sr-only">Avg. time</span>
						{fmtDurationMs(row.duration)}
					</div>
				</li>
			{/each}
		</ol>
		{#if rows.length > 5}
			<button class="w-full border-t py-3 text-sm font-medium hover:bg-muted" aria-expanded={expanded} onclick={() => (expanded = !expanded)}>
				{expanded ? 'Show top 5' : `Show all ${rows.length} models`}
			</button>
		{/if}
		<p class="border-t px-4 py-3 text-xs text-muted-foreground">
			Ship rate is the share of reviewed runs that earned Ship. Each run counts once. Tasks and reviewers may vary. Averages skip missing values.
		</p>
	</section>
{/if}
