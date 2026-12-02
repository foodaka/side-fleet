<script lang="ts">
	// The control plane while the org has it off: what it does, the three modes, and Turn on.
	import { toast } from 'svelte-sonner';
	import ShieldCheck from '@lucide/svelte/icons/shield-check';
	import { Button } from '#lib/components/ui/button';
	import { fleet } from '../../state.svelte';
	import { control } from '../../control.svelte';
	import { MODES, writeError, type Mode } from '../../control';
	import SafetyChoice from '../SafetyChoice.svelte';

	let choosing = $state(false);
	let choice = $state<Exclude<Mode, 'off'>>('watch');
	let busy = $state(false);

	async function turnOn() {
		busy = true;
		try {
			await control.set(choice);
			toast.success(`Control plane on: ${MODES[choice].title}`, { description: choice === 'watch' ? 'Nothing is blocked; the next tasks show what Balanced would stop.' : 'It applies from the next task.' });
		} catch (e) {
			toast.error('Could not turn it on', { description: writeError(e) });
		}
		busy = false;
	}
</script>

<section class="mx-auto flex w-full max-w-[820px] flex-col gap-6 px-4 pt-10 pb-[calc(3rem+env(safe-area-inset-bottom))] md:px-8">
	<header class="flex flex-col gap-3">
		<span class="grid size-10 place-items-center rounded-xl bg-muted"><ShieldCheck class="size-5" /></span>
		<h1 class="text-[26px] leading-tight font-semibold tracking-tight">Check what agents do before they do it</h1>
		<p class="max-w-[640px] text-[14.5px] leading-relaxed text-muted-foreground">
			The control plane checks every command your agents run against a set of rules first. Each one is recorded, so you can see
			who ran what and why. You choose how strict it is: watch and note what it would stop, hold risky commands for your OK, or
			approve everything outside reading and editing files.
		</p>
		<p class="text-[13px] text-muted-foreground">It is off for {fleet.org?.name ?? 'this org'} right now: tasks run exactly as they always have.</p>
	</header>

	{#if !fleet.isOwner}
		<p class="rounded-xl border border-dashed p-4 text-[13px] text-muted-foreground">An org owner can turn it on here.</p>
	{:else if !choosing}
		<div><Button class="h-10 rounded-full px-6" onclick={() => (choosing = true)}>Turn on</Button></div>
	{:else}
		<h2 class="pt-2 text-[18px] font-semibold tracking-tight">How careful should agents be?</h2>
		<SafetyChoice bind:value={choice} disabled={busy} locked={control.locked} />
		<div class="flex flex-wrap items-center justify-between gap-4">
			<button type="button" class="text-[13px] text-muted-foreground hover:text-foreground" onclick={() => (choosing = false)}>Not now</button>
			<Button class="h-10 rounded-full px-6" onclick={turnOn} disabled={busy}>{busy ? 'Turning on…' : `Turn on ${MODES[choice].title}`}</Button>
		</div>
	{/if}
</section>
