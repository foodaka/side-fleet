<script lang="ts">
	// An agent suspended on a machine, so a task for it waits: who suspended it and why, a link
	// to its page, and (for org owners) Reactivate.
	import Ban from '@lucide/svelte/icons/ban';
	import { toast } from 'svelte-sonner';
	import { Button } from '#lib/components/ui/button';
	import { reactivateAgent } from '../control';
	import { control } from '../control.svelte';
	import { agentName, rel } from '../format';
	import { fleet } from '../state.svelte';
	import type { AgentId } from '../types';

	let {
		agent,
		machine,
		agent_id,
		name,
		by,
		why,
		at,
		compact = false,
		class: className = ''
	}: {
		agent: AgentId;
		machine: string;
		agent_id: string | null | undefined;
		/** The agent's name on the control plane, when it has one of its own. */
		name?: string | null;
		by?: string | null;
		why?: string | null;
		at?: string | null;
		/** One line, for under the composer. */
		compact?: boolean;
		class?: string;
	} = $props();

	let busy = $state(false);
	const label = $derived(name || `${agentName(agent)} on ${machine}`);
	async function reactivate() {
		if (!agent_id) return;
		busy = true;
		try {
			await reactivateAgent(agent_id);
			toast.success(`${label} is active again.`);
			await Promise.all([control.refresh(), fleet.refresh()]);
		} catch (e) {
			toast.error('Could not reactivate', { description: e instanceof Error ? e.message : String(e) });
		} finally {
			busy = false;
		}
	}
</script>

{#if compact}
	<span class="inline-flex flex-wrap items-center justify-center gap-x-2 gap-y-1 {className}">
		<span>{agentName(agent)} is suspended on {machine}{by ? ` by ${by}` : ''}, so this task would wait until it's reactivated.</span>
		{#if agent_id}
			{#if fleet.isOwner}
				<button type="button" class="text-foreground underline underline-offset-2 hover:opacity-80 disabled:opacity-50" disabled={busy} onclick={reactivate}>Reactivate</button>
			{:else}
				<a class="text-foreground underline underline-offset-2 hover:opacity-80" href="#/control/agents/{agent_id}">See why</a>
			{/if}
		{/if}
	</span>
{:else}
	<div class="flex flex-col gap-2.5 rounded-xl border border-err/30 bg-err-soft/40 p-3.5 text-[13px] sm:p-4 {className}" role="status">
		<p class="flex items-start gap-2 text-foreground">
			<Ban class="mt-0.5 size-4 shrink-0 text-err-ink" />
			<span>
				{agentName(agent)} is suspended on <span class="font-medium">{machine}</span>, so this task waits until it's reactivated.
				{#if by || at}<span class="text-muted-foreground">Suspended{by ? ` by ${by}` : ''}{at ? ` ${rel(at, fleet.now)}` : ''}{why ? ':' : '.'}</span>{/if}
				{#if why}<span class="text-muted-foreground">“{why}”</span>{/if}
			</span>
		</p>
		{#if agent_id}
			<div class="flex flex-wrap items-center gap-2 pl-6">
				{#if fleet.isOwner}
					<Button class="h-8 rounded-full text-[13px]" disabled={busy} onclick={reactivate}>{busy ? 'Reactivating…' : `Reactivate ${label}`}</Button>
				{:else}
					<span class="text-[12.5px] text-muted-foreground">An org owner can reactivate it.</span>
				{/if}
				<a class="text-[12.5px] text-muted-foreground underline underline-offset-2 hover:text-foreground" href="#/control/agents/{agent_id}">Open the agent</a>
			</div>
		{/if}
	</div>
{/if}
