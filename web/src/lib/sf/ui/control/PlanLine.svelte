<script lang="ts">
	// One line under something the org's plan doesn't include: what it's part of, and a link to the plans.
	import type { Snippet } from 'svelte';
	import { PLANS_URL } from '../../control';

	let { children }: { children: Snippet } = $props();
</script>

<p class="text-[12.5px] text-muted-foreground">
	{@render children()}
	<a href={PLANS_URL} target="_blank" rel="noopener" class="font-medium text-foreground underline underline-offset-2 hover:no-underline">See plans</a>
</p>
