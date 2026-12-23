<script lang="ts">
	import { page } from '$app/state';
	import { goto } from '$app/navigation';
	import { untrack } from 'svelte';
	import { toast } from 'svelte-sonner';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu';
	import ArrowLeft from '@lucide/svelte/icons/arrow-left';
	import Scale from '@lucide/svelte/icons/scale';
	import Download from '@lucide/svelte/icons/download';
	import ChevronDown from '@lucide/svelte/icons/chevron-down';
	import Trash2 from '@lucide/svelte/icons/trash-2';
	import RefreshCw from '@lucide/svelte/icons/refresh-cw';
	import ExternalLink from '@lucide/svelte/icons/external-link';
	import CheckCircle2 from '@lucide/svelte/icons/check-circle-2';
	import AlertTriangle from '@lucide/svelte/icons/alert-triangle';
	import XCircle from '@lucide/svelte/icons/x-circle';
	import Check from '@lucide/svelte/icons/check';
	import X from '@lucide/svelte/icons/x';
	import Eye from '@lucide/svelte/icons/eye';
	import Loader2 from '@lucide/svelte/icons/loader-2';
	import Sparkles from '@lucide/svelte/icons/sparkles';
	import Gavel from '@lucide/svelte/icons/gavel';
	import { Button } from '#lib/components/ui/button';
	import AgentIcon from '#lib/sf/ui/AgentIcon.svelte';
	import StatusDot from '#lib/sf/ui/StatusDot.svelte';
	import BudgetCard from '#lib/sf/benchmarks/BudgetCard.svelte';
	import { api } from '#lib/sf/api';
	import { fleet } from '#lib/sf/state.svelte';
	import { agentName, ago, repoLabel } from '#lib/sf/format';
	import { fmtTokens, fmtUsd } from '#lib/sf/usage';
	import {
		benchmarkIsActive,
		checksSummary,
		deleteBenchmark,
		downloadTrajectories,
		entryCaveat,
		entryIsActive,
		fmtDurationMs,
		getBenchmark,
		reviewerLabel,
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
	let reviewingBaseline = $state(false);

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
	const active = $derived(benchmark ? benchmarkIsActive(benchmark) : false);
	const doneCount = $derived(benchmark ? benchmark.entries.filter((e) => !entryIsActive(e)).length : 0);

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
		// The notice above the banner already says when reviewers differ; here it only hedges.
		const caveat = entryCaveat(best, benchmark.judge)?.detail ?? null;
		return { entry: best, savingsPct: pct, caveat, hedge: caveat !== null || !!benchmark.judges_differ };
	});

	async function startBaselineReview() {
		if (!baseline || reviewingBaseline) return;
		reviewingBaseline = true;
		try {
			// Use the benchmark's judge, so the baseline's verdict compares with the others.
			const judge = benchmark?.judge;
			const body =
				judge && judge.agent !== baseline.agent ? { agent: judge.agent, model: judge.model || undefined, effort: judge.effort } : {};
			await api(`/v1/runs/${baseline.run_id}/review`, { method: 'POST', body: JSON.stringify(body) });
			toast.success('Review started on baseline');
			await load();
		} catch (e) {
			toast.error('Could not start review', { description: (e as Error).message });
		} finally {
			reviewingBaseline = false;
		}
	}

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

