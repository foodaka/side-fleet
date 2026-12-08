<script lang="ts">
	// Under the composer, until your first task: what a task may do in the org's enforcement mode, with Change.
	import { control } from '../control.svelte';
	import { MODES } from '../control';
</script>

{#if control.available && control.mode && control.mode !== 'off'}
	<div class="flex justify-center">
		<p class="inline-flex flex-wrap items-center justify-center gap-x-2 gap-y-0.5 rounded-full bg-muted px-3 py-1.5 text-center text-[12.5px] text-foreground">
			<span><strong class="font-semibold">{MODES[control.mode].title}:</strong> {MODES[control.mode].line}</span>
			<a href="#/control/policies" class="font-medium text-muted-foreground underline-offset-2 hover:text-foreground hover:underline">Change</a>
		</p>
	</div>
{/if}
