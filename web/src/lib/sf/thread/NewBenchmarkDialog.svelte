<script lang="ts">
	import { untrack } from 'svelte';
	import { goto } from '$app/navigation';
	import { toast } from 'svelte-sonner';
	import * as Dialog from '#lib/components/ui/dialog';
	import * as Select from '#lib/components/ui/select';
	import { Button } from '#lib/components/ui/button';
	import { Input } from '#lib/components/ui/input';
	import { Textarea } from '#lib/components/ui/textarea';
	import Plus from '@lucide/svelte/icons/plus';
	import Trash2 from '@lucide/svelte/icons/trash-2';
	import Scale from '@lucide/svelte/icons/scale';
	import Search from '@lucide/svelte/icons/search';
	import { fleet } from '../state.svelte';
	import { prefs } from '../prefs.svelte';
	import {
		PERMISSIONS,
		agentName,
		ago,
		defaultModel,
		hasAgent,
		machineModels,
		modelValid,
		repoKey,
		repoLabel
	} from '../format';
	import { createBenchmark, replayRun, type ReplayTarget } from '../benchmarks';
	import type { AgentId, RunSummary } from '../types';
	import AgentIcon from '../ui/AgentIcon.svelte';
	import AgentModelPicker from '../ui/AgentModelPicker.svelte';
	import RepoMenu from '../ui/RepoMenu.svelte';
	import { recentRepos } from '../repoMenu';
	import BatchReplayForm from './BatchReplayForm.svelte';

	let { open = $bindable(false) }: { open: boolean } = $props();

	type Tab = 'new' | 'replay' | 'batch';
	interface DraftTarget {
		key: number;
		agent: AgentId;
		model: string;
		effort: string;
	}

	let tab = $state<Tab>('new');
	let nextKey = 1;

	// New task tab state
	let repo = $state('');
	let task = $state('');
	let permissionMode = $state('acceptEdits');
	let newTargets = $state<DraftTarget[]>([]);

	// Replay past task tab state
	let search = $state('');
	let selectedRun = $state<RunSummary | null>(null);
	let replayTargets = $state<DraftTarget[]>([]);

	// Shared state
	let reviewerMode = $state<'auto' | 'off' | AgentId>('auto');
	let busy = $state(false);

	const availableRepos = $derived.by(() => {
		const set = new Set<string>();
		for (const w of fleet.myOnline) {
			for (const r of w.capabilities.repos ?? []) {
				const k = repoKey(r);
				if (k) set.add(k);
			}
		}
		return Array.from(set).sort((a, b) => repoLabel(a).localeCompare(repoLabel(b)));
	});

	const eligibleTasks = $derived(
		fleet.runs.filter(
			(r) =>
				!fleet.othersRun(r) &&
				r.kind === 'agent' &&
				!r.review_of &&
				(r.status === 'succeeded' || r.status === 'failed' || r.status === 'stopped')
		)
	);

	const filteredTasks = $derived.by(() => {
		const q = search.trim().toLowerCase();
		if (!q) return eligibleTasks.slice(0, 30);
		return eligibleTasks
			.filter(
				(r) =>
					(r.title ?? '').toLowerCase().includes(q) ||
					r.task.toLowerCase().includes(q) ||
					repoLabel(r.repo).toLowerCase().includes(q)
			)
			.slice(0, 30);
	});

	const newRepoMachines = $derived(
		repo
			? fleet.myOnline.filter((w) => (w.capabilities.repos ?? []).some((r) => repoKey(r) === repo || r.name === repo))
			: fleet.myOnline
	);

	const replayRepoMachines = $derived(
		selectedRun
			? fleet.mine.filter(
					(w) =>
						w.id === selectedRun!.worker_id ||
						(w.online &&
							(w.capabilities.repos ?? []).some(
								(r) => repoKey(r) === selectedRun!.repo || r.name === selectedRun!.repo
							))
				)
			: []
	);

	function poolFor(
		machines: typeof fleet.mine,
		exclude?: { agent: AgentId; model: string },
		preferFrontierFirst = false
	): Array<{ agent: AgentId; model: string }> {
		const pool: Array<{ agent: AgentId; model: string }> = [];
		const push = (agent: AgentId, model: string) => {
			if (exclude && agent === exclude.agent && model === exclude.model) return;
			if (!pool.some((p) => p.agent === agent && p.model === model)) {
				pool.push({ agent, model });
			}
		};
		const order: AgentId[] = preferFrontierFirst
			? ['claude', 'opencode', 'codex', 'antigravity']
			: ['opencode', 'codex', 'antigravity', 'claude'];
		for (const a of order) {
			if (!machines.some((w) => hasAgent(w, a))) continue;
			const ms = machineModels(machines, a);
			if (a === 'opencode' && ms.length) {
				for (const m of ms.slice(0, 6)) push(a, m);
			} else if (a === 'claude') {
				for (const m of ['sonnet', 'opus', 'haiku']) push(a, m);
			} else {
				push(a, defaultModel(a));
				for (const m of ms.slice(0, 3)) push(a, m);
			}
		}
		return pool;
	}

	function pickNext(
		machines: typeof fleet.mine,
		existing: DraftTarget[],
		exclude?: { agent: AgentId; model: string },
		preferFrontierFirst = false
	): DraftTarget {
		const pool = poolFor(machines, exclude, preferFrontierFirst);
		const next = pool.find((p) => !existing.some((e) => e.agent === p.agent && e.model === p.model));
		if (next) return { key: nextKey++, agent: next.agent, model: next.model, effort: '' };
		const fallback: AgentId = existing[0]?.agent === 'claude' ? 'opencode' : 'claude';
		const ms = machineModels(machines, fallback);
		return {
			key: nextKey++,
			agent: fallback,
			model: fallback === 'opencode' && ms.length ? ms[0] : defaultModel(fallback),
			effort: ''
		};
	}

	// Reset only when the dialog opens. The fleet refreshes every few seconds, and reading it here
	// without untrack would throw away the user's picks each time.
	$effect(() => {
		if (!open) return;
		untrack(() => {
			tab = 'new';
			task = '';
			search = '';
			selectedRun = null;
			reviewerMode = 'auto';
			permissionMode = PERMISSIONS.some((p) => p.id === prefs.permission && p.id !== 'ask')
				? prefs.permission
				: 'acceptEdits';
			if (!repo || !availableRepos.includes(repo)) repo = startingRepo();
			const machines = repo
				? fleet.myOnline.filter((w) => (w.capabilities.repos ?? []).some((r) => repoKey(r) === repo || r.name === repo))
				: fleet.myOnline;
			const first = pickNext(machines, [], undefined, true);
			const second = pickNext(machines, [first], undefined, false);
			newTargets = [first, second];
			replayTargets = [];
		});
	});

	/** The repo you're working in: the composer's, else your latest task's, else a pinned one. */
	function startingRepo(): string {
		let last = '';
		try { last = localStorage.getItem('sidefleet_repo') ?? ''; } catch { /* storage blocked */ }
		const mine = fleet.runs.filter((r) => !fleet.othersRun(r) && r.kind === 'agent');
		const pinned = [...(fleet.added ?? [])].sort((a, b) => repoLabel(a).localeCompare(repoLabel(b)));
		return [last, ...recentRepos(mine, 10), ...pinned].find((r) => availableRepos.includes(r)) ?? availableRepos[0] ?? '';
	}

	function selectPastTask(r: RunSummary) {
		selectedRun = r;
		const machines = fleet.mine.filter(
			(w) =>
				w.id === r.worker_id ||
				(w.online && (w.capabilities.repos ?? []).some((x) => repoKey(x) === r.repo || x.name === r.repo))
		);
		replayTargets = [pickNext(machines, [], { agent: r.agent, model: r.model }, false)];
	}

	function addNewTarget() {
		if (newTargets.length >= 6) return;
		newTargets = [...newTargets, pickNext(newRepoMachines, newTargets, undefined, false)];
	}

	function removeNewTarget(key: number) {
		if (newTargets.length <= 2) return;
		newTargets = newTargets.filter((t) => t.key !== key);
	}

	function addReplayTarget() {
		if (!selectedRun || replayTargets.length >= 6) return;
		replayTargets = [
			...replayTargets,
			pickNext(replayRepoMachines, replayTargets, { agent: selectedRun.agent, model: selectedRun.model }, false)
		];
	}

	function removeReplayTarget(key: number) {
		if (replayTargets.length <= 1) return;
		replayTargets = replayTargets.filter((t) => t.key !== key);
	}

	const canSubmitNew = $derived(
		!busy &&
			!!repo &&
			!!task.trim() &&
			newTargets.length >= 2 &&
			newTargets.length <= 6 &&
			newTargets.every((t) => modelValid(t.agent, t.model) && newRepoMachines.some((w) => hasAgent(w, t.agent)))
	);

	const canSubmitReplay = $derived(
		!busy &&
			!!selectedRun &&
			replayTargets.length >= 1 &&
			replayTargets.length <= 6 &&
			replayTargets.every((t) => modelValid(t.agent, t.model) && replayRepoMachines.some((w) => hasAgent(w, t.agent)))
	);

	function reviewerPayload() {
		return reviewerMode === 'auto'
			? 'auto'
			: reviewerMode === 'off'
				? 'off'
				: { agent: reviewerMode, model: '' };
	}

	async function submit(e: Event) {
		e.preventDefault();
		if (tab === 'new') {
			if (!canSubmitNew) return;
			busy = true;
			try {
				const targets: ReplayTarget[] = newTargets.map((t) => ({
					agent: t.agent,
					model: t.model,
					effort: t.effort || undefined
				}));
				const bench = await createBenchmark({
					repo,
					task: task.trim(),
					targets,
					reviewer: reviewerPayload(),
					permissionMode
				});
				open = false;
				void fleet.refresh();
				await goto(`#/benchmarks/${bench.id}`);
			} catch (err) {
				toast.error('Could not start benchmark', { description: (err as Error).message });
			} finally {
				busy = false;
			}
		} else {
			if (!canSubmitReplay || !selectedRun) return;
			busy = true;
			try {
				const targets: ReplayTarget[] = replayTargets.map((t) => ({
					agent: t.agent,
					model: t.model,
					effort: t.effort || undefined
				}));
				const bench = await replayRun(selectedRun.id, targets, reviewerPayload());
				open = false;
				void fleet.refresh();
				await goto(`#/benchmarks/${bench.id}`);
			} catch (err) {
				toast.error('Could not start benchmark', { description: (err as Error).message });
			} finally {
				busy = false;
			}
		}
	}
