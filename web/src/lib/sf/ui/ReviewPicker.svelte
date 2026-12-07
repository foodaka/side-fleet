<script lang="ts">
	// Cross-model review picker for the new task composer toolbar.
	// Muted when matching the project's default; normal text colour when overridden for this task.
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu';
	import ChevronDown from '@lucide/svelte/icons/chevron-down';
	import { control } from '../control.svelte';
	import { AGENTS, agentName, hasAgent } from '../format';
	import { likelyReviewer, reviewChoiceFor, reviewPillLabel, reviewerBlocked, reviewerChoices, reviewerFor } from '../review';
	import { isSignedOut } from '../signin.svelte';
	import { fleet } from '../state.svelte';
	import type { AgentId, ReviewSetting, Worker } from '../types';
	import AgentIcon from './AgentIcon.svelte';

	let {
		agent,
		review = 'off',
		defaultReview = 'off',
		pairing = null,
		machines = [],
		machine = '',
		onreview,
		size = 'default'
	}: {
		agent: AgentId;
		/** Cross-model review setting for this task. */
		review?: ReviewSetting | null;
		/** The project's default review setting, so only overrides highlight the pill. */
		defaultReview?: ReviewSetting | null;
		/** The project's reviewer pairing, for the Auto description. */
		pairing?: Partial<Record<AgentId, AgentId>> | null;
		/** Candidate machines the task can run on. */
		machines?: Worker[];
		/** Pinned machine id, or '' for any of `machines`. */
		machine?: string;
		onreview: (r: ReviewSetting) => void;
		size?: 'default' | 'sm';
	} = $props();

	const pinned = $derived(machines.find((w) => w.id === machine));
	const targets = $derived(pinned ? [pinned] : machines);
	const machineName = $derived(targets.length === 1 ? targets[0].display_name : '');

	function workerStatus(w: Worker, a: AgentId) {
		const info = w.capabilities.agents?.[a];
		return {
			installed: hasAgent(w, a),
			signedOut: isSignedOut(w, a) || (!!info && 'signed_in' in info && info.signed_in === false),
			limitedUntil: w.limited_until?.[a],
			suspended: !!control.suspendedOn(w.id, a)
		};
	}

	function whyNotReview(a: AgentId): string {
		if (!targets.length) return 'No machine available';
		if (targets.length === 1) {
			return reviewerBlocked(workerStatus(targets[0], a), targets[0].display_name, fleet.now);
		}
		if (targets.some((w) => !reviewerBlocked(workerStatus(w, a), w.display_name, fleet.now))) return '';
		const installedOn = targets.filter((w) => hasAgent(w, a));
		if (!installedOn.length) return 'Not on these machines';
		const statuses = installedOn.map((w) => workerStatus(w, a));
		if (statuses.every((s) => s.signedOut)) return 'Signed out on these machines';
		if (statuses.every((s) => s.limitedUntil && !(Date.parse(s.limitedUntil) <= fleet.now))) {
			return 'At its usage limit on these machines';
		}
		if (statuses.every((s) => s.suspended)) return 'Suspended on these machines';
		return 'Not ready on these machines';
	}

	const choices = $derived(reviewerChoices(AGENTS, agent, whyNotReview));
	const readyAgents = $derived(choices.filter((c) => !c.why).map((c) => c.id));
	const anyInstalled = $derived(AGENTS.some((a) => a.id !== agent && targets.some((w) => hasAgent(w, a.id))));
	const autoReviewer = $derived(likelyReviewer(reviewerFor(agent, 'auto', pairing), choices));
	const reviewChoice = $derived(reviewChoiceFor(review, agent, readyAgents));
	const defaultReviewChoice = $derived(reviewChoiceFor(defaultReview, agent, readyAgents));
	const changed = $derived(reviewChoice !== defaultReviewChoice);
	const pillLabel = $derived(reviewPillLabel(reviewChoice, autoReviewer));

	const autoHint = $derived.by(() => {
		if (autoReviewer) return `${agentName(autoReviewer)} reviews ${agentName(agent)}`;
		if (!anyInstalled) {
			return machineName ? `No other agent on ${machineName} to review with` : 'No other agent available to review with';
		}
		return machineName ? `Other agents on ${machineName} are not ready` : 'Other agents on these machines are not ready';
	});

	const triggerTitle = $derived(
		reviewChoice === 'off'
			? 'Cross-model review: off'
			: reviewChoice === 'auto'
				? autoReviewer
					? `Auto review: ${agentName(autoReviewer)} reviews ${agentName(agent)}`
					: 'Cross-model review: auto'
				: `${agentName(reviewChoice)} reviews ${agentName(agent)}`
	);

	function pickReview(v: string) {
		if (v === 'off') onreview('off');
		else if (v === 'auto') onreview('auto');
		else onreview({ agent: v as AgentId, model: '', effort: null });
	}

	const text = $derived(size === 'sm' ? 'text-xs' : 'text-[13px]');
	const hint = 'text-xs text-muted-foreground';
</script>

<DropdownMenu.Root>
	<DropdownMenu.Trigger
		class="inline-flex {size === 'sm' ? 'h-7' : 'h-8'} min-w-0 items-center gap-1.5 rounded-full px-2.5 {text} {changed ? 'text-foreground' : 'text-muted-foreground'} transition-colors hover:bg-accent hover:text-foreground data-[state=open]:bg-accent data-[state=open]:text-foreground"
		aria-label={pillLabel}
		title={triggerTitle}
	>
		<span class="truncate">{pillLabel}</span>
		<ChevronDown class="size-3.5 shrink-0 opacity-60" />
	</DropdownMenu.Trigger>
	<DropdownMenu.Content align="start" class="w-72">
		<DropdownMenu.RadioGroup value={reviewChoice} onValueChange={pickReview}>
			<DropdownMenu.RadioItem value="off" closeOnSelect>
				<span class="flex flex-col"><span>Off</span><span class={hint}>Don't review when it finishes</span></span>
			</DropdownMenu.RadioItem>
			<DropdownMenu.RadioItem value="auto" disabled={!autoReviewer} closeOnSelect>
				<span class="flex flex-col">
					<span>Auto</span>
					<span class={hint}>{autoHint}</span>
				</span>
			</DropdownMenu.RadioItem>
			<DropdownMenu.Separator />
			{#each choices as a (a.id)}
				<DropdownMenu.RadioItem value={a.id} disabled={!!a.why} closeOnSelect>
					<AgentIcon agent={a.id} class="mt-0.5 self-start" />
					<span class="flex flex-col"><span>{a.name}</span><span class={hint}>{a.why || `${a.name} reviews ${agentName(agent)}`}</span></span>
				</DropdownMenu.RadioItem>
			{/each}
		</DropdownMenu.RadioGroup>
	</DropdownMenu.Content>
</DropdownMenu.Root>
