<script lang="ts">
	import Leaderboard from './Leaderboard.svelte';
	import { untrack } from 'svelte';
	import { toast } from 'svelte-sonner';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu';
	import Scale from '@lucide/svelte/icons/scale';
	import Plus from '@lucide/svelte/icons/plus';
	import Download from '@lucide/svelte/icons/download';
	import ChevronDown from '@lucide/svelte/icons/chevron-down';
	import RefreshCw from '@lucide/svelte/icons/refresh-cw';
	import CheckCircle2 from '@lucide/svelte/icons/check-circle-2';
	import AlertTriangle from '@lucide/svelte/icons/alert-triangle';
	import XCircle from '@lucide/svelte/icons/x-circle';
	import Clock from '@lucide/svelte/icons/clock';
	import Sparkles from '@lucide/svelte/icons/sparkles';
	import { Button } from '#lib/components/ui/button';
	import AgentIcon from '#lib/sf/ui/AgentIcon.svelte';
	import History from '@lucide/svelte/icons/history';
	import { groupBatches } from '#lib/sf/benchmarkBatch';
	import NewBenchmarkDialog from '#lib/sf/thread/NewBenchmarkDialog.svelte';
	import { fleet } from '#lib/sf/state.svelte';
	import { agentName, ago, repoLabel } from '#lib/sf/format';
	import { fmtUsd } from '#lib/sf/usage';
	import {
		benchmarkIsActive,
		downloadTrajectories,
		listBenchmarks,
		verdictLabel,
		type BenchmarkDetail,
		type BenchmarkEntry
	} from '#lib/sf/benchmarks';

	let benchmarks = $state<BenchmarkDetail[]>([]);
	let repos = $state<string[]>([]);
	let repoFilter = $state('');
	let loading = $state(false);
	let exporting = $state<'trajectories' | 'preferences' | null>(null);
	let error = $state('');
	let newOpen = $state(false);

	let reqSeq = 0;
	let loadedOrg = '';
	let loadedRepo = '';

	async function load() {
		const seq = ++reqSeq;
		if (loadedOrg !== fleet.orgId) {
			loadedOrg = fleet.orgId;
			repos = [];
			repoFilter = '';
			benchmarks = [];
		}
		if (loadedRepo !== repoFilter) {
			loadedRepo = repoFilter;
			benchmarks = [];
		}
		loading = true;
		try {
			const res = await listBenchmarks({ repo: repoFilter || undefined });
			if (seq !== reqSeq) return;
			benchmarks = res;
			if (!repoFilter) repos = Array.from(new Set(res.map((b) => b.repo))).sort();
			error = '';
		} catch (e) {
			if (seq !== reqSeq) return;
			error = (e as Error).message || 'Could not load benchmarks';
		} finally {
			if (seq === reqSeq) loading = false;
		}
	}

	$effect(() => {
		const ready = fleet.loaded && !fleet.needsSignIn;
		void fleet.orgId;
		void repoFilter;
		if (ready) untrack(() => void load());
	});

	$effect(() => {
		if (!benchmarks.some(benchmarkIsActive)) return;
		const timer = setInterval(() => void load(), 4000);
		return () => clearInterval(timer);
	});

	async function exportJsonl(format: 'trajectories' | 'preferences') {
		exporting = format;
		try {
			const count = await downloadTrajectories({ format, repo: repoFilter || undefined });
			toast.success(
				count ? `Exported ${count} ${format === 'preferences' ? 'preference pair' : 'trajectory'}${count === 1 ? '' : 's'}` : `No matching ${format} to export`
			);
		} catch (e) {
			toast.error('Export failed', { description: (e as Error).message });
		} finally {
			exporting = null;
		}
	}

	function entryBadgeClass(e: BenchmarkEntry): string {
		const v = e.verdict?.verdict;
		if (v === 'ship') return 'border-emerald-500/30 bg-emerald-500/10 text-emerald-700 dark:text-emerald-400';
		if (v === 'fix') return 'border-amber-500/30 bg-amber-500/10 text-amber-700 dark:text-amber-400';
		if (v === 'start_over' || e.status === 'failed') return 'border-red-500/30 bg-red-500/10 text-red-700 dark:text-red-400';
		return 'border-border bg-muted/60 text-muted-foreground';
	}

	function bestSavings(b: BenchmarkDetail): number | null {
		const base = b.entries.find((e) => e.is_baseline);
		if (!base || base.cost_usd == null || base.cost_usd <= 0) return null;
		const ships = b.entries.filter((e) => !e.is_baseline && e.verdict?.verdict === 'ship' && e.cost_usd != null && e.cost_usd < base.cost_usd!);
		if (!ships.length) return null;
		const cheapest = Math.min(...ships.map((s) => s.cost_usd!));
		return Math.round(((base.cost_usd - cheapest) / base.cost_usd) * 100);
	}
