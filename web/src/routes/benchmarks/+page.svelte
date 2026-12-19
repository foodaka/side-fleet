<script lang="ts">
	import { untrack } from 'svelte';
	import { toast } from 'svelte-sonner';
	import Scale from '@lucide/svelte/icons/scale';
	import Download from '@lucide/svelte/icons/download';
	import RefreshCw from '@lucide/svelte/icons/refresh-cw';
	import CheckCircle2 from '@lucide/svelte/icons/check-circle-2';
	import AlertTriangle from '@lucide/svelte/icons/alert-triangle';
	import XCircle from '@lucide/svelte/icons/x-circle';
	import Clock from '@lucide/svelte/icons/clock';
	import { Button } from '#lib/components/ui/button';
	import AgentIcon from '#lib/sf/ui/AgentIcon.svelte';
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
	let repoFilter = $state('');
	let loading = $state(false);
	let exporting = $state<'trajectories' | 'preferences' | null>(null);
	let error = $state('');

	let reqSeq = 0;
	async function load() {
		const seq = ++reqSeq;
		loading = true;
		try {
			const res = await listBenchmarks({ repo: repoFilter || undefined });
			if (seq !== reqSeq) return;
			benchmarks = res;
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

	const repos = $derived(Array.from(new Set(benchmarks.map((b) => b.repo))).sort());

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
		if (v === 'ship') return 'border-emerald-500/30 bg-emerald-500/10 text-emerald-600 dark:text-emerald-400';
		if (v === 'fix') return 'border-amber-500/30 bg-amber-500/10 text-amber-600 dark:text-amber-400';
		if (v === 'start_over' || e.status === 'failed') return 'border-red-500/30 bg-red-500/10 text-red-600 dark:text-red-400';
		return 'border-border bg-muted/60 text-muted-foreground';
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
				Replay real tasks across frontier and open-weight models, graded by your repo's checks and cross-model review.
			</p>
		</div>

		<div class="flex flex-wrap items-center gap-2">
			<Button
				variant="outline"
				size="sm"
				class="gap-1.5"
				disabled={exporting !== null}
				onclick={() => exportJsonl('trajectories')}
			>
				<Download class="size-3.5" />
				{exporting === 'trajectories' ? 'Exporting…' : 'Export JSONL'}
			</Button>
			<Button
				variant="outline"
				size="sm"
				class="gap-1.5"
				disabled={exporting !== null}
				onclick={() => exportJsonl('preferences')}
			>
				<Download class="size-3.5" />
				{exporting === 'preferences' ? 'Exporting…' : 'Preferences JSONL'}
			</Button>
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

	{#if !loading && !benchmarks.length}
		<div class="flex flex-col items-center justify-center gap-2 rounded-xl border border-dashed px-6 py-14 text-center">
			<Scale class="size-8 text-muted-foreground/50" />
			<p class="text-sm font-medium">No benchmarks yet</p>
			<p class="max-w-md text-xs text-muted-foreground">
				Open any finished task and click <strong>Compare models</strong> to replay it from the same starting commit against open-weight or other frontier models.
			</p>
		</div>
	{:else}
		<div class="flex flex-col gap-3">
			{#each benchmarks as b (b.id)}
				<a
					href="#/benchmarks/{b.id}"
					class="group flex flex-col gap-3 rounded-xl border bg-card p-4 transition-colors hover:border-foreground/30"
				>
					<div class="flex flex-wrap items-baseline justify-between gap-2">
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
			{/each}
		</div>
	{/if}
</div>
