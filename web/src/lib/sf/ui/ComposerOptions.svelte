<script lang="ts">
	// The composer's less-used settings behind one control: machine, permissions, workspace and
	// failover. At their defaults it is just an icon; anything changed is named on the control.
	import { goto } from '$app/navigation';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu';
	import SlidersHorizontal from '@lucide/svelte/icons/sliders-horizontal';
	import { AGENTS, WORKSPACES, agentName, hasAgent, permHint, permName, permsFor, plural } from '../format';
	import { FALLBACK_ORDER, reviewerFor, settingChoice } from '../review';
	import { isSignedOut } from '../signin.svelte';
	import type { AgentId, ReviewSetting, Worker } from '../types';
	import AgentIcon from './AgentIcon.svelte';

	let {
		agent,
		perm,
		onperm,
		defaultPerm = 'acceptEdits',
		defaultIso = 'worktree',
		sameAs,
		machines = [],
		machine = '',
		onmachine,
		iso,
		oniso,
		failover = $bindable(false),
		review,
		defaultReview = 'off',
		pairing = null,
		onreview,
		size = 'default'
	}: {
		agent: AgentId;
		/** The permission mode; '' means "same as before" when `sameAs` is given. */
		perm: string;
		onperm?: (p: string) => void;
		/** The mode that counts as unchanged: your default from Settings. */
		defaultPerm?: string;
		/** The workspace that counts as unchanged. */
		defaultIso?: string;
		/** The reply box: the previous message's mode, offered as "Same permissions". */
		sameAs?: string | null;
		/** Machines to choose from; the section shows only when there is a choice. */
		machines?: Worker[];
		/** The pinned machine's id, '' for any. */
		machine?: string;
		onmachine?: (id: string) => void;
		/** The workspace; leave out to hide the section. */
		iso?: string;
		oniso?: (w: string) => void;
		/** "Move if it drops"; only offered on its own branch. */
		failover?: boolean;
		/** Cross-model review setting for this task; leave out to hide the section. */
		review?: ReviewSetting | null;
		/** The project's default review setting, so only overrides show on the pill. */
		defaultReview?: ReviewSetting | null;
		/** The project's reviewer pairing, for the Auto description. */
		pairing?: Partial<Record<AgentId, AgentId>> | null;
		onreview?: (r: ReviewSetting) => void;
		size?: 'default' | 'sm';
	} = $props();

	const ANY = '__any__';
	const SAME = '__same__';
	const pinned = $derived(machines.find((w) => w.id === machine));
	const showMachines = $derived(machines.length > 1);
	const showFailover = $derived(iso === 'worktree');
	const showReview = $derived(review !== undefined && !!onreview);
	const reviewTargets = $derived(pinned ? [pinned] : machines);
	const reviewMachineName = $derived(reviewTargets.length === 1 ? reviewTargets[0].display_name : '');
	const installedReviewers = $derived(
		AGENTS.filter((a) => a.id !== agent && reviewTargets.some((w) => hasAgent(w, a.id))).map((a) => {
			const ready = reviewTargets.some((w) => hasAgent(w, a.id) && !isSignedOut(w, a.id));
			const why = ready
				? ''
				: reviewMachineName
					? `Signed out on ${reviewMachineName}`
					: 'Signed out on these machines';
			return { ...a, why };
		})
	);
	const usableReviewers = $derived(installedReviewers.filter((a) => !a.why));
	const autoReviewer = $derived.by((): AgentId | null => {
		const paired = reviewerFor(agent, 'auto', pairing);
		if (paired && usableReviewers.some((a) => a.id === paired)) return paired;
		return FALLBACK_ORDER.find((id) => id !== agent && usableReviewers.some((a) => a.id === id)) ?? null;
	});
	const reviewChoice = $derived.by(() => {
		if (!installedReviewers.length) return 'off' as const;
		const c = settingChoice(review);
		if (c === 'off') return 'off' as const;
		if (c === 'auto' || c === agent) return autoReviewer ? ('auto' as const) : ('off' as const);
		const picked = installedReviewers.find((a) => a.id === c && !a.why);
		if (picked) return picked.id;
		return autoReviewer ? ('auto' as const) : ('off' as const);
	});
	const defaultReviewChoice = $derived.by(() => {
		if (!installedReviewers.length) return 'off' as const;
		const c = settingChoice(defaultReview);
		if (c === 'off') return 'off' as const;
		if (c === 'auto' || c === agent) return autoReviewer ? ('auto' as const) : ('off' as const);
		const picked = installedReviewers.find((a) => a.id === c && !a.why);
		if (picked) return picked.id;
		return autoReviewer ? ('auto' as const) : ('off' as const);
	});
	const reviewSummary = $derived(
		reviewChoice === 'off' ? 'Off' : reviewChoice === 'auto' ? 'Auto' : agentName(reviewChoice)
	);

	function pickReview(v: string) {
		if (!onreview) return;
		if (v === 'off') onreview('off');
		else if (v === 'auto') onreview('auto');
		else onreview({ agent: v as AgentId, model: '', effort: null });
	}

	/** What differs from the defaults, in the order the menu lists it. */
	const changed = $derived(
		[
			showMachines && pinned ? pinned.display_name : '',
			perm && perm !== defaultPerm ? permName(perm) : '',
			iso && iso !== defaultIso ? WORKSPACES.find((w) => w.id === iso)?.name : '',
			showReview && reviewChoice !== defaultReviewChoice
				? reviewChoice === 'off'
					? 'No review'
					: `Review: ${reviewChoice === 'auto' ? (autoReviewer ? agentName(autoReviewer) : 'Auto') : agentName(reviewChoice)}`
				: '',
			showFailover && failover ? 'Moves if it drops' : ''
		].filter(Boolean)
	);
	const summary = $derived(changed.join(' · '));
	const label = $derived(
		[showMachines && 'machine', 'permissions', iso && 'workspace', showReview && 'review'].filter(Boolean).join(', ').replace(/^./, (c) => c.toUpperCase())
	);

	const text = $derived(size === 'sm' ? 'text-xs' : 'text-[13px]');
	const hint = 'text-xs text-muted-foreground';
