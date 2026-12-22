<script lang="ts">
	import { page } from '$app/state';
	import { goto } from '$app/navigation';
	import { untrack } from 'svelte';
	import { toast } from 'svelte-sonner';
	import ArrowLeft from '@lucide/svelte/icons/arrow-left';
	import Gavel from '@lucide/svelte/icons/gavel';
	import History from '@lucide/svelte/icons/history';
	import Loader2 from '@lucide/svelte/icons/loader-2';
	import Square from '@lucide/svelte/icons/square';
	import Trash2 from '@lucide/svelte/icons/trash-2';
	import { Button } from '#lib/components/ui/button';
	import AgentIcon from '#lib/sf/ui/AgentIcon.svelte';
	import { fleet } from '#lib/sf/state.svelte';
	import { agentName, ago, repoLabel } from '#lib/sf/format';
	import { fmtUsd } from '#lib/sf/usageFormat';
	import { OUTCOME_LABEL, answer, costChange, footnote, leftOut, ranked, timeChange } from '#lib/sf/benchmarkBatch';
	import { rememberForNewTasks } from '#lib/sf/composerModel';
	import {
		deleteBatch,
		entryIsActive,
		getBatch,
		reviewerLabel,
		stopBatch,
		verdictLabel,
		type BatchStanding,
		type BenchmarkBatch,
		type BenchmarkEntry
	} from '#lib/sf/benchmarks';

	const id = $derived(page.params.id ?? '');
	let batch = $state<BenchmarkBatch | null>(null);
	let error = $state('');
	let busy = $state(false);

	let seq = 0;
	async function load() {
		const mine = ++seq;
		try {
			const res = await getBatch(id);
			if (mine !== seq) return;
			batch = res;
			error = '';
		} catch (e) {
			if (mine === seq) error = (e as Error).message || 'Could not load this replay';
		}
	}
	$effect(() => {
		void fleet.orgId;
		if (fleet.loaded && !fleet.needsSignIn && id)
			untrack(() => {
				// Another replay, or another organization: don't leave the last one on screen.
				batch = null;
				error = '';
				void load();
			});
	});
	$effect(() => {
		if (!batch?.active) return;
		const timer = setInterval(() => void load(), 5000);
		return () => clearInterval(timer);
	});

	const name = (x: { agent: BatchStanding['agent']; model: string }) => x.model || agentName(x.agent);
	const standings = $derived(ranked(batch?.standings ?? []));
	const done = $derived(batch ? batch.benchmarks.filter((b) => !b.entries.some(entryIsActive)).length : 0);
	const candidates = $derived(batch?.benchmarks[0]?.entries.filter((e) => !e.is_baseline) ?? []);

	const BADGE = {
		running: 'bg-muted text-muted-foreground',
		too_few: 'bg-muted text-muted-foreground',
		holds_up: 'bg-emerald-500/10 text-emerald-700 dark:text-emerald-400',
		falls_short: 'bg-amber-500/10 text-amber-700 dark:text-amber-400'
	};

	function verdict(e: BenchmarkEntry | undefined): { text: string; tone: string; why?: string } {
		const muted = 'text-muted-foreground';
		if (!e) return { text: '—', tone: muted };
		if (entryIsActive(e)) return { text: e.status === 'succeeded' ? 'Reviewing' : e.status === 'running' ? 'Running' : 'Queued', tone: muted };
		const why = leftOut(e);
		if (why) return { text: 'Left out', tone: muted, why };
		const v = e.verdict?.verdict;
		if (v === 'ship') return { text: verdictLabel(v), tone: 'text-emerald-600 dark:text-emerald-400' };
		if (v === 'fix') return { text: verdictLabel(v), tone: 'text-amber-600 dark:text-amber-400' };
		if (v === 'start_over') return { text: verdictLabel(v), tone: 'text-red-600 dark:text-red-400' };
		if (e.status === 'failed') return { text: 'Failed', tone: 'text-red-600 dark:text-red-400' };
		return { text: e.status === 'stopped' ? 'Stopped' : 'Not judged', tone: muted };
	}

	async function use(s: BatchStanding) {
		if (!rememberForNewTasks(s)) {
			toast.error("This browser blocks storage, so the choice can't be kept");
			return;
		}
		toast.success(`New tasks start with ${name(s)}`, { description: 'You can still pick another model for any task.' });
		await goto('#/');
	}

	async function act(what: 'stop' | 'remove') {
		if (busy) return;
		busy = true;
		try {
			if (what === 'stop') {
				const stopped = await stopBatch(id);
				// A refresh that started before the stop still says it is running.
				seq++;
				batch = stopped;
				error = '';
			} else {
				await deleteBatch(id);
				await goto('#/benchmarks');
			}
		} catch (e) {
			toast.error(what === 'stop' ? 'Could not stop the replay' : 'Could not remove the replay', { description: (e as Error).message });
		} finally {
			busy = false;
		}
	}
