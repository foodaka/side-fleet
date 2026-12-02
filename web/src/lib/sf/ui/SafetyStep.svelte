<script lang="ts">
	// Onboarding's safety step (after a machine connects, before the first task): how careful
	// agents should be. Continue saves the org's enforcement mode, which marks the step done.
	import { toast } from 'svelte-sonner';
	import { Button } from '#lib/components/ui/button';
	import StepStrip from './StepStrip.svelte';
	import SafetyChoice from './SafetyChoice.svelte';
	import { control } from '../control.svelte';
	import { writeError, type Mode } from '../control';

	let { machine }: { machine: string } = $props();
	let choice = $state<Exclude<Mode, 'off'>>('watch');
	let busy = $state(false);

	async function save() {
		busy = true;
		try {
			await control.set(choice);
		} catch (e) {
			toast.error('Could not save that', { description: writeError(e) });
		}
		busy = false;
	}
</script>

<section class="mx-auto flex w-full max-w-[820px] flex-col gap-7 px-4 pt-[8vh] pb-16">
	<StepStrip steps={[{ label: 'Signed in', done: true }, { label: `${machine} connected`, done: true }, { label: 'Safety', done: false }, { label: 'First task', done: false }]} />
	<header class="flex flex-col gap-2 text-center">
		<h1 class="text-[28px] leading-tight font-medium tracking-tight">How careful should agents be?</h1>
		<p class="mx-auto max-w-[560px] text-[15px] leading-relaxed text-muted-foreground">
			Sidefleet checks every command an agent runs before it runs. Pick a starting point; you can fine-tune each rule later.
		</p>
	</header>
	<SafetyChoice bind:value={choice} disabled={busy} locked={control.locked} />
	<div class="flex flex-wrap items-center justify-between gap-4">
		<span class="text-[13px] text-muted-foreground">Change it any time under Control plane, Policies.</span>
		<Button class="h-10 rounded-full px-6" onclick={save} disabled={busy}>{busy ? 'Saving…' : 'Continue'}</Button>
	</div>
</section>
