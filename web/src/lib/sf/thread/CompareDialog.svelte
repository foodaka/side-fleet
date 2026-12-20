<script lang="ts">
	import { untrack } from 'svelte';
	import { goto } from '$app/navigation';
	import { toast } from 'svelte-sonner';
	import * as Dialog from '#lib/components/ui/dialog';
	import * as Select from '#lib/components/ui/select';
	import { Button } from '#lib/components/ui/button';
	import Plus from '@lucide/svelte/icons/plus';
	import Trash2 from '@lucide/svelte/icons/trash-2';
	import Scale from '@lucide/svelte/icons/scale';
	import { fleet } from '../state.svelte';
	import { agentName, defaultModel, hasAgent, machineModels, modelValid, repoKey, repoLabel } from '../format';
	import { replayRun, type ReplayTarget } from '../benchmarks';
	import type { AgentId, Run, RunSummary } from '../types';
	import AgentIcon from '../ui/AgentIcon.svelte';
	import AgentModelPicker from '../ui/AgentModelPicker.svelte';

	let { open = $bindable(false), run }: { open: boolean; run: Run | RunSummary } = $props();

	interface DraftTarget {
		key: number;
		agent: AgentId;
		model: string;
		effort: string;
	}

	let nextKey = 1;
	let targets = $state<DraftTarget[]>([]);
	let reviewerMode = $state<'auto' | 'off' | AgentId>('auto');
	let busy = $state(false);

	const repoMachines = $derived(
		fleet.mine.filter(
			(w) =>
				w.id === run.worker_id ||
				(w.online && (w.capabilities.repos ?? []).some((r) => repoKey(r) === run.repo || r.name === run.repo))
		)
	);

	function candidatePool(): Array<{ agent: AgentId; model: string }> {
		const pool: Array<{ agent: AgentId; model: string }> = [];
		const push = (agent: AgentId, model: string) => {
			if (agent === run.agent && model === run.model) return;
			if (!pool.some((p) => p.agent === agent && p.model === model)) {
				pool.push({ agent, model });
			}
		};
		const order: AgentId[] = ['opencode', 'codex', 'antigravity', 'claude'];
		for (const a of order) {
			if (!repoMachines.some((w) => hasAgent(w, a))) continue;
			const ms = machineModels(repoMachines, a);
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

	function pickNextCandidate(existing: DraftTarget[]): DraftTarget {
		const pool = candidatePool();
		const next = pool.find((p) => !existing.some((e) => e.agent === p.agent && e.model === p.model));
		if (next) {
			return { key: nextKey++, agent: next.agent, model: next.model, effort: '' };
		}
		const fallback: AgentId = run.agent === 'claude' ? 'opencode' : 'claude';
		const ms = machineModels(repoMachines, fallback);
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
			targets = [pickNextCandidate([])];
			reviewerMode = 'auto';
		});
	});

	function addTarget() {
		if (targets.length >= 6) return;
		targets = [...targets, pickNextCandidate(targets)];
	}

	function removeTarget(key: number) {
		if (targets.length <= 1) return;
		targets = targets.filter((t) => t.key !== key);
	}

	const hasDuplicates = $derived.by(() => {
		const seen = new Set<string>();
		for (const t of targets) {
			const sig = `${t.agent}:${t.model}:${t.effort}`;
			if (seen.has(sig)) return true;
			seen.add(sig);
		}
		return false;
	});

	const canSubmit = $derived(
		!busy &&
			targets.length >= 1 &&
			targets.length <= 6 &&
			targets.every((t) => modelValid(t.agent, t.model) && repoMachines.some((w) => hasAgent(w, t.agent)))
	);

	async function submit(e: Event) {
		e.preventDefault();
		if (!canSubmit) return;
		busy = true;
		try {
			const reviewer =
				reviewerMode === 'auto'
					? 'auto'
					: reviewerMode === 'off'
						? 'off'
						: { agent: reviewerMode, model: '' };
			const payload: ReplayTarget[] = targets.map((t) => ({
				agent: t.agent,
				model: t.model,
				effort: t.effort || undefined
			}));
			const bench = await replayRun(run.id, payload, reviewer);
			open = false;
			void fleet.refresh();
			await goto(`#/benchmarks/${bench.id}`);
		} catch (err) {
			toast.error('Could not start benchmark', { description: (err as Error).message });
		} finally {
			busy = false;
		}
	}