</script>

<svelte:head><title>Replayed tasks · Sidefleet</title></svelte:head>

<div class="mx-auto flex w-full max-w-5xl flex-col gap-5 px-4 py-6 sm:px-6">
	<div class="flex items-center justify-between gap-2">
		<a href="#/benchmarks" class="inline-flex items-center gap-1.5 text-xs text-muted-foreground hover:text-foreground">
			<ArrowLeft class="size-3.5" />All benchmarks
		</a>
		{#if batch}
			<div class="flex items-center gap-1.5">
				{#if batch.active}
					<Button variant="outline" size="sm" class="gap-1.5" disabled={busy} onclick={() => act('stop')}><Square class="size-3" />Stop all</Button>
				{/if}
				<Button variant="ghost" size="icon" class="size-8 text-muted-foreground hover:text-destructive" aria-label={batch.active ? 'Stop and remove this replay' : 'Remove this replay'} title={batch.active ? 'Stop and remove' : 'Remove'} disabled={busy} onclick={() => act('remove')}>
					<Trash2 class="size-4" />
				</Button>
			</div>
		{/if}
	</div>

	{#if error && !batch}
		<div class="flex items-center justify-between gap-3 rounded-lg border border-destructive/30 bg-destructive/5 px-4 py-3 text-sm text-destructive">
			{error}
			<Button variant="outline" size="sm" onclick={() => load()}>Try again</Button>
		</div>
	{:else if !batch}
		<div class="h-40 animate-pulse rounded-xl bg-muted"></div>
	{:else}
		{#if error}
			<div class="rounded-lg border border-destructive/30 bg-destructive/5 px-4 py-3 text-sm text-destructive">Couldn't refresh: {error}</div>
		{/if}
		<header class="flex flex-col gap-2">
			<h1 class="flex items-center gap-2 text-xl font-semibold tracking-tight">
				<History class="size-5 shrink-0 text-muted-foreground" />{batch.benchmarks.length} past task{batch.benchmarks.length === 1 ? '' : 's'}, replayed
			</h1>
			<div class="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
				<span>{batch.repos.map(repoLabel).join(', ')}</span><span>·</span><span>{ago(batch.created_at)}</span>
				{#if batch.active}
					<span>·</span>
					<span class="inline-flex items-center gap-1.5 font-medium text-foreground"><Loader2 class="size-3 animate-spin" />{done} of {batch.benchmarks.length} tasks finished</span>
				{/if}
			</div>
			{#if batch.judge}
				<div class="flex items-start gap-1.5 text-xs text-muted-foreground">
					<Gavel class="mt-px size-3.5 shrink-0" />
					<span>Judged by <span class="font-medium text-foreground">{reviewerLabel(batch.judge.agent, batch.judge.model)}</span>, your originals included. It isn't told who did the work.</span>
				</div>
			{/if}
		</header>

		<div class="grid gap-3 {standings.length > 1 ? 'md:grid-cols-2' : ''}">
			{#each standings as s, i (i)}
				{@const note = footnote(s)}
				{@const cost = costChange(s)}
				{@const time = timeChange(s)}
				<section class="flex flex-col gap-3 rounded-xl border bg-card p-4" aria-label={name(s)}>
					<div class="flex items-start justify-between gap-2">
						<div class="flex min-w-0 items-center gap-2.5">
							<AgentIcon agent={s.agent} class="size-5 shrink-0" />
							<div class="min-w-0">
								<h2 class="font-medium [overflow-wrap:anywhere]">{name(s)}</h2>
								<div class="text-xs text-muted-foreground">{agentName(s.agent)}{s.effort ? ` · ${s.effort}` : ''}</div>
							</div>
						</div>
						<span class="shrink-0 rounded-full px-2 py-0.5 text-xs font-medium {BADGE[s.outcome]}">{OUTCOME_LABEL[s.outcome]}</span>
					</div>
					<p class="text-[15px] leading-snug">{answer(s)}</p>
					{#if cost || time}
						<dl class="grid grid-cols-2 gap-3 text-xs">
							{#if cost}
								<div>
									<dt class="text-muted-foreground">Estimated cost</dt>
									<dd class="tnum"><span class="font-medium">{cost}</span><br />{fmtUsd(s.cost_usd)} vs {fmtUsd(s.original_cost_usd)}</dd>
								</div>
							{/if}
							{#if time}
								<div>
									<dt class="text-muted-foreground">Time</dt>
									<dd class="font-medium">{time}</dd>
								</div>
							{/if}
						</dl>
					{/if}
					{#if note && s.outcome !== 'running'}
						<p class="text-xs text-muted-foreground">{note}</p>
					{/if}
					{#if s.outcome !== 'running'}
						<Button variant={s.outcome === 'holds_up' ? 'default' : 'outline'} size="sm" class="mt-auto w-fit" onclick={() => use(s)}>Use for new tasks</Button>
					{/if}
				</section>
			{/each}
		</div>

		<section class="overflow-x-auto rounded-xl border bg-card" aria-label="Task by task">
			<table class="w-full border-collapse text-left text-sm">
				<thead>
					<tr class="border-b text-xs text-muted-foreground">
						<th class="px-4 py-2.5 font-medium">Task</th>
						<th class="px-3 py-2.5 font-medium">Original</th>
						{#each candidates as c (c.position)}
							<th class="max-w-40 px-3 py-2.5 font-medium [overflow-wrap:anywhere]">{name(c)}</th>
						{/each}
					</tr>
				</thead>
				<tbody class="divide-y">
					{#each batch.benchmarks as b (b.id)}
						{@const original = b.entries.find((e) => e.is_baseline)}
						<tr class="hover:bg-muted/30">
							<td class="px-4 py-2.5">
								<a href="#/benchmarks/{b.id}" class="line-clamp-2 font-medium hover:underline">{b.title || b.task}</a>
								{#if original}<div class="text-xs text-muted-foreground">{name(original)}</div>{/if}
							</td>
							{#each [original, ...candidates.map((c) => b.entries.find((e) => !e.is_baseline && e.position === c.position))] as e, i (i)}
								{@const v = verdict(e)}
								<td class="px-3 py-2.5 text-xs font-medium whitespace-nowrap {v.tone}" title={v.why}>{v.text}</td>
							{/each}
						</tr>
					{/each}
				</tbody>
			</table>
		</section>

		<p class="text-xs text-muted-foreground">
			"Holds up" means it shipped at least as many tasks as your originals, and at least half. That's a small sample from one judge, so
			read a few diffs before you switch. Costs are at API prices: on a flat plan, a cheaper model saves usage limits, not dollars.
		</p>
	{/if}
</div>
