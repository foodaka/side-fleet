<script lang="ts">
	// A queued task waits because every slot on the machine that would run it is taken: which
	// tasks hold them, and a link to one that waits for your approval (answering it frees the slot).
	import Hourglass from '@lucide/svelte/icons/hourglass';
	import { busyText } from '../busy';
	import type { BusyBlock } from '../types';

	let { block }: { block: BusyBlock } = $props();
	const waiting = $derived(block.holders.filter((h) => h.waiting_on_you));
</script>

<p class="flex flex-wrap items-start gap-x-2 gap-y-1 text-xs text-muted-foreground" role="status">
	<Hourglass class="mt-px size-3.5 shrink-0" />
	<span class="min-w-0 flex-1">
		{busyText(block)} It starts when a slot frees up.
		{#each waiting as h (h.task_id)}
			<br /><a class="text-foreground underline underline-offset-2 hover:opacity-80" href="#/runs/{h.task_id}">Answer “{h.title}”</a> to free its slot.
		{/each}
	</span>
</p>
