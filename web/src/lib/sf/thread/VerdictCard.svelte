<script lang="ts">
	// Structured verdict shown under a cross-model review turn, with one-tap "Send to <work agent>"
	// when fixes or a fresh start are needed.
	import { Button } from '#lib/components/ui/button';
	import Check from '@lucide/svelte/icons/check';
	import X from '@lucide/svelte/icons/x';
	import CircleCheck from '@lucide/svelte/icons/circle-check';
	import CircleX from '@lucide/svelte/icons/circle-x';
	import TriangleAlert from '@lucide/svelte/icons/triangle-alert';
	import Eye from '@lucide/svelte/icons/eye';
	import { agentName } from '../format';
	import { verdictLabel, verdictTone } from '../review';
	import type { AgentId, Verdict } from '../types';
	import AgentIcon from '../ui/AgentIcon.svelte';

	let {
		verdict,
		reviewer,
		workAgent = null,
		canSend = false,
		sending = false,
		onsend
	}: {
		verdict: Verdict;
		/** The agent that performed the review. */
		reviewer: AgentId;
		/** The agent that did the work, for the "Send to <agent>" button. */
		workAgent?: AgentId | null;
		/** Whether the person can send fixes back now (their thread, nothing running). */
		canSend?: boolean;
		sending?: boolean;
		onsend?: () => void;
	} = $props();

	const tone = $derived(verdictTone(verdict));
	const label = $derived(verdictLabel(verdict));
	const reasons = $derived((verdict.reasons ?? []).filter((r) => r.trim().length > 0));
	const checks = $derived(verdict.checks ?? []);
	const actionable = $derived(verdict.verdict === 'fix' || verdict.verdict === 'start_over');

	const pillClass = $derived(
		tone === 'ok'
			? 'bg-ok-soft text-ok-ink'
			: tone === 'warn'
				? 'bg-queue-soft text-queue-ink'
				: tone === 'err'
					? 'bg-err-soft text-err-ink'
					: 'bg-muted text-muted-foreground'
	);
</script>

<section aria-label="Review verdict: {label}" class="mt-2 overflow-hidden rounded-xl border bg-card">
	<div class="flex flex-col gap-3 p-3.5">
		<div class="flex flex-wrap items-center gap-2">
			<span class="inline-flex h-6 items-center gap-1.5 rounded-full px-2.5 text-xs font-medium {pillClass}">
				{#if verdict.verdict === 'ship'}
					<CircleCheck class="size-3.5 shrink-0" />
				{:else if verdict.verdict === 'fix'}
					<TriangleAlert class="size-3.5 shrink-0" />
				{:else if verdict.verdict === 'start_over'}
					<CircleX class="size-3.5 shrink-0" />
				{:else}
					<Eye class="size-3.5 shrink-0" />
				{/if}
				<span>{label}</span>
			</span>
			<span class="inline-flex items-center gap-1.5 text-xs text-muted-foreground">
				<AgentIcon agent={reviewer} class="size-3.5" />
				<span>Reviewed by {agentName(reviewer)}</span>
			</span>
		</div>

		{#if verdict.summary}
			<p class="text-[13.5px] leading-relaxed text-foreground">{verdict.summary}</p>
		{/if}

		{#if reasons.length}
			<ul class="flex flex-col gap-1.5 text-[13px] leading-relaxed text-foreground/90">
				{#each reasons as reason, i (i)}
					<li class="flex items-start gap-2">
						<span aria-hidden="true" class="mt-2 size-1 shrink-0 rounded-full bg-muted-foreground/60"></span>
						<span class="min-w-0 flex-1">{reason}</span>
					</li>
				{/each}
			</ul>
		{/if}

		{#if checks.length}
			<ul class="flex flex-col gap-1.5 border-t pt-2.5 text-xs">
				{#each checks as c, i (i)}
					<li class="flex items-start gap-2">
						{#if c.ok}
							<Check class="mt-0.5 size-3.5 shrink-0 text-ok-ink" aria-label="Passed" />
						{:else}
							<X class="mt-0.5 size-3.5 shrink-0 text-err-ink" aria-label="Failed" />
						{/if}
						<span class="font-mono text-[12px] text-foreground/90">{c.name}</span>
						{#if c.note}<span class="min-w-0 flex-1 text-muted-foreground">{c.note}</span>{/if}
					</li>
				{/each}
			</ul>
		{/if}
	</div>

	{#if actionable && workAgent && canSend && onsend}
		<div class="flex items-center justify-end border-t bg-muted/30 px-3.5 py-2.5">
			<Button size="sm" class="h-8 rounded-full px-3.5 text-xs" disabled={sending} onclick={onsend}>
				<AgentIcon agent={workAgent} class="size-3.5" />
				<span>{sending ? 'Sending…' : `Send to ${agentName(workAgent)}`}</span>
			</Button>
		</div>
	{/if}
</section>