</script>

<Dialog.Root bind:open>
	<Dialog.Content class="sm:max-w-[40rem]">
		<Dialog.Header>
			<Dialog.Title class="flex items-center gap-2"><Scale class="size-4" />Compare models on this task</Dialog.Title>
			<Dialog.Description>
				Replay this task on {repoLabel(run.repo)} from the exact commit before it ran, in isolated worktrees, then compare verdicts, repo checks, cost, and speed side by side.
			</Dialog.Description>
		</Dialog.Header>

		<form class="flex flex-col gap-4" onsubmit={submit}>
			<div class="flex items-center justify-between gap-3 rounded-lg border bg-muted/40 px-3 py-2 text-xs">
				<div class="flex min-w-0 items-center gap-2">
					<AgentIcon agent={run.agent} class="size-3.5 shrink-0" />
					<span class="truncate font-medium text-foreground">{run.title || run.task}</span>
				</div>
				<span class="shrink-0 text-muted-foreground">
					Baseline: {run.model || agentName(run.agent)}
				</span>
			</div>

			<div class="flex flex-col gap-2">
				<div class="flex items-center justify-between">
					<span class="text-xs font-medium text-muted-foreground">Candidates ({targets.length}/6)</span>
					{#if targets.length < 6}
						<Button type="button" variant="outline" size="sm" class="h-7 gap-1 px-2.5 text-xs" onclick={addTarget}>
							<Plus class="size-3.5" />Add model
						</Button>
					{/if}
				</div>

				{#each targets as t, i (t.key)}
					<div class="flex items-center gap-2 rounded-lg border bg-card px-2.5 py-1.5">
						<span class="tnum w-4 shrink-0 text-center text-[11px] text-muted-foreground">{i + 1}</span>
						<div class="flex min-w-0 flex-1 flex-wrap items-center gap-1">
							<AgentModelPicker
								bind:agent={t.agent}
								bind:model={t.model}
								bind:effort={t.effort}
								models={machineModels(repoMachines, t.agent)}
								id={`compare-model-${t.key}`}
								unavailable={(a) => (repoMachines.some((w) => hasAgent(w, a)) ? '' : `Not installed on machines with ${repoLabel(run.repo)}`)}
								onagent={(a) => {
									const ms = machineModels(repoMachines, a);
									const unused = ms.find((m) => !targets.some((o) => o.key !== t.key && o.agent === a && o.model === m));
									t.model = a === 'opencode' && ms.length ? (unused ?? ms[0]) : defaultModel(a);
									t.effort = '';
								}}
							/>
						</div>
						{#if targets.length > 1}
							<Button
								type="button"
								variant="ghost"
								size="icon"
								class="size-7 shrink-0 text-muted-foreground hover:text-destructive"
								aria-label="Remove model"
								onclick={() => removeTarget(t.key)}
							>
								<Trash2 class="size-3.5" />
							</Button>
						{/if}
					</div>
				{/each}

				{#if hasDuplicates}
					<p class="text-[11px] text-muted-foreground">
						Duplicate model selected — this will run multiple trials of the same model.
					</p>
				{/if}
			</div>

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
					<Button type="submit" size="sm" disabled={!canSubmit}>
						{busy ? 'Starting…' : `Run comparison (${targets.length})`}
					</Button>
				</div>
			</div>
		</form>
	</Dialog.Content>
</Dialog.Root>
