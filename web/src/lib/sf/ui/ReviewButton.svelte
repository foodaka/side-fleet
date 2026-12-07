<script lang="ts">
	// Starts a review of a thread's latest work by another agent. Given `choices` it has a small
	// menu next to it to pick the reviewer; without them the server picks.
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu';
	import ChevronDown from '@lucide/svelte/icons/chevron-down';
	import Eye from '@lucide/svelte/icons/eye';
	import LoaderCircle from '@lucide/svelte/icons/loader-circle';
	import { toast } from 'svelte-sonner';
	import { cn } from '#lib/utils';
	import { agentName } from '../format';
	import { reviewButtonLabel } from '../review';
	import type { AgentId } from '../types';
	import AgentIcon from './AgentIcon.svelte';

	let {
		onstart,
		again = false,
		reviewer = null,
		choices = [],
		busy = false,
		why = '',
		label = '',
		success = '',
		variant = 'primary',
		class: className = ''
	}: {
		/** Start the review, with the agent picked from the menu if one was. Throws what the server said. */
		onstart: (agent?: AgentId) => Promise<void>;
		/** The latest work already has a review. */
		again?: boolean;
		/** Who reviews when none is picked. */
		reviewer?: AgentId | null;
		/** The menu's agents (primary only); `why` says why one can't be picked. */
		choices?: { id: AgentId; name: string; why: string }[];
		/** A review of this thread is being started from another button. */
		busy?: boolean;
		/** Why it can't be pressed now: disables it, with this as its title. */
		why?: string;
		/** Instead of "Review" or "Review again". */
		label?: string;
		/** A toast once it started, for pages that don't show the thread. */
		success?: string;
		variant?: 'primary' | 'outline' | 'text';
		class?: string;
	} = $props();

	const STYLES = {
		primary: 'rounded-md bg-primary px-2.5 py-1 text-primary-foreground hover:bg-primary/90',
		outline: 'rounded-md border bg-card px-2 py-0.5 text-foreground/85 hover:bg-muted hover:text-foreground',
		text: 'text-foreground/80 hover:text-foreground'
	};

	let starting = $state(false);
	const waiting = $derived(starting || busy);
	const off = $derived(waiting || !!why);

	async function start(agent?: AgentId) {
		if (off) return;
		starting = true;
		try {
			await onstart(agent);
			if (success) toast.success(success);
		} catch (err) {
			toast.error('Could not start the review', { description: (err as Error).message });
		}
		starting = false;
	}
</script>

<span class={cn('inline-flex shrink-0 items-stretch text-xs', className)}>
	<button
		type="button"
		disabled={off}
		onclick={() => start()}
		title={why || (reviewer ? `Review with ${agentName(reviewer)}` : 'Review with another agent')}
		class={cn(
			'inline-flex items-center gap-1.5 font-medium whitespace-nowrap transition-colors disabled:opacity-50',
			STYLES[variant],
			choices.length ? 'rounded-r-none' : ''
		)}
	>
		{#if waiting}<LoaderCircle class="size-3.5 animate-spin" />{:else if variant !== 'text'}<Eye class="size-3.5" />{/if}
		<span>{waiting ? 'Starting…' : label || reviewButtonLabel(again)}</span>
	</button>
	{#if choices.length}
		<DropdownMenu.Root>
			<DropdownMenu.Trigger
				disabled={off}
				aria-label="Choose reviewer"
				title={why || 'Choose reviewer'}
				class={cn('inline-flex items-center transition-colors disabled:opacity-50', STYLES.primary, 'rounded-l-none border-l border-primary-foreground/25 px-1.5')}
			>
				<ChevronDown class="size-3" />
			</DropdownMenu.Trigger>
			<DropdownMenu.Content align="end" class="w-56">
				<DropdownMenu.Label class="text-xs font-normal text-muted-foreground">Review with</DropdownMenu.Label>
				{#each choices as choice (choice.id)}
					<DropdownMenu.Item disabled={!!choice.why} onclick={() => start(choice.id)}>
						<AgentIcon agent={choice.id} class="size-3.5" />
						<span class="flex min-w-0 flex-1 flex-col">
							<span class="flex items-center gap-1.5">
								<span>{choice.name}</span>
								{#if choice.id === reviewer}<span class="text-[11px] text-muted-foreground">default</span>{/if}
							</span>
							{#if choice.why}<span class="text-[11px] text-muted-foreground">{choice.why}</span>{/if}
						</span>
					</DropdownMenu.Item>
				{/each}
			</DropdownMenu.Content>
		</DropdownMenu.Root>
	{/if}
</span>