</script>

<Dialog.Root bind:open>
	<Dialog.Content class="sm:max-w-[42rem]">
		<Dialog.Header>
			<Dialog.Title class="flex items-center gap-2"><Scale class="size-4" />New benchmark</Dialog.Title>
			<Dialog.Description>
				Race frontier and open-weight models in parallel worktrees and compare repo checks, review verdicts, and cost.
			</Dialog.Description>
		</Dialog.Header>

		<!-- Segmented switcher -->
		<div class="grid grid-cols-3 gap-1 rounded-lg bg-muted p-1 text-xs font-medium">
			<button
				type="button"
				class="rounded-md py-1.5 transition-colors {tab === 'new'
					? 'bg-background text-foreground shadow-xs'
					: 'text-muted-foreground hover:text-foreground'}"
				onclick={() => (tab = 'new')}
			>
				New task
			</button>
			<button
				type="button"
				class="rounded-md py-1.5 transition-colors {tab === 'replay'
					? 'bg-background text-foreground shadow-xs'
					: 'text-muted-foreground hover:text-foreground'}"
				onclick={() => (tab = 'replay')}
			>
				Replay past task
			</button>
			<button
				type="button"
				class="rounded-md py-1.5 transition-colors {tab === 'batch'
					? 'bg-background text-foreground shadow-xs'
					: 'text-muted-foreground hover:text-foreground'}"
				onclick={() => (tab = 'batch')}
			>
				Replay last 10
			</button>
		</div>

		{#if tab === 'batch'}
			<BatchReplayForm startRepo={repo} pick={pickNext} onclose={() => (open = false)} />
		{:else}
		<form class="flex min-w-0 flex-col gap-4" onsubmit={submit}>
			{#if tab === 'new'}
				<div class="flex flex-col gap-2.5">
					<div class="flex flex-wrap items-center gap-2">
						<RepoMenu value={repo} repos={availableRepos} onpick={(r) => (repo = r)} triggerClass="max-w-[18rem] border bg-card" />

						<Select.Root type="single" value={permissionMode} onValueChange={(v) => (permissionMode = v)}>
							<Select.Trigger size="sm" class="h-8 rounded-full border-transparent bg-muted px-3 text-xs shadow-none">
								{PERMISSIONS.find((p) => p.id === permissionMode)?.name ?? 'Read & edit files'}
							</Select.Trigger>
							<Select.Content>
								{#each PERMISSIONS.filter((p) => p.id !== 'ask') as p (p.id)}
									<Select.Item value={p.id} label={p.name}>{p.name}</Select.Item>
								{/each}
							</Select.Content>
						</Select.Root>
					</div>

					<Textarea
						bind:value={task}
						rows={3}
						placeholder="Describe the coding task to race across models (e.g. Add rate limiting to POST /v1/login and cover it with unit tests)..."
						class="resize-none text-sm"
					/>
				</div>

				<div class="flex flex-col gap-2">
					<div class="flex items-center justify-between">
						<span class="text-xs font-medium text-muted-foreground">Models to race ({newTargets.length}/6)</span>
						{#if newTargets.length < 6}
							<Button type="button" variant="outline" size="sm" class="h-7 gap-1 px-2.5 text-xs" onclick={addNewTarget}>
								<Plus class="size-3.5" />Add model
							</Button>
						{/if}
					</div>

					{#each newTargets as t, i (t.key)}
						<div class="flex items-center gap-2 rounded-lg border bg-card px-2.5 py-1.5">
							{#if i === 0}
								<span class="shrink-0 rounded bg-muted px-1.5 py-0.5 text-[10px] font-medium text-muted-foreground">Baseline</span>
							{:else}
								<span class="tnum w-4 shrink-0 text-center text-[11px] text-muted-foreground">{i + 1}</span>
							{/if}
							<div class="flex min-w-0 flex-1 flex-wrap items-center gap-1">
								<AgentModelPicker
									bind:agent={t.agent}
									bind:model={t.model}
									bind:effort={t.effort}
									models={machineModels(newRepoMachines, t.agent)}
									id={`new-bench-model-${t.key}`}
									unavailable={(a) =>
										newRepoMachines.some((w) => hasAgent(w, a))
											? ''
											: `Not installed on online machines${repo ? ` with ${repoLabel(repo)}` : ''}`}
									onagent={(a) => {
										const ms = machineModels(newRepoMachines, a);
										const unused = ms.find(
											(m) => !newTargets.some((o) => o.key !== t.key && o.agent === a && o.model === m)
										);
										t.model = a === 'opencode' && ms.length ? (unused ?? ms[0]) : defaultModel(a);
										t.effort = '';
									}}
								/>
							</div>
							{#if newTargets.length > 2}
								<Button
									type="button"
									variant="ghost"
									size="icon"
									class="size-7 shrink-0 text-muted-foreground hover:text-destructive"
									aria-label="Remove model"
									onclick={() => removeNewTarget(t.key)}
								>
									<Trash2 class="size-3.5" />
								</Button>
							{/if}
						</div>
					{/each}
				</div>
			{:else if !selectedRun}
				<div class="flex flex-col gap-2.5">
					<div class="relative">
						<Search class="pointer-events-none absolute top-2.5 left-2.5 size-3.5 text-muted-foreground" />
						<Input bind:value={search} placeholder="Search finished tasks by title or repo…" class="h-8 pl-8 text-xs" />
					</div>
					{#if !filteredTasks.length}
						<div class="rounded-lg border border-dashed px-4 py-8 text-center text-xs text-muted-foreground">
							{eligibleTasks.length ? 'No matching tasks.' : 'No finished tasks yet — switch to New task to start one.'}
						</div>
					{:else}
						<div class="flex max-h-[18rem] flex-col gap-1.5 overflow-y-auto pr-1">
							{#each filteredTasks as r (r.id)}
								<button
									type="button"
									class="flex items-center justify-between gap-3 rounded-lg border bg-card px-3 py-2 text-left transition-colors hover:border-foreground/30 hover:bg-muted/40"
									onclick={() => selectPastTask(r)}
								>
									<div class="min-w-0 flex-1">
										<div class="truncate text-sm font-medium">{r.title || r.task}</div>
										<div class="mt-0.5 flex items-center gap-1.5 text-xs text-muted-foreground">
											<AgentIcon agent={r.agent} class="size-3" />
											<span class="min-w-0 truncate">{r.model || agentName(r.agent)}</span>
											<span>·</span>
											<span class="shrink-0">{repoLabel(r.repo)}</span>
											<span>·</span>
											<span class="shrink-0">{ago(r.created_at)}</span>
										</div>
									</div>
									<span class="shrink-0 text-xs font-medium text-muted-foreground">Select →</span>
								</button>
							{/each}
						</div>
					{/if}
				</div>
			{:else}
				<div class="flex items-center justify-between gap-3 rounded-lg border bg-muted/40 px-3 py-2 text-xs">
					<div class="flex min-w-0 items-center gap-2">
						<AgentIcon agent={selectedRun.agent} class="size-3.5 shrink-0" />
						<div class="min-w-0">
							<div class="truncate font-medium text-foreground">{selectedRun.title || selectedRun.task}</div>
							<div class="text-[11px] text-muted-foreground">
								Baseline: {selectedRun.model || agentName(selectedRun.agent)} · {repoLabel(selectedRun.repo)}
							</div>
						</div>
					</div>
					<button
						type="button"
						class="shrink-0 text-xs text-muted-foreground underline-offset-2 hover:text-foreground hover:underline"
						onclick={() => (selectedRun = null)}
					>
						Change
					</button>
				</div>

				<div class="flex flex-col gap-2">
					<div class="flex items-center justify-between">
						<span class="text-xs font-medium text-muted-foreground">Candidates ({replayTargets.length}/6)</span>
						{#if replayTargets.length < 6}
							<Button type="button" variant="outline" size="sm" class="h-7 gap-1 px-2.5 text-xs" onclick={addReplayTarget}>
								<Plus class="size-3.5" />Add model
							</Button>
						{/if}
					</div>

					{#each replayTargets as t, i (t.key)}
						<div class="flex items-center gap-2 rounded-lg border bg-card px-2.5 py-1.5">
							<span class="tnum w-4 shrink-0 text-center text-[11px] text-muted-foreground">{i + 1}</span>
							<div class="flex min-w-0 flex-1 flex-wrap items-center gap-1">
								<AgentModelPicker
									bind:agent={t.agent}
									bind:model={t.model}
									bind:effort={t.effort}
									models={machineModels(replayRepoMachines, t.agent)}
									id={`replay-bench-model-${t.key}`}
									unavailable={(a) =>
										replayRepoMachines.some((w) => hasAgent(w, a))
											? ''
											: `Not installed on machines with ${repoLabel(selectedRun!.repo)}`}
									onagent={(a) => {
										const ms = machineModels(replayRepoMachines, a);
										const unused = ms.find(
											(m) => !replayTargets.some((o) => o.key !== t.key && o.agent === a && o.model === m)
										);
										t.model = a === 'opencode' && ms.length ? (unused ?? ms[0]) : defaultModel(a);
										t.effort = '';
									}}
								/>
							</div>
							{#if replayTargets.length > 1}
								<Button
									type="button"
									variant="ghost"
									size="icon"
									class="size-7 shrink-0 text-muted-foreground hover:text-destructive"
									aria-label="Remove model"
									onclick={() => removeReplayTarget(t.key)}
								>
									<Trash2 class="size-3.5" />
								</Button>
							{/if}
						</div>
					{/each}
				</div>
			{/if}

			{#if tab === 'new' || selectedRun}
				<div class="flex flex-wrap items-center justify-between gap-3 border-t pt-3">
					<div class="flex items-center gap-2">
						<span class="text-xs text-muted-foreground">Grader</span>
						<Select.Root
							type="single"
							value={reviewerMode}
							onValueChange={(v) => (reviewerMode = v as 'auto' | 'off' | AgentId)}
						>
							<Select.Trigger size="sm" class="h-8 rounded-full border-transparent bg-muted text-xs shadow-none">
								{reviewerMode === 'auto'
									? 'Auto (cross-model review)'
									: reviewerMode === 'off'
										? 'No automatic review'
										: `${agentName(reviewerMode)} review`}
							</Select.Trigger>
							<Select.Content>
								<Select.Item value="auto" label="Auto (cross-model review)">Auto (cross-model review)</Select.Item>
								<Select.Item value="claude" label="Claude Code review">Claude Code review</Select.Item>
								<Select.Item value="codex" label="Codex review">Codex review</Select.Item>
								<Select.Item value="antigravity" label="Antigravity review">Antigravity review</Select.Item>
								<Select.Item value="opencode" label="opencode review">opencode review</Select.Item>
								<Select.Separator />
								<Select.Item value="off" label="No automatic review">No automatic review</Select.Item>
							</Select.Content>
						</Select.Root>
					</div>

					<div class="flex items-center gap-2">
						<Button type="button" variant="ghost" size="sm" onclick={() => (open = false)}>Cancel</Button>
						{#if tab === 'new'}
							<Button type="submit" size="sm" disabled={!canSubmitNew}>
								{busy ? 'Starting…' : `Run benchmark (${newTargets.length})`}
							</Button>
						{:else}
							<Button type="submit" size="sm" disabled={!canSubmitReplay}>
								{busy ? 'Starting…' : `Run comparison (${replayTargets.length})`}
							</Button>
						{/if}
					</div>
				</div>
			{/if}
		</form>
		{/if}
	</Dialog.Content>
</Dialog.Root>
