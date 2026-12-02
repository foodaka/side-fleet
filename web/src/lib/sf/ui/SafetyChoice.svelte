<script lang="ts">
	// "How careful should agents be?": Watch only, Balanced or Strict, with what each does to
	// three example commands. Used by onboarding's safety step and to turn the control plane on.
	// `locked` choices aren't on the org's plan: shown, but can't be picked.
	import Chip from './control/Chip.svelte';
	import PlanLine from './control/PlanLine.svelte';
	import { ENFORCEMENT_ON_TEAM, MODES, MODE_EXAMPLES, type Mode } from '../control';

	type Choice = Exclude<Mode, 'off'>;
	let { value = $bindable<Choice>('watch'), disabled = false, locked = [] }: { value?: Choice; disabled?: boolean; locked?: Mode[] } = $props();
	const options: Choice[] = ['watch', 'balanced', 'strict'];
</script>

<fieldset class="flex flex-col gap-2.5" {disabled}>
	<legend class="sr-only">Safety level</legend>
	{#each options as o (o)}
		{@const off = locked.includes(o)}
		<label
			class="flex cursor-pointer items-start gap-3 rounded-xl border bg-card px-4 py-3.5 transition-colors has-[:focus-visible]:ring-2 has-[:focus-visible]:ring-ring has-[:disabled]:cursor-default
				{value === o ? 'border-foreground/70 shadow-[0_0_0_1px_var(--foreground)]' : off ? '' : 'hover:bg-accent/40'}"
		>
			<input type="radio" name="care" value={o} bind:group={value} disabled={off} class="mt-1 size-4 accent-foreground" />
			<span class="flex flex-1 flex-col gap-1 {off ? 'opacity-60' : ''}">
				<span class="flex flex-wrap items-center gap-2">
					<span class="text-[15px] font-semibold">{MODES[o].title}</span>
					{#if o === 'watch'}<Chip tone="ok" dot={false}>Recommended to start</Chip>{/if}
					{#if off}<Chip dot={false}>Team plan</Chip>{/if}
				</span>
				<span class="text-[13.5px] leading-relaxed text-muted-foreground">{MODES[o].desc}</span>
			</span>
		</label>
	{/each}
</fieldset>
{#if locked.length}<PlanLine>{ENFORCEMENT_ON_TEAM}</PlanLine>{/if}

<div class="flex flex-col gap-2.5 rounded-xl border bg-card px-5 py-4" aria-live="polite">
	<div class="text-[12.5px] text-muted-foreground">With <strong class="font-semibold text-foreground">{MODES[value].title}</strong>, if an agent tries to…</div>
	{#each MODE_EXAMPLES as e (e.cmd)}
		{@const r = e.results[value]}
		<div class="flex flex-wrap items-center justify-between gap-x-3 gap-y-1.5 border-t pt-2">
			<span class="min-w-0"><code class="rounded-[5px] bg-code px-1.5 py-0.5 font-mono text-[12.5px]">{e.cmd}</code> <span class="text-[12.5px] text-muted-foreground">{e.what}</span></span>
			<Chip tone={r.tone}>{r.result}</Chip>
		</div>
	{/each}
</div>
