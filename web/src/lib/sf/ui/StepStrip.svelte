<script lang="ts">
	// The compact getting-started strip: done steps ticked, the current one numbered and bold.
	import Check from '@lucide/svelte/icons/check';

	let { steps }: { steps: { label: string; done: boolean }[] } = $props();
	const current = $derived(steps.findIndex((s) => !s.done));
</script>

<ol class="flex flex-wrap items-center justify-center gap-x-2 gap-y-1 text-[13px] text-muted-foreground" aria-label="Getting started">
	{#each steps as s, i (i)}
		{#if i > 0}<li aria-hidden="true" class="h-px w-5 {s.done || i === current ? 'bg-ok/50' : 'bg-border'}"></li>{/if}
		{#if s.done}
			<li class="inline-flex items-center gap-1.5"><span class="grid size-4 place-items-center rounded-full bg-ok text-white"><Check class="size-2.5" strokeWidth={3.5} /></span>{s.label}<span class="sr-only">, done</span></li>
		{:else if i === current}
			<li class="inline-flex items-center gap-1.5 font-medium text-foreground" aria-current="step"><span class="tnum grid size-4 place-items-center rounded-full bg-foreground text-[10px] text-background">{i + 1}</span>{s.label}</li>
		{:else}
			<li class="inline-flex items-center gap-1.5"><span class="tnum grid size-4 place-items-center rounded-full border text-[10px]">{i + 1}</span>{s.label}</li>
		{/if}
	{/each}
</ol>