<div class="mx-auto flex w-full max-w-5xl flex-col gap-5 px-4 py-6 sm:px-6">
	<div class="flex items-center justify-between gap-2">
		<a href="#/benchmarks" class="inline-flex items-center gap-1.5 text-xs text-muted-foreground hover:text-foreground">
			<ArrowLeft class="size-3.5" />All benchmarks
		</a>
		<div class="flex items-center gap-1.5">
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
				{#if active}
					<span>·</span>
					<span class="inline-flex items-center gap-1.5 font-medium text-foreground">
						<Loader2 class="size-3 animate-spin" />
						{doneCount} of {benchmark.entries.length} finished
					</span>
				{/if}
			</div>
			{#if benchmark.title && benchmark.task !== benchmark.title}
				<p class="mt-0.5 rounded-lg border bg-muted/30 px-3 py-2 text-xs text-muted-foreground whitespace-pre-wrap line-clamp-4">
					{benchmark.task}
				</p>
			{/if}
			{#if benchmark.judge}
				<div class="flex items-center gap-1.5 text-xs text-muted-foreground">
					<Gavel class="size-3.5 shrink-0" />
					<span>Every entry is reviewed by <span class="font-medium text-foreground">{reviewerLabel(benchmark.judge.agent, benchmark.judge.model)}</span></span>
				</div>
			{/if}
		</header>

		{#if benchmark.budget}
			<BudgetCard
				budget={benchmark.budget}
				onupdated={(b) => {
					if (benchmark) benchmark = { ...benchmark, budget: b };
					void load();
				}}
			/>
		{/if}

		{#if benchmark.judge_note}
			<div class="flex items-start gap-2 rounded-xl border bg-muted/40 px-4 py-2.5 text-xs text-muted-foreground">
				<Gavel class="mt-0.5 size-3.5 shrink-0" />
				<span>{benchmark.judge_note}</span>
			</div>
		{/if}

		{#if benchmark.judges_differ}
			<div class="flex items-start gap-2.5 rounded-xl border border-amber-500/30 bg-amber-500/10 px-4 py-3 text-sm text-amber-800 dark:text-amber-300">
				<AlertTriangle class="mt-0.5 size-4 shrink-0" />
				<span>Different agents reviewed these entries, so their verdicts don't compare directly. Each row says who reviewed it.</span>
			</div>
		{/if}

		{#if cheaperShip}
			<div class="flex items-start gap-2.5 rounded-xl border border-emerald-500/30 bg-emerald-500/10 px-4 py-3 text-sm text-emerald-800 dark:text-emerald-300">
				<Sparkles class="mt-0.5 size-4 shrink-0" />
				<span>
					<strong>{cheaperShip.entry.model || agentName(cheaperShip.entry.agent)}</strong> earned a <strong>Ship</strong> verdict at
					<strong>{cheaperShip.savingsPct}% lower cost</strong> than baseline ({fmtUsd(cheaperShip.entry.cost_usd ?? 0)} vs {fmtUsd(baseline?.cost_usd ?? 0)}).
					{#if cheaperShip.hedge}
						<span class="opacity-80">{cheaperShip.caveat ?? ''} Treat it as a hint.</span>
					{/if}
				</span>
			</div>
		{/if}

		<!-- Desktop side-by-side table -->
		<div class="hidden overflow-x-auto rounded-xl border bg-card md:block">
			<table class="w-full border-collapse text-left text-sm">
				<thead>
					<tr class="border-b text-xs text-muted-foreground">
						<th class="px-4 py-2.5 font-medium">Model</th>
						<th class="px-4 py-2.5 font-medium">Status</th>
						<th class="px-4 py-2.5 font-medium">Review & Checks</th>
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
						{@const caveat = entryCaveat(e, benchmark.judge)}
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
											{agentName(e.agent)}{e.effort ? ` · ${e.effort}` : ''}
										</div>
										{#if caveat}
											<div class="mt-0.5 inline-flex items-center gap-1 text-[11px] text-amber-600 dark:text-amber-400" title={caveat.detail}>
												<AlertTriangle class="size-3" />{caveat.label}
											</div>
										{/if}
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
									<span class="inline-flex items-center gap-1 text-xs text-muted-foreground">
										<Loader2 class="size-3 animate-spin" />Reviewing…
									</span>
								{:else if e.is_baseline && e.status === 'succeeded'}
									<button
										type="button"
										class="inline-flex items-center gap-1 rounded-md border bg-background px-2 py-0.5 text-xs text-muted-foreground transition-colors hover:bg-muted hover:text-foreground disabled:opacity-50"
										disabled={reviewingBaseline}
										onclick={startBaselineReview}
									>
										<Eye class="size-3" />{reviewingBaseline ? 'Starting…' : 'Review baseline'}
									</button>
								{:else}
									<span class="text-xs text-muted-foreground">—</span>
								{/if}
							</td>

							<td class="tnum px-4 py-3 text-xs">
								{#if e.cost_usd != null}
									<div class="flex items-center gap-1 font-medium"><span>{fmtUsd(e.cost_usd)}</span>{#if e.cost_source === 'openrouter_key'}<span class="rounded bg-emerald-500/10 px-1 py-0.5 text-[10px] font-medium text-emerald-700 dark:text-emerald-400" title="Authoritative OpenRouter billed cost">Actual</span>{/if}</div>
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

						{#if e.verdict?.summary || (e.verdict?.checks && e.verdict.checks.length)}
							<tr class="bg-muted/20">
								<td colspan="8" class="px-4 py-2.5 text-xs text-muted-foreground">
									<div class="flex flex-wrap items-center gap-2">
										{#if e.verdict?.checks && e.verdict.checks.length}
											<div class="flex flex-wrap items-center gap-1.5">
												{#each e.verdict.checks as c (c.name)}
													<span
														class="inline-flex items-center gap-1 rounded-md border px-1.5 py-0.5 font-mono text-[11px] {c.ok
															? 'border-emerald-500/30 bg-emerald-500/10 text-emerald-700 dark:text-emerald-400'
															: 'border-red-500/30 bg-red-500/10 text-red-700 dark:text-red-400'}"
														title={c.note || undefined}
													>
														{#if c.ok}<Check class="size-3" />{:else}<X class="size-3" />{/if}
														{c.name}
													</span>
												{/each}
											</div>
										{/if}
										{#if e.verdict?.summary}
											<span class="min-w-0 flex-1">
												<span class="font-medium text-foreground/80">
													{e.review_agent ? `${reviewerLabel(e.review_agent, e.review_model)}:` : 'Review:'}
												</span>
												{e.verdict.summary}
											</span>
										{/if}
									</div>
								</td>
							</tr>
						{/if}
					{/each}
				</tbody>
			</table>
		</div>

		<!-- Mobile stacked cards -->
		<div class="flex flex-col gap-3 md:hidden">
			{#each benchmark.entries as e (e.run_id)}
				{@const delta = costDelta(e)}
				{@const caveat = entryCaveat(e, benchmark.judge)}
				<div class="flex flex-col gap-3 rounded-xl border bg-card p-3.5">
					<div class="flex items-start justify-between gap-2">
						<div class="flex min-w-0 items-center gap-2">
							<AgentIcon agent={e.agent} class="size-4 shrink-0" />
							<div class="min-w-0">
								<div class="flex flex-wrap items-center gap-1.5 text-sm font-medium">
									<span class="truncate">{e.model || agentName(e.agent)}</span>
									{#if e.is_baseline}
										<span class="rounded bg-muted px-1.5 py-0.5 text-[10px] font-normal text-muted-foreground">Baseline</span>
									{/if}
								</div>
								<div class="text-xs text-muted-foreground">
									{agentName(e.agent)}{e.effort ? ` · ${e.effort}` : ''}
								</div>
								{#if caveat}
									<!-- No hover on a phone, so the card spells out why. -->
									<div class="mt-0.5 flex items-start gap-1 text-[11px] text-amber-600 dark:text-amber-400">
										<AlertTriangle class="mt-px size-3 shrink-0" /><span>{caveat.detail}</span>
									</div>
								{/if}
							</div>
						</div>
						<a href="#/runs/{e.run_id}" class="inline-flex shrink-0 items-center gap-1 text-xs text-muted-foreground hover:text-foreground">
							Open <ExternalLink class="size-3" />
						</a>
					</div>

					<div class="grid grid-cols-3 gap-2 rounded-lg bg-muted/40 px-2.5 py-2 text-xs">
						<div>
							<div class="text-[10px] text-muted-foreground">Review</div>
							{#if e.verdict}
								<div class="font-medium {e.verdict.verdict === 'ship' ? 'text-emerald-600 dark:text-emerald-400' : e.verdict.verdict === 'fix' ? 'text-amber-600 dark:text-amber-400' : 'text-red-600 dark:text-red-400'}">
									{verdictLabel(e.verdict.verdict)}
								</div>
							{:else if e.review_status === 'queued' || e.review_status === 'running'}
								<div class="text-muted-foreground">Reviewing…</div>
							{:else}
								<div class="capitalize text-muted-foreground">{e.status}</div>
							{/if}
						</div>
						<div class="tnum">
							<div class="text-[10px] text-muted-foreground">Cost</div>
							<div class="font-medium">
								{e.cost_usd != null ? fmtUsd(e.cost_usd) : '—'}{#if e.cost_source === 'openrouter_key'}<span class="ml-1 rounded bg-emerald-500/10 px-1 py-0.5 text-[9.5px] font-medium text-emerald-700 dark:text-emerald-400">Actual</span>{/if}
								{#if delta}
									<span class="ml-0.5 text-[10px] {delta.startsWith('-') ? 'text-emerald-600 dark:text-emerald-400' : 'text-muted-foreground'}">{delta}</span>
								{/if}
							</div>
						</div>
						<div class="tnum">
							<div class="text-[10px] text-muted-foreground">Time / Diff</div>
							<div>
								{fmtDurationMs(e.duration_ms)}
								{#if e.diff_files > 0}
									<span class="text-muted-foreground"> · {e.diff_files}f</span>
								{/if}
							</div>
						</div>
					</div>

					{#if e.verdict?.checks && e.verdict.checks.length}
						<div class="flex flex-wrap gap-1.5">
							{#each e.verdict.checks as c (c.name)}
								<span
									class="inline-flex items-center gap-1 rounded-md border px-1.5 py-0.5 font-mono text-[11px] {c.ok
										? 'border-emerald-500/30 bg-emerald-500/10 text-emerald-700 dark:text-emerald-400'
										: 'border-red-500/30 bg-red-500/10 text-red-700 dark:text-red-400'}"
								>
									{#if c.ok}<Check class="size-3" />{:else}<X class="size-3" />{/if}
									{c.name}
								</span>
							{/each}
						</div>
					{/if}

					{#if e.verdict?.summary}
						<p class="text-xs leading-relaxed text-muted-foreground">
							<span class="font-medium text-foreground/80">
								{e.review_agent ? `${reviewerLabel(e.review_agent, e.review_model)}:` : 'Review:'}
							</span>
							{e.verdict.summary}
						</p>
					{:else if e.is_baseline && e.status === 'succeeded' && !e.review_status}
						<button
							type="button"
							class="inline-flex w-fit items-center gap-1 rounded-md border bg-background px-2 py-1 text-xs text-muted-foreground hover:bg-muted hover:text-foreground"
							disabled={reviewingBaseline}
							onclick={startBaselineReview}
						>
							<Eye class="size-3" />{reviewingBaseline ? 'Starting…' : 'Review baseline'}
						</button>
					{/if}
				</div>
			{/each}
		</div>
	{/if}
</div>
