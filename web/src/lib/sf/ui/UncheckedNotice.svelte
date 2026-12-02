<script lang="ts">
	// The org enforces its policies and no machine that could run the task checks its agent's
	// tool calls, so the task waits: what it takes to run it.
	import ShieldAlert from '@lucide/svelte/icons/shield-alert';
	import { agentName, checkHint } from '../format';
	import type { AgentId } from '../types';

	let {
		agent,
		machine,
		machines = 1,
		compact = false,
		class: className = ''
	}: {
		agent: AgentId;
		/** The first machine that would run it otherwise. */
		machine: string;
		machines?: number;
		/** One line, for under the composer. */
		compact?: boolean;
		class?: string;
	} = $props();

	const where = $derived(machines > 1 ? `${machine} and ${machines - 1} other machine${machines > 2 ? 's' : ''}` : machine);
</script>

{#if compact}
	<span class={className}>Your org enforces its policies, and {where} can't check {agentName(agent)}'s tool calls, so this task would wait. {checkHint(agent)}</span>
{:else}
	<p class="flex flex-wrap items-start gap-x-2 gap-y-1 text-xs text-muted-foreground {className}" role="status">
		<ShieldAlert class="mt-px size-3.5 shrink-0 text-queue-ink" />
		<span class="min-w-0 flex-1">
			Your org enforces its policies, and <span class="text-foreground/80">{where}</span> can't check {agentName(agent)}'s tool calls against them, so this task waits.
			{checkHint(agent)} Or reply with another agent.
		</span>
	</p>
{/if}
