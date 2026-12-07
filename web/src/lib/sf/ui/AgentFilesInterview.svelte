<script lang="ts">
	// Optional interview questions shared by new-project and existing-project agent files onboarding.
	import { Textarea } from '#lib/components/ui/textarea';
	import type { InterviewQuestion } from '../agentFiles';

	let {
		questions,
		answers = $bindable<Record<string, string>>({}),
		disabled = false
	}: {
		questions: readonly InterviewQuestion[];
		answers: Record<string, string>;
		disabled?: boolean;
	} = $props();

	let skipped = $state<Set<string>>(new Set());

	$effect(() => {
		void questions;
		skipped = new Set();
	});

	function setAnswer(id: string, value: string) {
		answers = { ...answers, [id]: value };
	}

	function skip(id: string) {
		const next = { ...answers };
		delete next[id];
		answers = next;
		const s = new Set(skipped);
		s.add(id);
		skipped = s;
	}

	function unskip(id: string) {
		const s = new Set(skipped);
		s.delete(id);
		skipped = s;
	}
</script>

<div class="flex flex-col gap-4">
	{#each questions as q (q.id)}
		{#if skipped.has(q.id)}
			<div class="flex items-center justify-between gap-3 rounded-lg border border-dashed px-3 py-2 text-xs text-muted-foreground">
				<span class="min-w-0 truncate">{q.question}</span>
				<button
					type="button"
					class="shrink-0 underline-offset-2 hover:text-foreground hover:underline disabled:pointer-events-none disabled:opacity-50"
					{disabled}
					onclick={() => unskip(q.id)}
				>Answer</button>
			</div>
		{:else}
			<div class="flex flex-col gap-1.5">
				<div class="flex items-baseline justify-between gap-3">
					<label for="af-q-{q.id}" class="text-[13px] leading-snug font-medium">{q.question}</label>
					<button
						type="button"
						class="shrink-0 text-xs text-muted-foreground underline-offset-2 hover:text-foreground hover:underline disabled:pointer-events-none disabled:opacity-50"
						{disabled}
						onclick={() => skip(q.id)}
					>Skip</button>
				</div>
				<Textarea
					id="af-q-{q.id}"
					value={answers[q.id] ?? ''}
					oninput={(e) => setAnswer(q.id, e.currentTarget.value)}
					placeholder={q.placeholder}
					rows={2}
					{disabled}
					class="min-h-14 text-[13px]"
				/>
			</div>
		{/if}
	{/each}
</div>
