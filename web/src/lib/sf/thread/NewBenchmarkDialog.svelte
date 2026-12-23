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
	import Wallet from '@lucide/svelte/icons/wallet';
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

	let { open = $bindable(false) }: { open: boolean } = $props();

	type Tab = 'new' | 'replay';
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

	// OpenRouter budget state (New task tab)
	let useBudget = $state(false);
	let budgetWorkerId = $state('');
	let budgetCapUsd = $state('10');

	// Shared state
	let reviewerMode = $state<'auto' | 'off' | AgentId>('auto');
	let reviewerModel = $state('');
	let allowWithoutSnapshot = $state(false);
	let replaySnapshotRejected = $state(false);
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
			useBudget = false;
			budgetWorkerId = '';
			reviewerModel = '';
			allowWithoutSnapshot = false;
			replaySnapshotRejected = false;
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
		allowWithoutSnapshot = false;
		replaySnapshotRejected = false;
		budgetWorkerId = '';
		const machines = fleet.mine.filter(
			(w) =>
				w.id === r.worker_id ||
				(w.online && (w.capabilities.repos ?? []).some((x) => repoKey(x) === r.repo || x.name === r.repo))
		);
		const bMachines = machines.filter(
			(w) =>
				w.online &&
				(w.capabilities.repos ?? []).some((x) => repoKey(x) === r.repo || x.name === r.repo) &&
				hasAgent(w, 'opencode') &&
				w.capabilities.openrouter_budget?.enabled
		);
		if (useBudget) {
			const bw = bMachines.find((w) => w.id === r.worker_id) ?? bMachines[0];
			if (bw) budgetWorkerId = bw.id;
			const ms = bw?.capabilities.openrouter_budget?.models ?? [];
			replayTargets = [{ key: nextKey++, agent: 'opencode', model: ms[0] ?? 'openrouter/anthropic/claude-sonnet-4.5', effort: '' }];
		} else {
			replayTargets = [pickNext(machines, [], { agent: r.agent, model: r.model }, false)];
		}
	}

	function nextBudgetTarget(existing: DraftTarget[]): DraftTarget {
		const model =
			budgetModels.find((m) => !existing.some((t) => t.model === m)) ??
			budgetModels[0] ??
			'openrouter/anthropic/claude-sonnet-4.5';
		return { key: nextKey++, agent: 'opencode', model, effort: '' };
	}

	function addNewTarget() {
		if (newTargets.length >= 6) return;
		newTargets = [
			...newTargets,
			useBudget ? nextBudgetTarget(newTargets) : pickNext(newRepoMachines, newTargets, undefined, false)
		];
	}

	function removeNewTarget(key: number) {
		if (newTargets.length <= 2) return;
		newTargets = newTargets.filter((t) => t.key !== key);
	}

	function addReplayTarget() {
		if (!selectedRun || replayTargets.length >= 6) return;
		replayTargets = [
			...replayTargets,
			useBudget
				? nextBudgetTarget(replayTargets)
				: pickNext(replayRepoMachines, replayTargets, { agent: selectedRun.agent, model: selectedRun.model }, false)
		];
	}

	function removeReplayTarget(key: number) {
		if (replayTargets.length <= 1) return;
		replayTargets = replayTargets.filter((t) => t.key !== key);
	}

	const activeRepo = $derived(tab === 'new' ? repo : (selectedRun?.repo ?? ''));
	const activeRepoMachines = $derived(tab === 'new' ? newRepoMachines : replayRepoMachines);
	const budgetMachines = $derived.by(() =>
		activeRepoMachines.filter(
			(w) =>
				w.online &&
				(!activeRepo || (w.capabilities.repos ?? []).some((x) => repoKey(x) === activeRepo || x.name === activeRepo)) &&
				hasAgent(w, 'opencode') &&
				w.capabilities.openrouter_budget?.enabled
		)
	);

	const selectedBudgetWorker = $derived.by(() => {
		const explicit = budgetMachines.find((w) => w.id === budgetWorkerId);
		if (explicit) return explicit;
		if (tab === 'replay' && selectedRun?.worker_id) {
			const baselineMachine = budgetMachines.find((w) => w.id === selectedRun!.worker_id);
			if (baselineMachine) return baselineMachine;
		}
		return budgetMachines[0] ?? null;
	});

	const budgetModels = $derived(selectedBudgetWorker?.capabilities.openrouter_budget?.models ?? []);
	const opencodeReviewerModels = $derived(
		useBudget ? budgetModels : machineModels(activeRepoMachines, 'opencode')
	);

	const budgetCapNum = $derived(Number.parseFloat(budgetCapUsd));
	const budgetMaxUsd = $derived(selectedBudgetWorker?.capabilities.openrouter_budget?.max_budget_usd ?? 20);
	const activeTargetCount = $derived(tab === 'new' ? newTargets.length : replayTargets.length);
	const budgetUsesOpenRouterJudge = $derived.by(() => {
		if (!useBudget || !selectedBudgetWorker) return false;
		if (reviewerMode === 'opencode') return true;
		if (reviewerMode === 'auto') {
			const a = selectedBudgetWorker.capabilities.agents;
			return !a.claude && !a.codex && !a.antigravity && budgetModels.some((m) => m.startsWith('openrouter/'));
		}
		return false;
	});
	const budgetJudgeCapUsd = $derived(
		budgetUsesOpenRouterJudge && Number.isFinite(budgetCapNum) && budgetCapNum > 0 && activeTargetCount > 0
			? (budgetCapNum * 0.15) / activeTargetCount
			: 0
	);
	const budgetPerEntryUsd = $derived(
		Number.isFinite(budgetCapNum) && budgetCapNum > 0 && activeTargetCount > 0
			? (budgetCapNum - budgetJudgeCapUsd * activeTargetCount) / activeTargetCount
			: 0
	);
	const replayMissingBaselineSnapshot = $derived(
		tab === 'replay' &&
			useBudget &&
			(!selectedRun?.worker_id ||
				(!!selectedBudgetWorker && selectedBudgetWorker.id !== selectedRun.worker_id) ||
				replaySnapshotRejected)
	);

	$effect(() => {
		if (useBudget && selectedBudgetWorker && budgetWorkerId !== selectedBudgetWorker.id) {
			budgetWorkerId = selectedBudgetWorker.id;
		}
	});

	$effect(() => {
		// Reset snapshot consent whenever the selected budget machine or tab changes.
		void budgetWorkerId;
		void tab;
		allowWithoutSnapshot = false;
		replaySnapshotRejected = false;
	});

	$effect(() => {
		// When switching tabs while useBudget is enabled, coerce the active tab's targets to OpenRouter opencode.
		if (!useBudget) return;
		const activeTab = tab;
		untrack(() => {
			const ms = budgetModels;
			if (activeTab === 'new' && newTargets.some((t) => t.agent !== 'opencode' || !t.model.startsWith('openrouter/'))) {
				newTargets = newTargets.map((t, idx) => ({
					...t,
					agent: 'opencode',
					model: t.model.startsWith('openrouter/') ? t.model : (ms[idx] ?? ms[0] ?? 'openrouter/anthropic/claude-sonnet-4.5'),
					effort: ''
				}));
			} else if (activeTab === 'replay' && replayTargets.some((t) => t.agent !== 'opencode' || !t.model.startsWith('openrouter/'))) {
				replayTargets = replayTargets.map((t, idx) => ({
					...t,
					agent: 'opencode',
					model: t.model.startsWith('openrouter/') ? t.model : (ms[idx] ?? ms[0] ?? 'openrouter/anthropic/claude-sonnet-4.5'),
					effort: ''
				}));
			}
		});
	});

	$effect(() => {
		if (useBudget && reviewerMode === 'opencode' && opencodeReviewerModels.length > 0) {
			if (!reviewerModel || !reviewerModel.startsWith('openrouter/')) {
				reviewerModel = opencodeReviewerModels[0];
			}
		}
	});

	function toggleBudget(on: boolean) {
		useBudget = on;
		allowWithoutSnapshot = false;
		if (on) {
			if (selectedBudgetWorker) budgetWorkerId = selectedBudgetWorker.id;
			const ms = budgetModels;
			if (tab === 'new') {
				newTargets = newTargets.map((t, idx) => ({
					...t,
					agent: 'opencode',
					model: t.model.startsWith('openrouter/') ? t.model : (ms[idx] ?? ms[0] ?? 'openrouter/anthropic/claude-sonnet-4.5'),
					effort: ''
				}));
			} else {
				replayTargets = replayTargets.map((t, idx) => ({
					...t,
					agent: 'opencode',
					model: t.model.startsWith('openrouter/') ? t.model : (ms[idx] ?? ms[0] ?? 'openrouter/anthropic/claude-sonnet-4.5'),
					effort: ''
				}));
			}
		}
	}

	const budgetGraderValid = $derived(
		!budgetUsesOpenRouterJudge ||
			(budgetJudgeCapUsd >= 0.05 - 1e-9 &&
				(reviewerMode !== 'opencode' || !reviewerModel || reviewerModel.startsWith('openrouter/')))
	);

	const canSubmitNew = $derived(
		!busy &&
			!!repo &&
			!!task.trim() &&
			newTargets.length >= 2 &&
			newTargets.length <= 6 &&
			(useBudget
				? !!selectedBudgetWorker &&
					Number.isFinite(budgetCapNum) &&
					budgetCapNum > 0 &&
					budgetCapNum <= budgetMaxUsd &&
					budgetPerEntryUsd >= 0.1 - 1e-9 &&
					budgetGraderValid &&
					newTargets.every((t) => t.agent === 'opencode' && t.model.startsWith('openrouter/'))
				: newTargets.every((t) => modelValid(t.agent, t.model) && newRepoMachines.some((w) => hasAgent(w, t.agent))))
	);

	const canSubmitReplay = $derived(
		!busy &&
			!!selectedRun &&
			replayTargets.length >= 1 &&
			replayTargets.length <= 6 &&
			(useBudget
				? !!selectedBudgetWorker &&
					Number.isFinite(budgetCapNum) &&
					budgetCapNum > 0 &&
					budgetCapNum <= budgetMaxUsd &&
					budgetPerEntryUsd >= 0.1 - 1e-9 &&
					budgetGraderValid &&
					(!replayMissingBaselineSnapshot || allowWithoutSnapshot) &&
					replayTargets.every((t) => t.agent === 'opencode' && t.model.startsWith('openrouter/'))
				: replayTargets.every((t) => modelValid(t.agent, t.model) && replayRepoMachines.some((w) => hasAgent(w, t.agent))))
	);

	function reviewerPayload() {
		if (reviewerMode === 'auto') return 'auto';
		if (reviewerMode === 'off') return 'off';
		if (reviewerMode === 'opencode') return { agent: 'opencode', model: reviewerModel || '' };
		return { agent: reviewerMode, model: '' };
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
					permissionMode,
					workerId: useBudget && selectedBudgetWorker ? selectedBudgetWorker.id : undefined,
					budget: useBudget ? { cap_usd: budgetCapNum } : undefined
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
				const bench = await replayRun(
					selectedRun.id,
					targets,
					reviewerPayload(),
					useBudget && selectedBudgetWorker ? selectedBudgetWorker.id : undefined,
					useBudget ? { budget: { cap_usd: budgetCapNum }, allowWithoutSnapshot } : undefined
				);
				open = false;
				void fleet.refresh();
				await goto(`#/benchmarks/${bench.id}`);
			} catch (err) {
				const msg = (err as Error).message || '';
				if (tab === 'replay' && useBudget && /allow_without_snapshot|before snapshot/i.test(msg)) {
					replaySnapshotRejected = true;
				}
				toast.error('Could not start benchmark', { description: msg });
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

		<!-- 2-tab segmented switcher -->
		<div class="grid grid-cols-2 gap-1 rounded-lg bg-muted p-1 text-xs font-medium">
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
		</div>

		<form class="flex flex-col gap-4" onsubmit={submit}>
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
					{#if budgetMachines.length > 0 || useBudget}
						<div class="flex flex-col gap-2 rounded-lg border bg-muted/30 p-3">
							<div class="flex items-center justify-between gap-2">
								<label class="flex cursor-pointer items-center gap-2 text-xs font-medium">
									<input
										type="checkbox"
										class="size-3.5 accent-foreground"
										checked={useBudget}
										onchange={(e) => toggleBudget((e.currentTarget as HTMLInputElement).checked)}
									/>
									<Wallet class="size-3.5 text-muted-foreground" />
									<span>Use OpenRouter budget</span>
								</label>
								{#if useBudget && budgetPerEntryUsd > 0}
									<span class="tnum text-[11px] text-muted-foreground">
										${budgetPerEntryUsd.toFixed(2)} / model{#if budgetJudgeCapUsd > 0} · ${budgetJudgeCapUsd.toFixed(2)} / grader{/if}
									</span>
								{/if}
							</div>
							{#if useBudget}
								<div class="flex flex-wrap items-center gap-2 text-xs">
									{#if budgetMachines.length === 0}
										<p class="text-[11px] text-amber-700 dark:text-amber-300">No online budget-capable machine has this repo. Uncheck budget or bring a budget machine online.</p>
									{:else}
									<select
										class="h-7 rounded-md border bg-background px-2 text-xs"
										bind:value={budgetWorkerId}
										aria-label="Budget machine"
									>
										{#each budgetMachines as w (w.id)}
											<option value={w.id}>{w.display_name || w.id} (max ${w.capabilities.openrouter_budget?.max_budget_usd.toFixed(0)})</option>
										{/each}
									</select>
									{/if}
									<div class="flex items-center gap-1">
										{#each ['5', '10', '20'] as preset (preset)}
											{#if Number(preset) <= budgetMaxUsd}
												<button
													type="button"
													class="h-7 rounded-md border px-2 text-xs {budgetCapUsd === preset ? 'border-foreground bg-foreground text-background' : 'bg-background text-muted-foreground hover:text-foreground'}"
													onclick={() => (budgetCapUsd = preset)}
												>
													${preset}
												</button>
											{/if}
										{/each}
										<Input
											type="number"
											min="0.5"
											max={budgetMaxUsd}
											step="0.5"
											bind:value={budgetCapUsd}
											class="h-7 w-20 text-xs"
											aria-label="Budget cap USD"
										/>
									</div>
								</div>

							{/if}
						</div>
					{/if}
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
									models={useBudget && t.agent === 'opencode' ? budgetModels : machineModels(newRepoMachines, t.agent)}
									id={`new-bench-model-${t.key}`}
									unavailable={(a) =>
										useBudget && a !== 'opencode'
											? 'Budgeted benchmarks require opencode with OpenRouter models'
											: newRepoMachines.some((w) => hasAgent(w, a))
												? ''
												: `Not installed on online machines${repo ? ` with ${repoLabel(repo)}` : ''}`}
									onagent={(a) => {
										const ms = useBudget && a === 'opencode' ? budgetModels : machineModels(newRepoMachines, a);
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
											<span>{r.model || agentName(r.agent)}</span>
											<span>·</span>
											<span>{repoLabel(r.repo)}</span>
											<span>·</span>
											<span>{ago(r.created_at)}</span>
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

				{#if budgetMachines.length > 0 || useBudget}
					<div class="flex flex-col gap-2 rounded-lg border bg-muted/30 p-3">
						<div class="flex items-center justify-between gap-2">
							<label class="flex cursor-pointer items-center gap-2 text-xs font-medium">
								<input
									type="checkbox"
									class="size-3.5 accent-foreground"
									checked={useBudget}
									onchange={(e) => toggleBudget((e.currentTarget as HTMLInputElement).checked)}
								/>
								<Wallet class="size-3.5 text-muted-foreground" />
								<span>Use OpenRouter budget</span>
							</label>
							{#if useBudget && budgetPerEntryUsd > 0}
								<span class="tnum text-[11px] text-muted-foreground">
									${budgetPerEntryUsd.toFixed(2)} / model{#if budgetJudgeCapUsd > 0} · ${budgetJudgeCapUsd.toFixed(2)} / grader{/if}
								</span>
							{/if}
						</div>
						{#if useBudget}
							<div class="flex flex-wrap items-center gap-2 text-xs">
								{#if budgetMachines.length === 0}
									<p class="text-[11px] text-amber-700 dark:text-amber-300">No online budget-capable machine has this repo. Uncheck budget or bring a budget machine online.</p>
								{:else}
								<select
									class="h-7 rounded-md border bg-background px-2 text-xs"
									bind:value={budgetWorkerId}
									aria-label="Budget machine"
								>
									{#each budgetMachines as w (w.id)}
										<option value={w.id}>{w.display_name || w.id} (max ${w.capabilities.openrouter_budget?.max_budget_usd.toFixed(0)})</option>
									{/each}
								</select>
								{/if}
								<div class="flex items-center gap-1">
									{#each ['5', '10', '20'] as preset (preset)}
										{#if Number(preset) <= budgetMaxUsd}
											<button
												type="button"
												class="h-7 rounded-md border px-2 text-xs {budgetCapUsd === preset ? 'border-foreground bg-foreground text-background' : 'bg-background text-muted-foreground hover:text-foreground'}"
												onclick={() => (budgetCapUsd = preset)}
											>
												${preset}
											</button>
										{/if}
									{/each}
									<Input
										type="number"
										min="0.5"
										max={budgetMaxUsd}
										step="0.5"
										bind:value={budgetCapUsd}
										class="h-7 w-20 text-xs"
										aria-label="Budget cap USD"
									/>
								</div>
							</div>
							{#if replayMissingBaselineSnapshot}
								<div class="rounded-md border border-amber-500/40 bg-amber-500/10 px-2.5 py-2 text-[11px] text-amber-800 dark:text-amber-300">
									<p>The baseline's before snapshot is unavailable on this machine (missing or on another machine), so replayed models will start from current HEAD (<code>same_start</code> will be false).</p>
									<label class="mt-1.5 flex cursor-pointer items-center gap-1.5 font-medium">
										<input type="checkbox" class="size-3.5 accent-foreground" bind:checked={allowWithoutSnapshot} />
										<span>Continue without baseline snapshot</span>
									</label>
								</div>
							{/if}
						{/if}
					</div>
				{/if}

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
									models={useBudget && t.agent === 'opencode' ? budgetModels : machineModels(replayRepoMachines, t.agent)}
									id={`replay-bench-model-${t.key}`}
									unavailable={(a) =>
										useBudget && a !== 'opencode'
											? 'Budgeted benchmarks require opencode with OpenRouter models'
											: replayRepoMachines.some((w) => hasAgent(w, a))
												? ''
												: `Not installed on machines with ${repoLabel(selectedRun!.repo)}`}
									onagent={(a) => {
										const ms = useBudget && a === 'opencode' ? budgetModels : machineModels(replayRepoMachines, a);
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
						{#if reviewerMode === 'opencode'}
							{#if opencodeReviewerModels.length > 0}
								<select
									class="h-8 max-w-[14rem] rounded-full border-transparent bg-muted px-2.5 text-xs"
									bind:value={reviewerModel}
									aria-label="opencode grader model"
								>
									{#if !useBudget}
										<option value="">Default model</option>
									{/if}
									{#each opencodeReviewerModels as m (m)}
										<option value={m}>{m}</option>
									{/each}
								</select>
							{:else}
								<Input
									bind:value={reviewerModel}
									placeholder="openrouter/provider/model"
									class="h-8 w-44 text-xs"
									aria-label="opencode grader model"
								/>
							{/if}
						{/if}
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
	</Dialog.Content>
</Dialog.Root>
