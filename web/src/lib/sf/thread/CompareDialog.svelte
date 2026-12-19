<script lang="ts">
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
	import type { AgentId, Run } from '../types';
	import AgentModelPicker from '../ui/AgentModelPicker.svelte';

	let { open = $bindable(false), run }: { open: boolean; run: Run } = $props();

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

	function pickDefaultCandidate(): DraftTarget {
		const order: AgentId[] = ['opencode', 'codex', 'claude', 'antigravity'];
		const avail = order.find((a) => a !== run.agent && repoMachines.some((w) => hasAgent(w, a))) ??
			order.find((a) => repoMachines.some((w) => hasAgent(w, a))) ??
			(run.agent === 'claude' ? 'opencode' : 'claude');
		const models = machineModels(repoMachines, avail);
		return {
			key: nextKey++,
			agent: avail,
			model: avail === 'opencode' && models.length ? models[0] : defaultModel(avail),
			effort: ''
		};
	}

	$effect(() => {
		if (!open) return;
		targets = [pickDefaultCandidate()];
		reviewerMode = 'auto';
	});

	function addTarget() {
		if (targets.length >= 6) return;
		targets = [...targets, pickDefaultCandidate()];
	}

	function removeTarget(key: number) {
		if (targets.length <= 1) return;
		targets = targets.filter((t) => t.key !== key);
	}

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
	<Dialog.Content class="sm:max-w-[38rem]">
		<Dialog.Header>
			<Dialog.Title class="flex items-center gap-2"><Scale class="size-4" />Compare models on this task</Dialog.Title>
			<Dialog.Description>
				Replay this task on {repoLabel(run.repo)} from the same starting files in isolated worktrees, then compare review verdicts, checks, cost, and speed side by side.
			</Dialog.Description>
		</Dialog.Header>

		<form class="flex flex-col gap-4" onsubmit={submit}>
			<div class="rounded-md border bg-muted/40 px-3 py-2 text-xs text-muted-foreground">
				<span class="font-medium text-foreground">Baseline:</span>
				{agentName(run.agent)}{run.model ? ` · ${run.model}` : ''}
			</div>

			<div class="flex flex-col gap-2.5">
				<div class="flex items-center justify-between">
					<span class="text-xs font-medium text-muted-foreground">Models to compare ({targets.length}/6)</span>
					{#if targets.length < 6}
						<Button type="button" variant="ghost" size="sm" class="h-7 gap-1 px-2 text-xs" onclick={addTarget}>
							<Plus class="size-3.5" />Add model
						</Button>
					{/if}
				</div>

				{#each targets as t (t.key)}
					<div class="flex items-center gap-2">
						<div class="flex-1">
							<AgentModelPicker
								bind:agent={t.agent}
								bind:model={t.model}
								bind:effort={t.effort}
								models={machineModels(repoMachines, t.agent)}
								id={`compare-model-${t.key}`}
								unavailable={(a) => (repoMachines.some((w) => hasAgent(w, a)) ? '' : `Not installed on your machines with ${repoLabel(run.repo)}`)}
								onagent={(a) => {
									const ms = machineModels(repoMachines, a);
									t.model = a === 'opencode' && ms.length ? ms[0] : defaultModel(a);
									t.effort = '';
								}}
							/>
						</div>
						{#if targets.length > 1}
							<Button
								type="button"
								variant="ghost"
								size="icon"
								class="size-8 shrink-0 text-muted-foreground hover:text-destructive"
								aria-label="Remove model"
								onclick={() => removeTarget(t.key)}
							>
								<Trash2 class="size-3.5" />
							</Button>
						{/if}
					</div>
				{/each}
			</div>

			<div class="flex items-center justify-between gap-3 border-t pt-3">
				<div class="flex items-center gap-2">
					<span class="text-xs text-muted-foreground">Reviewer</span>
					<Select.Root
						type="single"
						value={reviewerMode}
						onValueChange={(v) => (reviewerMode = v as 'auto' | 'off' | AgentId)}
					>
						<Select.Trigger size="sm" class="h-8 rounded-full border-transparent bg-muted text-xs shadow-none">
							{reviewerMode === 'auto'
								? 'Auto (cross-model)'
								: reviewerMode === 'off'
									? 'No review'
									: agentName(reviewerMode)}
						</Select.Trigger>
						<Select.Content>
							<Select.Item value="auto" label="Auto (cross-model)">Auto (cross-model)</Select.Item>
							<Select.Item value="claude" label="Claude Code">Claude Code</Select.Item>
							<Select.Item value="codex" label="Codex">Codex</Select.Item>
							<Select.Item value="antigravity" label="Antigravity">Antigravity</Select.Item>
							<Select.Item value="opencode" label="opencode">opencode</Select.Item>
							<Select.Separator />
							<Select.Item value="off" label="No review">No review</Select.Item>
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
