<script lang="ts">
	// "Replay last 10": run a repo's recent tasks on other models for one combined answer.
	import { untrack } from 'svelte';
	import { goto } from '$app/navigation';
	import { toast } from 'svelte-sonner';
	import * as Select from '#lib/components/ui/select';
	import { Button } from '#lib/components/ui/button';
	import Plus from '@lucide/svelte/icons/plus';
	import Trash2 from '@lucide/svelte/icons/trash-2';
	import { fleet } from '../state.svelte';
	import { AGENTS, agentName, ago, defaultModel, hasAgent, machineModels, modelValid, repoKey, repoLabel } from '../format';
	import { createBatch, listReplayable, type ReplayableTask } from '../benchmarks';
	import type { AgentId } from '../types';
	import AgentIcon from '../ui/AgentIcon.svelte';
	import AgentModelPicker from '../ui/AgentModelPicker.svelte';
	import RepoMenu from '../ui/RepoMenu.svelte';

	interface DraftTarget {
		key: number;
		agent: AgentId;
		model: string;
		effort: string;
	}

	let {
		startRepo,
		pick,
		onclose
	}: {
		startRepo: string;
		/** The next model worth trying on these machines. */
		pick: (machines: typeof fleet.mine, existing: DraftTarget[]) => DraftTarget;
		onclose: () => void;
	} = $props();

	const MAX_TARGETS = 3;
	const ENOUGH = 5;

	// Offline machines count too: a replay waits until its machine is back.
	const repos = $derived(
		[...new Set(fleet.mine.flatMap((w) => (w.capabilities.repos ?? []).map(repoKey)))]
			.filter(Boolean)
			.sort((a, b) => repoLabel(a).localeCompare(repoLabel(b)))
	);
	let repo = $state(untrack(() => startRepo || repos[0] || ''));
	let tasks = $state<ReplayableTask[] | null>(null);
	let loadError = $state('');
	let skipped = $state<string[]>([]);
	let targets = $state<DraftTarget[]>([]);
	let reviewer = $state<'auto' | AgentId>('auto');
	let busy = $state(false);

	// Replays run where each task's starting files are.
	const machines = $derived(fleet.mine.filter((w) => (tasks ?? []).some((t) => t.worker_id === w.id)));

	$effect(() => {
		const r = repo;
		let stale = false;
		tasks = null;
		loadError = '';
		skipped = [];
		if (!r) return;
		listReplayable(r)
			.then((found) => {
				if (stale) return;
				tasks = found;
				if (found.length && !targets.length) targets = [pick(fleet.mine.filter((w) => found.some((t) => t.worker_id === w.id)), [])];
			})
			.catch((e: Error) => {
				if (!stale) loadError = e.message || 'Could not load your past tasks';
			});
		return () => (stale = true);
	});

	/** The first chosen agent the task's machine doesn't have. */
	const missing = (t: ReplayableTask) => targets.find((x) => !t.agents.includes(x.agent))?.agent;
	const chosen = $derived((tasks ?? []).filter((t) => !skipped.includes(t.id) && !missing(t)));
	/** A machine that would have to judge its replays but doesn't have this agent. */
	const cantJudge = (a: AgentId) => machines.find((w) => chosen.some((t) => t.worker_id === w.id) && !hasAgent(w, a))?.display_name;
	// Another repo or task can bring in a machine without the chosen judge.
	$effect(() => {
		if (reviewer !== 'auto' && cantJudge(reviewer)) reviewer = 'auto';
	});
	const offline = $derived([...new Set(chosen.filter((t) => !fleet.mine.find((w) => w.id === t.worker_id)?.online).map((t) => t.machine))]);
	const canStart = $derived(!busy && chosen.length > 0 && targets.length > 0 && targets.every((t) => modelValid(t.agent, t.model)));

	function toggle(id: string) {
		skipped = skipped.includes(id) ? skipped.filter((x) => x !== id) : [...skipped, id];
	}

	async function start(e: Event) {
		e.preventDefault();
		if (!canStart) return;
		busy = true;
		try {
			const batch = await createBatch(
				chosen.map((t) => t.id),
				targets.map((t) => ({ agent: t.agent, model: t.model, effort: t.effort || undefined })),
				reviewer === 'auto' ? 'auto' : { agent: reviewer, model: '' }
			);
			onclose();
			void fleet.refresh();
			await goto(`#/benchmarks/batches/${batch.id}`);
		} catch (err) {
			toast.error('Could not start the replay', { description: (err as Error).message });
		} finally {
			busy = false;
		}
	}
</script>

