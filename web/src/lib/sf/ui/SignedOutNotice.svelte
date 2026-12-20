<script lang="ts">
	// An agent signed out on a machine: what's wrong, what to run there, and (for whoever may)
	// a button that signs it in from here. Claude Code also offers its one-year sign-in.
	import KeyRound from '@lucide/svelte/icons/key-round';
	import { Button } from '#lib/components/ui/button';
	import { agentName } from '../format';
	import { fleet } from '../state.svelte';
	import { SIGN_IN_COMMAND, canKeepSignedIn, canSignIn, claudeTokenOf, codeSpans, signInDialog, signedOutText, tokenStoppedText } from '../signin.svelte';
	import type { AgentId, SignInMode } from '../types';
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
	const canKeep = $derived(agent === 'claude' && canKeepSignedIn(worker_id));
	/** Claude Code runs with a one-year token here, so it is that token that stopped working. */
	const viaToken = $derived(agent === 'claude' && !!claudeTokenOf(fleet.workers.find((w) => w.id === worker_id)));
	const cmd = $derived(SIGN_IN_COMMAND[agent]);
	const said = $derived(text ?? (viaToken ? tokenStoppedText(machine) : signedOutText(agent, machine)));
	function signIn(mode: SignInMode = 'login') {
		if (worker_id) signInDialog.open({ worker_id, machine, agent, mode });
	}
</script>

{#if compact}
	<span class="inline-flex flex-wrap items-center justify-center gap-x-2 gap-y-1 {className}">
		{#if viaToken}
			<!-- Running the sign-in command there wouldn't help: the token comes first. -->
			{#if can}
				<button type="button" class="text-foreground underline underline-offset-2 hover:opacity-80" onclick={() => signIn()}>Sign in to {agentName(agent)} on {machine}</button>
			{:else}
				<span>Its one-year sign-in stopped working</span>
			{/if}
		{:else}
			{#if can}
				<button type="button" class="text-foreground underline underline-offset-2 hover:opacity-80" onclick={() => signIn()}>Sign in to {agentName(agent)} on {machine}</button>
				<span>or run <code class="font-mono text-foreground">{cmd}</code> there</span>
			{:else}
				<span>Run <code class="font-mono text-foreground">{cmd}</code> on {machine}</span>
			{/if}
			<CopyButton text={() => cmd} class="h-6 bg-accent text-foreground hover:bg-accent/70" />
		{/if}
	</span>
{:else}
	<div class="flex flex-col gap-2.5 rounded-xl border border-queue/40 bg-queue-soft/50 p-3.5 text-[13px] sm:p-4 {className}" role="status">
		<p class="flex items-start gap-2 text-foreground">
			<KeyRound class="mt-0.5 size-4 shrink-0 text-queue-ink" />
			<span>{#each codeSpans(said) as piece, i (i)}{#if i % 2}<code class="rounded bg-card px-1 font-mono text-[12px]">{piece}</code>{:else}{piece}{/if}{/each}</span>
		</p>
		<div class="flex flex-col gap-2 pl-6">
			{#if can || canKeep}
				<!-- Full-width and stacked on a phone, so the buttons line up; side by side from sm up. -->
				<div class="grid gap-2 sm:flex sm:flex-wrap sm:items-center">
					{#if can}
						<Button class="h-8 rounded-full text-[13px]" onclick={() => signIn()}>Sign in to {agentName(agent)} on {machine}</Button>
					{/if}
					{#if canKeep}
						<Button variant="outline" class="h-8 rounded-full bg-card text-[13px]" onclick={() => signIn('long_lived')}>Stay signed in for a year</Button>
					{/if}
				</div>
			{/if}
			{#if !viaToken}
				<p class="flex flex-wrap items-center gap-x-1.5 gap-y-1 text-[12.5px] text-muted-foreground">
					<span>{can ? 'Or run' : 'Run'}</span>
					<!-- The command, where to run it and its copy button stay on one line. -->
					<span class="inline-flex items-center gap-1.5 whitespace-nowrap">
						<code class="rounded bg-card px-1.5 py-0.5 font-mono text-[12px] text-foreground">{cmd}</code>
						on {machine}
						<CopyButton text={() => cmd} label="" ariaLabel={`Copy ${cmd}`} class="size-6 justify-center px-0 bg-transparent text-muted-foreground hover:bg-card hover:text-foreground" />
					</span>
				</p>
			{/if}
		</div>
	</div>
{/if}
