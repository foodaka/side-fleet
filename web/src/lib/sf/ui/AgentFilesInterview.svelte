<script lang="ts">
	// Optional interview questions shared by new-project and existing-project agent files onboarding.
	import { tick } from 'svelte';
	import { Textarea } from '#lib/components/ui/textarea';
	import type { InterviewQuestion } from '../agentFiles';

	let {
		questions,
		answers = $bindable(),
		disabled = false
	}: {
		questions: readonly InterviewQuestion[];
		answers: Record<string, string>;
		disabled?: boolean;
	} = $props();

	/** Skipped questions, each with what was typed so far in case it's brought back. */
	let skipped = $state<Record<string, string>>({});

	// The button you pressed goes away, so keyboard focus moves to what took its place.
	const focus = (id: string) => void tick().then(() => document.getElementById(id)?.focus());

	function skip(id: string) {
		skipped[id] = answers[id] ?? '';
		answers = { ...answers, [id]: '' };
		focus(`af-a-${id}`);
	}

	function unskip(id: string) {
		answers = { ...answers, [id]: skipped[id] };
		delete skipped[id];
		focus(`af-q-${id}`);
	}
</script>

<div class="flex flex-col gap-4">
	{#each questions as q (q.id)}
		{#if q.id in skipped}
			<div class="flex items-center justify-between gap-3 rounded-lg border border-dashed px-3 py-2 text-xs text-muted-foreground">
				<span class="min-w-0 truncate">{q.question}</span>
				<button
					type="button"
					id="af-a-{q.id}"
					class="shrink-0 underline-offset-2 hover:text-foreground hover:underline disabled:pointer-events-none disabled:opacity-50"
					aria-label="Answer: {q.question}"
					{disabled}
					onclick={() => unskip(q.id)}
				>Answer</button>
			</div>
		{:else}
			<!-- Skip sits beside the question but after its box, so Tab goes to the box first. -->
			<div class="grid grid-cols-[1fr_auto] items-baseline gap-x-3 gap-y-1.5">
				<label for="af-q-{q.id}" class="text-[13px] leading-snug font-medium">{q.question}</label>
				<Textarea
					id="af-q-{q.id}"
					value={answers[q.id] ?? ''}
					oninput={(e) => (answers = { ...answers, [q.id]: e.currentTarget.value })}
					placeholder={q.placeholder}
					rows={2}
					{disabled}
					class="col-span-2 row-start-2 min-h-14 text-[13px]"
				/>
				<button
					type="button"
					class="col-start-2 row-start-1 shrink-0 text-xs text-muted-foreground underline-offset-2 hover:text-foreground hover:underline disabled:pointer-events-none disabled:opacity-50"
					aria-label="Skip: {q.question}"
					{disabled}
					onclick={() => skip(q.id)}
				>Skip</button>
			</div>
		{/if}
	{/each}
</div>