</script>

<div class="mx-auto flex w-full max-w-5xl flex-col gap-6 px-4 py-6 sm:px-6">
	<header class="flex flex-wrap items-start justify-between gap-4">
		<div class="flex flex-col gap-1">
			<h1 class="flex items-center gap-2 text-xl font-semibold tracking-tight">
				<Scale class="size-5 text-muted-foreground" />
				Benchmarks
			</h1>
			<p class="text-sm text-muted-foreground">
				Compare models on the same task. See which earn Ship, how long they take and what they cost.
			</p>
		</div>

		<div class="flex items-center gap-2">
			{#if benchmarks.length > 0}
				<Button size="sm" class="gap-1.5" onclick={() => (newOpen = true)}>
					<Plus class="size-3.5" />
					New benchmark
				</Button>
			{/if}

			<DropdownMenu.Root>
				<DropdownMenu.Trigger>
					{#snippet child({ props })}
						<Button {...props} variant="outline" size="sm" class="gap-1.5" disabled={exporting !== null}>
							<Download class="size-3.5" />
							{exporting ? 'Exporting…' : 'Export'}
							<ChevronDown class="size-3.5 opacity-60" />
						</Button>
					{/snippet}
				</DropdownMenu.Trigger>
				<DropdownMenu.Content align="end" class="w-60">
					<DropdownMenu.Item onclick={() => exportJsonl('trajectories')}>
						<div class="flex flex-col">
							<span class="text-xs font-medium">Trajectories (.jsonl)</span>
							<span class="text-[11px] text-muted-foreground">Redacted prompts, tool calls, diffs & verdicts</span>
						</div>
					</DropdownMenu.Item>
					<DropdownMenu.Item onclick={() => exportJsonl('preferences')}>
						<div class="flex flex-col">
							<span class="text-xs font-medium">Preference pairs (.jsonl)</span>
							<span class="text-[11px] text-muted-foreground">Chosen (Ship) vs. rejected (Fix/Failed) pairs</span>
						</div>
					</DropdownMenu.Item>
				</DropdownMenu.Content>
			</DropdownMenu.Root>

			<Button variant="ghost" size="icon" class="size-8" aria-label="Refresh" onclick={() => void load()}>
				<RefreshCw class="size-4 {loading ? 'animate-spin' : ''}" />
			</Button>
		</div>
	</header>

	{#if repos.length > 1}
		<div class="flex flex-wrap items-center gap-1.5">
			<button
				type="button"
				class="rounded-full border px-2.5 py-1 text-xs transition-colors {!repoFilter
					? 'border-foreground bg-foreground text-background'
					: 'border-border text-muted-foreground hover:text-foreground'}"
				onclick={() => (repoFilter = '')}
			>
				All repos
			</button>
			{#each repos as r (r)}
				<button
					type="button"
					class="rounded-full border px-2.5 py-1 text-xs transition-colors {repoFilter === r
						? 'border-foreground bg-foreground text-background'
						: 'border-border text-muted-foreground hover:text-foreground'}"
					onclick={() => (repoFilter = r)}
				>
					{repoLabel(r)}
				</button>
			{/each}
		</div>
	{/if}

	{#if error}
		<div class="rounded-lg border border-destructive/30 bg-destructive/5 px-4 py-3 text-sm text-destructive">
			{error}
		</div>
	{/if}

	{#if !error}
		<Leaderboard {benchmarks} />
	{/if}

	{#if !loading && !benchmarks.length}
		<div class="flex flex-col items-center justify-center gap-3 rounded-xl border border-dashed px-6 py-14 text-center">
			<Scale class="size-8 text-muted-foreground/50" />
			<p class="text-sm font-medium">No benchmarks yet</p>
			<p class="max-w-md text-xs text-muted-foreground">
				Replay your last 10 tasks on another model to see how many it would have shipped, or race several models on one task.
			</p>
			<Button size="sm" class="mt-1 gap-1.5" onclick={() => (newOpen = true)}>
				<Plus class="size-3.5" />New benchmark
			</Button>
		</div>
	{:else}
		<div class="flex flex-col gap-3">
			{#each groupBatches(benchmarks) as item (item.key)}
				{#if item.batch}
					{@const first = item.batch[0]}
					{@const size = first.batch_size ?? item.batch.length}
					{@const running = item.batch.filter(benchmarkIsActive).length}
					<a href="#/benchmarks/batches/{first.batch_id}" class="group flex flex-col gap-3 rounded-xl border bg-card p-4 transition-colors hover:border-foreground/30">
						<div class="min-w-0">
							<div class="flex items-center gap-2 text-sm font-medium group-hover:underline">
								<History class="size-4 shrink-0 text-muted-foreground" />Replayed {size} past task{size === 1 ? '' : 's'}
							</div>
							<div class="mt-0.5 flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
								<span>{repoLabel(first.repo)}</span><span>·</span><span>{ago(first.created_at)}</span>
								<span>·</span><span>{running ? `${running} still running` : 'Finished'}</span>
							</div>
						</div>
						<div class="flex flex-wrap gap-2">
							{#each first.entries.filter((e) => !e.is_baseline) as e (e.run_id)}
								<div class="inline-flex items-center gap-1.5 rounded-md border bg-muted/60 px-2 py-1 text-xs">
									<AgentIcon agent={e.agent} class="size-3.5" /><span class="font-medium">{e.model || agentName(e.agent)}</span>
								</div>
							{/each}
						</div>
					</a>
				{:else}
				{@const b = item.benchmark}
				{@const saved = bestSavings(b)}
				<a
					href="#/benchmarks/{b.id}"
					class="group flex flex-col gap-3 rounded-xl border bg-card p-4 transition-colors hover:border-foreground/30"
				>
					<div class="flex flex-wrap items-start justify-between gap-2">
						<div class="min-w-0 flex-1">
							<div class="truncate text-sm font-medium group-hover:underline">
								{b.title || b.task}
							</div>
							<div class="mt-0.5 flex items-center gap-2 text-xs text-muted-foreground">
								<span>{repoLabel(b.repo)}</span>
								<span>·</span>
								<span>{ago(b.created_at)}</span>
								<span>·</span>
								<span>{b.entries.length} models</span>
							</div>
						</div>
						{#if saved != null && saved > 0}
							<span class="inline-flex shrink-0 items-center gap-1 rounded-full border border-emerald-500/30 bg-emerald-500/10 px-2 py-0.5 text-[11px] font-medium text-emerald-700 dark:text-emerald-400">
								<Sparkles class="size-3" />{saved}% cheaper Ship
							</span>
						{/if}
					</div>

					<div class="flex flex-wrap gap-2">
						{#each b.entries as e (e.run_id)}
							<div class="inline-flex items-center gap-1.5 rounded-md border px-2 py-1 text-xs {entryBadgeClass(e)}">
								<AgentIcon agent={e.agent} class="size-3.5" />
								<span class="font-medium text-foreground">
									{e.model || agentName(e.agent)}
								</span>
								{#if e.is_baseline}
									<span class="rounded bg-foreground/10 px-1 text-[10px] text-muted-foreground">base</span>
								{/if}
								{#if e.verdict?.verdict === 'ship'}
									<CheckCircle2 class="size-3.5" />
								{:else if e.verdict?.verdict === 'fix'}
									<AlertTriangle class="size-3.5" />
								{:else if e.verdict?.verdict === 'start_over' || e.status === 'failed'}
									<XCircle class="size-3.5" />
								{:else if e.status === 'queued' || e.status === 'running' || e.review_status === 'queued' || e.review_status === 'running'}
									<Clock class="size-3.5 animate-pulse" />
								{/if}
								<span>
									{e.verdict ? verdictLabel(e.verdict.verdict) : e.status}
								</span>
								{#if e.cost_usd != null}
									<span class="tnum text-muted-foreground">{fmtUsd(e.cost_usd)}</span>
								{/if}
							</div>
						{/each}
					</div>
				</a>
				{/if}
			{/each}
		</div>
	{/if}
</div>

<NewBenchmarkDialog bind:open={newOpen} />
