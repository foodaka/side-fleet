<script lang="ts">
	// A call a policy blocked, with the rule and what to do instead; or in watch mode, a quiet
	// note of what Balanced would have done.
	import { untrack } from 'svelte';
	import ShieldX from '@lucide/svelte/icons/shield-x';
	import Eye from '@lucide/svelte/icons/eye';
	import type { Item } from '../thread.svelte';
	import { claimExplainer, EXPLAINER } from './explainer';

	let { item }: { item: Extract<Item, { kind: 'policy' }> } = $props();
	// Decided once, when the card first shows: the explainer stays with the card that claimed it.
	const explain = untrack(() => claimExplainer(item.key));
	const rule = $derived(item.policy?.name ?? 'default deny');
</script>

{#if item.outcome === 'denied'}
	<div class="my-1.5 rounded-xl border border-err/30 bg-err-soft/40 p-3 sm:p-3.5" role="group" aria-label="Blocked by the {rule} rule">
		<p class="flex items-center gap-2 text-[13.5px] font-medium">
			<ShieldX class="size-4 shrink-0 text-err-ink" />
			<span>Blocked by the <a href={item.policy ? '#/control/policies' : undefined} class="underline-offset-2 hover:underline">{rule}</a> rule</span>
		</p>
		<pre class="mt-2 max-h-40 overflow-auto rounded-lg bg-code px-3 py-2 font-mono text-[12.5px] leading-relaxed whitespace-pre-wrap break-all text-foreground/90">{item.command}</pre>
		{#if item.guidance || item.reason}<p class="mt-1.5 text-[12.5px] text-foreground/80">{item.guidance || item.reason}</p>{/if}
		<p class="mt-1 text-[12px] text-muted-foreground">It didn't run, and the agent was told why. If it should be allowed, change the rule under Control plane, Policies.</p>
		{#if explain}<p class="mt-2 border-t pt-2 text-[12px] text-muted-foreground">{EXPLAINER}</p>{/if}
	</div>
{:else}
	<div class="py-1">
		<p class="flex min-w-0 items-start gap-2 text-[12.5px] text-muted-foreground">
			<Eye class="mt-0.5 size-3.5 shrink-0" />
			<span class="min-w-0">
				<span class="font-medium text-foreground/80">Watch only:</span>
				Balanced would have {item.would === 'require_approval' ? 'held' : 'blocked'} <code class="rounded bg-code px-1 py-0.5 font-mono text-[11.5px] break-all text-foreground/85">{item.command}</code> ({rule}). It ran.
			</span>
		</p>
		{#if explain}<p class="mt-1 pl-5.5 text-[12px] text-muted-foreground">{EXPLAINER}</p>{/if}
	</div>
{/if}
