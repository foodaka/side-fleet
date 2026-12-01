<script lang="ts">
	// What became of a question the agent asked, in one line where it was asked:
	// "Answered: Colour → Teal · Style → Flat, Outline", or why it went unanswered.
	import Check from '@lucide/svelte/icons/check';
	import X from '@lucide/svelte/icons/x';
	import { outcomeText, parseQuestions, title } from '../question';
	import type { Item } from '../thread.svelte';

	let { item }: { item: Extract<Item, { kind: 'approval' }> } = $props();

	const questions = $derived(parseQuestions(item.input));
	const answered = $derived(item.status === 'approved' && !!item.answers?.length);
</script>

<p class="flex min-w-0 items-start gap-2 py-1 text-[13px] {item.status === 'approved' ? 'text-foreground/85' : 'text-muted-foreground'}">
	<span class="grid size-5 shrink-0 place-items-center rounded {item.status === 'approved' ? 'bg-ok-soft text-ok-ink' : 'bg-muted'}">
		{#if item.status === 'approved'}<Check class="size-3.5" />{:else}<X class="size-3.5" />{/if}
	</span>
	<span class="min-w-0 pt-px break-words">
		{#if answered}
			<span class="text-ok-ink">Answered:</span>{' '}
			{#each questions as q, i (i)}{#if i}<span class="text-faint">{' · '}</span>{/if}<span class="text-muted-foreground">{title(q, i)} →{' '}</span><span class={item.answers![i]?.trim() ? '' : 'text-muted-foreground'}>{item.answers![i]?.trim() || 'no answer'}</span>{/each}
		{:else}
			{outcomeText(item.status, questions, item.answers)}{#if item.status !== 'approved' && questions[0]}<span class="text-faint">{' · '}</span><span>{title(questions[0], 0)}{questions.length > 1 ? ` (+${questions.length - 1} more)` : ''}</span>{/if}
		{/if}
	</span>
</p>
