<script lang="ts">
	// An agent signed out on a machine: what's wrong, what to run there, and (for whoever may)
	// a button that signs it in from here.
	import KeyRound from '@lucide/svelte/icons/key-round';
	import { Button } from '#lib/components/ui/button';
	import { agentName } from '../format';
	import { SIGN_IN_COMMAND, canSignIn, codeSpans, signInDialog, signedOutText } from '../signin.svelte';
	import type { AgentId } from '../types';
	import CopyButton from './CopyButton.svelte';

	let {
		worker_id,
		machine,
		agent,
		text,
		compact = false,
		class: className = ''
	}: {
		worker_id: string | null | undefined;
		machine: string;
		agent: AgentId;
		/** What to say; the standard sentence by default. */
		text?: string;
		/** One line, for under the composer. */
		compact?: boolean;
		class?: string;
	} = $props();

	const can = $derived(canSignIn(worker_id, agent));
	const cmd = $derived(SIGN_IN_COMMAND[agent]);
	function signIn() {
		if (worker_id) signInDialog.open({ worker_id, machine, agent });
	}
</script>

{#if compact}
	<span class="inline-flex flex-wrap items-center justify-center gap-x-2 gap-y-1 {className}">
		{#if can}
			<button type="button" class="text-foreground underline underline-offset-2 hover:opacity-80" onclick={signIn}>Sign in to {agentName(agent)} on {machine}</button>
			<span>or run <code class="font-mono text-foreground">{cmd}</code> there</span>
		{:else}
			<span>Run <code class="font-mono text-foreground">{cmd}</code> on {machine}</span>
		{/if}
		<CopyButton text={() => cmd} class="h-6 bg-accent text-foreground hover:bg-accent/70" />
	</span>
{:else}
	<div class="flex flex-col gap-2.5 rounded-xl border border-queue/40 bg-queue-soft/50 p-3.5 text-[13px] sm:p-4 {className}" role="status">
		<p class="flex items-start gap-2 text-foreground">
			<KeyRound class="mt-0.5 size-4 shrink-0 text-queue-ink" />
			<span>{#each codeSpans(text ?? signedOutText(agent, machine)) as piece, i (i)}{#if i % 2}<code class="rounded bg-card px-1 font-mono text-[12px]">{piece}</code>{:else}{piece}{/if}{/each}</span>
		</p>
		<div class="flex flex-wrap items-center gap-2 pl-6">
			{#if can}
				<Button class="h-8 rounded-full text-[13px]" onclick={signIn}>Sign in to {agentName(agent)} on {machine}</Button>
			{/if}
			<span class="flex flex-wrap items-center gap-1.5 text-[12.5px] text-muted-foreground">
				{can ? 'Or run' : 'Run'} <code class="rounded bg-card px-1.5 py-0.5 font-mono text-[12px] text-foreground">{cmd}</code> on {machine}
				<CopyButton text={() => cmd} class="h-6 bg-card text-foreground hover:bg-accent" />
			</span>
		</div>
	</div>
{/if}