</script>

<DropdownMenu.Root>
	<DropdownMenu.Trigger
		class="inline-flex {size === 'sm' ? 'h-7' : 'h-8'} min-w-0 items-center gap-1.5 rounded-full {summary ? 'px-2.5' : 'w-8 justify-center'} {text} text-muted-foreground transition-colors hover:bg-accent hover:text-foreground data-[state=open]:bg-accent data-[state=open]:text-foreground"
		aria-label="{label}{summary ? `: ${summary}` : ''}"
		title={label}
	>
		<SlidersHorizontal class="size-3.5 shrink-0" />{#if summary}<span class="truncate text-foreground/80">{summary}</span>{/if}
	</DropdownMenu.Trigger>
	<DropdownMenu.Content align="start" class="w-64">
		{#if showMachines}
			<DropdownMenu.Sub>
				<DropdownMenu.SubTrigger><span class="flex-1">Machine</span><span class="max-w-28 truncate {hint}">{pinned?.display_name ?? 'Any'}</span></DropdownMenu.SubTrigger>
				<DropdownMenu.SubContent class="w-60">
					<DropdownMenu.RadioGroup value={pinned?.id ?? ANY} onValueChange={(v) => onmachine?.(v === ANY ? '' : v)}>
						<DropdownMenu.RadioItem value={ANY} closeOnSelect><span class="flex flex-col"><span>Any machine</span><span class={hint}>The first one with a free slot</span></span></DropdownMenu.RadioItem>
						<DropdownMenu.Separator />
						{#each machines as w (w.id)}
							<DropdownMenu.RadioItem value={w.id} closeOnSelect>
								<span class="flex flex-col"><span>{w.display_name}</span>{#if w.capabilities.slots}<span class="tnum {hint}">{w.capabilities.slots.active} of {plural(w.capabilities.slots.parallel, 'slot')} busy</span>{/if}</span>
							</DropdownMenu.RadioItem>
						{/each}
					</DropdownMenu.RadioGroup>
				</DropdownMenu.SubContent>
			</DropdownMenu.Sub>
		{/if}

		<DropdownMenu.Sub>
			<DropdownMenu.SubTrigger><span class="flex-1">Permissions</span><span class="max-w-28 truncate {hint}">{perm ? permName(perm) : 'Same'}</span></DropdownMenu.SubTrigger>
			<DropdownMenu.SubContent class="w-72">
				<DropdownMenu.RadioGroup value={perm || SAME} onValueChange={(v) => onperm?.(v === SAME ? '' : v)}>
					{#if sameAs !== undefined}
						<DropdownMenu.RadioItem value={SAME} closeOnSelect><span class="flex flex-col"><span>Same permissions</span>{#if sameAs}<span class={hint}>{permName(sameAs)}, as the last message</span>{/if}</span></DropdownMenu.RadioItem>
						<DropdownMenu.Separator />
					{/if}
					{#each permsFor(agent) as p (p.id)}
						<DropdownMenu.RadioItem value={p.id} closeOnSelect><span class="flex flex-col"><span>{p.name}</span><span class={hint}>{permHint(p.id, agent)}</span></span></DropdownMenu.RadioItem>
					{/each}
				</DropdownMenu.RadioGroup>
			</DropdownMenu.SubContent>
		</DropdownMenu.Sub>

		{#if iso}
			<DropdownMenu.Sub>
				<DropdownMenu.SubTrigger><span class="flex-1">Workspace</span><span class={hint}>{WORKSPACES.find((w) => w.id === iso)?.name}</span></DropdownMenu.SubTrigger>
				<DropdownMenu.SubContent class="w-72">
					<DropdownMenu.RadioGroup value={iso} onValueChange={(v) => oniso?.(v)}>
						{#each WORKSPACES as w (w.id)}
							<DropdownMenu.RadioItem value={w.id} closeOnSelect><span class="flex flex-col"><span>{w.name}</span><span class={hint}>{w.hint}</span></span></DropdownMenu.RadioItem>
						{/each}
					</DropdownMenu.RadioGroup>
				</DropdownMenu.SubContent>
			</DropdownMenu.Sub>
		{/if}

		{#if showReview}
			<DropdownMenu.Sub>
				<DropdownMenu.SubTrigger><span class="flex-1">Review</span><span class="max-w-28 truncate {hint}">{reviewSummary}</span></DropdownMenu.SubTrigger>
				<DropdownMenu.SubContent class="w-72">
					<DropdownMenu.RadioGroup value={reviewChoice} onValueChange={pickReview}>
						<DropdownMenu.RadioItem value="off" closeOnSelect>
							<span class="flex flex-col"><span>Off</span><span class={hint}>Don’t review when it finishes</span></span>
						</DropdownMenu.RadioItem>
						{#if installedReviewers.length}
							<DropdownMenu.RadioItem value="auto" disabled={!autoReviewer} closeOnSelect>
								<span class="flex flex-col">
									<span>Auto</span>
									<span class={hint}>
										{#if autoReviewer}
											{agentName(autoReviewer)} reviews {agentName(agent)}
										{:else}
											{reviewMachineName ? `Other agents on ${reviewMachineName} are signed out` : 'Other agents on these machines are signed out'}
										{/if}
									</span>
								</span>
							</DropdownMenu.RadioItem>
							<DropdownMenu.Separator />
							{#each installedReviewers as a (a.id)}
								<DropdownMenu.RadioItem value={a.id} disabled={!!a.why} closeOnSelect>
									<AgentIcon agent={a.id} class="mt-0.5 self-start" />
									<span class="flex flex-col"><span>{a.name}</span><span class={hint}>{a.why || `${a.name} reviews ${agentName(agent)}`}</span></span>
								</DropdownMenu.RadioItem>
							{/each}
						{:else}
							<p class="px-2 py-1.5 text-xs text-muted-foreground">
								{reviewMachineName ? `No other agent on ${reviewMachineName} to review with` : 'No other agent available to review with'}
							</p>
						{/if}
					</DropdownMenu.RadioGroup>
				</DropdownMenu.SubContent>
			</DropdownMenu.Sub>
		{/if}

		{#if showFailover}
			<DropdownMenu.Separator />
			<DropdownMenu.CheckboxItem bind:checked={failover}>
				<span class="flex flex-col"><span>Move if it drops</span><span class={hint}>Pushes checkpoints of the task's branch to origin, so another machine can take over</span></span>
			</DropdownMenu.CheckboxItem>
		{/if}

		{#if sameAs === undefined}
			<DropdownMenu.Separator />
			<DropdownMenu.Item onclick={() => goto('#/settings')}><span class={hint}>Changes here are for this task only. Set your defaults in Settings…</span></DropdownMenu.Item>
		{/if}
	</DropdownMenu.Content>
</DropdownMenu.Root>