<form class="flex min-w-0 flex-col gap-4" onsubmit={start}>
	<div class="flex flex-wrap items-center justify-between gap-2">
		<RepoMenu value={repo} {repos} onpick={(r) => (repo = r)} triggerClass="max-w-[18rem] border bg-card" />
		{#if tasks?.length}
			<span class="text-xs text-muted-foreground">{chosen.length} of {tasks.length} selected</span>
		{/if}
	</div>

	{#if loadError}
		<p class="rounded-lg border border-destructive/30 bg-destructive/5 px-3 py-2 text-xs text-destructive">{loadError}</p>
	{:else if !repo}
		<div class="rounded-lg border border-dashed px-4 py-8 text-center text-xs text-muted-foreground">
			{repos.length ? 'Choose a repo to see your past tasks in it.' : 'Connect a machine first. Replays run on your own machines.'}
		</div>
	{:else if tasks === null}
		<div class="h-40 animate-pulse rounded-lg bg-muted"></div>
	{:else if !tasks.length}
		<div class="rounded-lg border border-dashed px-4 py-8 text-center text-xs text-muted-foreground">
			No past tasks in {repo ? repoLabel(repo) : 'this repo'} can be replayed fairly yet. A task counts when it was a single message,
			worked in its own worktree and changed files.
		</div>
	{:else}
		<div class="flex max-h-[13rem] flex-col overflow-y-auto rounded-lg border">
			{#each tasks as t (t.id)}
				{@const lacks = missing(t)}
				<label class="flex items-center gap-3 border-b px-3 py-2 text-xs last:border-b-0 {lacks ? 'opacity-60' : 'cursor-pointer hover:bg-muted/40'}">
					<input type="checkbox" class="size-4 shrink-0 accent-foreground" checked={!lacks && !skipped.includes(t.id)} disabled={!!lacks} onchange={() => toggle(t.id)} />
					<span class="min-w-0 flex-1">
						<span class="block truncate text-[13px] font-medium">{t.title}</span>
						<span class="flex items-center gap-1.5 text-muted-foreground">
							<AgentIcon agent={t.agent} class="size-3" />
							<span class="truncate">{lacks ? `${agentName(lacks)} isn't on ${t.machine}` : `${t.model || agentName(t.agent)} · ${ago(t.created_at)}`}</span>
						</span>
					</span>
				</label>
			{/each}
		</div>

		<div class="flex flex-col gap-2">
			<div class="flex items-center justify-between">
				<span class="text-xs font-medium text-muted-foreground">Replay them on</span>
				{#if targets.length < MAX_TARGETS}
					<Button type="button" variant="outline" size="sm" class="h-7 gap-1 px-2.5 text-xs" onclick={() => (targets = [...targets, pick(machines, targets)])}>
						<Plus class="size-3.5" />Add model
					</Button>
				{/if}
			</div>
			{#each targets as t (t.key)}
				<div class="flex items-center gap-2 rounded-lg border bg-card px-2.5 py-1.5">
					<div class="flex min-w-0 flex-1 flex-wrap items-center gap-1">
						<AgentModelPicker
							bind:agent={t.agent}
							bind:model={t.model}
							bind:effort={t.effort}
							models={machineModels(machines, t.agent)}
							id={`batch-model-${t.key}`}
							unavailable={(a) => (machines.some((w) => hasAgent(w, a)) ? '' : 'Not on the machines that ran these tasks')}
							onagent={(a) => {
								t.model = a === 'opencode' ? (machineModels(machines, a)[0] ?? '') : defaultModel(a);
								t.effort = '';
							}}
						/>
					</div>
					{#if targets.length > 1}
						<Button type="button" variant="ghost" size="icon" class="size-7 shrink-0 text-muted-foreground hover:text-destructive" aria-label="Remove model" onclick={() => (targets = targets.filter((x) => x.key !== t.key))}>
							<Trash2 class="size-3.5" />
						</Button>
					{/if}
				</div>
			{/each}
		</div>

		<p class="text-xs text-muted-foreground">
			Starts {chosen.length * targets.length} replays and up to {chosen.length * (targets.length + 1)} reviews on your own accounts. Your
			other tasks go first. Replays are told not to push, open pull requests or deploy.
			{#if chosen.length && chosen.length < ENOUGH}
				<span class="text-foreground">It takes at least {ENOUGH} tasks for an answer.</span>
			{/if}
			{#if offline.length}
				<span class="text-foreground">{offline.join(', ')} {offline.length === 1 ? 'is' : 'are'} offline, so those wait until it's back.</span>
			{/if}
		</p>
	{/if}

	<div class="flex flex-wrap items-center justify-between gap-3 border-t pt-3">
		<div class="flex items-center gap-2">
			<span class="text-xs text-muted-foreground">Judge</span>
			<Select.Root type="single" value={reviewer} onValueChange={(v) => (reviewer = v as 'auto' | AgentId)}>
				<Select.Trigger size="sm" class="h-8 rounded-full border-transparent bg-muted text-xs shadow-none">
					{reviewer === 'auto' ? 'Auto (an agent not being compared)' : agentName(reviewer)}
				</Select.Trigger>
				<Select.Content>
					<Select.Item value="auto" label="Auto (an agent not being compared)">Auto (an agent not being compared)</Select.Item>
					{#each AGENTS as a (a.id)}
						{@const lacks = cantJudge(a.id)}
						<Select.Item value={a.id} label={agentName(a.id)} disabled={!!lacks}>{agentName(a.id)}{lacks ? ` (not on ${lacks})` : ''}</Select.Item>
					{/each}
				</Select.Content>
			</Select.Root>
		</div>
		<div class="flex items-center gap-2">
			<Button type="button" variant="ghost" size="sm" onclick={onclose}>Cancel</Button>
			<Button type="submit" size="sm" disabled={!canStart}>
				{busy ? 'Starting…' : `Replay ${chosen.length} task${chosen.length === 1 ? '' : 's'}`}
			</Button>
		</div>
	</div>
</form>
