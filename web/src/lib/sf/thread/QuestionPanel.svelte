<script lang="ts">
	// A question the agent asked (Claude Code's AskUserQuestion), docked on top of the composer.
	// The options are rows to click or pick with 1-9; the composer below holds a typed answer
	// and the Next / Submit button. Several questions step one at a time. It can fold to one
	// line to read the chat behind it. Someone who can't answer sees it read-only.
	import { onDestroy } from 'svelte';
	import Check from '@lucide/svelte/icons/check';
	import ChevronDown from '@lucide/svelte/icons/chevron-down';
	import ChevronUp from '@lucide/svelte/icons/chevron-up';
	import Clock from '@lucide/svelte/icons/clock';
	import MessageCircleQuestion from '@lucide/svelte/icons/message-circle-question-mark';
	import X from '@lucide/svelte/icons/x';
	import { fleet } from '../state.svelte';
	import { digit, next, pick, timeLeft, title, type Draft, type Question } from '../question';
	import type { Item } from '../thread.svelte';

	let {
		item,
		questions,
		draft = $bindable(),
		readonly = false,
		dismissing = false,
		ondismiss
	}: {
		item: Extract<Item, { kind: 'approval' }>;
		questions: Question[];
		/** The answers so far; the page keeps it (and stores it) per question. */
		draft: Draft;
		/** Someone else's task: show it, with no controls. */
		readonly?: boolean;
		dismissing?: boolean;
		ondismiss?: () => void;
	} = $props();

	let collapsed = $state(false);
	const q = $derived(questions[draft.step]);
	const typed = $derived(!!draft.text[draft.step]?.trim());
	const left = $derived(timeLeft(item.expiresAt, fleet.now));

	// A single-select pick shows at once, then moves on to the next question.
	let timer: ReturnType<typeof setTimeout> | undefined;
	onDestroy(() => clearTimeout(timer));
	function choose(i: number) {
		clearTimeout(timer);
		const at = draft.step;
		if (pick(draft, questions, i))
			timer = setTimeout(() => {
				if (draft.step === at) next(draft, questions);
			}, 200);
	}

	function keydown(e: KeyboardEvent) {
		if (readonly || collapsed || !q) return;
		const i = digit(e);
		if (i === null || i >= q.options.length) return;
		const t = e.target as HTMLElement | null;
		if (t?.closest('input, textarea, select, [contenteditable]:not([contenteditable="false"])')) return;
		if (document.querySelector('[role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"]')) return;
		e.preventDefault();
		choose(i);
	}
</script>

<svelte:window onkeydown={keydown} />

{#snippet options(q: Question, step: number, interactive: boolean)}
	{@const picked = draft.picks[step] ?? []}
	<div
		role={q.multiSelect ? 'group' : 'radiogroup'}
		aria-label={q.question || title(q, step)}
		class="mt-2 flex flex-col gap-0.5 transition-opacity {interactive && typed ? 'opacity-55' : ''}"
	>
		{#each q.options as o, i (i)}
			{@const on = picked.includes(o.label)}
			<svelte:element
				this={interactive ? 'button' : 'div'}
				type={interactive ? 'button' : undefined}
				role={interactive ? (q.multiSelect ? 'checkbox' : 'radio') : undefined}
				aria-checked={interactive ? on : undefined}
				onclick={interactive ? () => choose(i) : undefined}
				class="flex w-full items-start gap-3 rounded-lg px-2.5 py-2 text-left max-sm:min-h-12 max-sm:py-2.5 {interactive ? 'transition-colors hover:bg-muted/70 focus-visible:outline-2 focus-visible:outline-ring' : ''} {on ? 'bg-muted/70' : ''}"
			>
				{#if interactive}
					<span
						aria-hidden="true"
						class="mt-0.5 grid size-4 shrink-0 place-items-center border transition-colors {q.multiSelect ? 'rounded' : 'rounded-full'} {on ? 'border-primary bg-primary text-primary-foreground' : 'border-input bg-background'}"
					>
						{#if on}{#if q.multiSelect}<Check class="size-3" strokeWidth={3} />{:else}<span class="size-1.5 rounded-full bg-primary-foreground"></span>{/if}{/if}
					</span>
				{:else}
					<span aria-hidden="true" class="mt-[7px] size-1.5 shrink-0 rounded-full bg-faint"></span>
				{/if}
				<span class="min-w-0 flex-1">
					<span class="block text-[13.5px] leading-snug text-foreground">{o.label}</span>
					{#if o.description}<span class="mt-0.5 block text-[12.5px] leading-snug text-muted-foreground">{o.description}</span>{/if}
					{#if o.preview}<pre class="mt-1.5 max-h-40 overflow-auto rounded-md bg-code px-2.5 py-1.5 font-mono text-[12px] leading-relaxed whitespace-pre-wrap break-all text-foreground/85">{o.preview}</pre>{/if}
				</span>
				{#if interactive && i < 9}
					<kbd aria-hidden="true" class="tnum mt-px hidden h-5 min-w-5 shrink-0 place-items-center rounded border bg-background px-1 font-mono text-[11px] text-muted-foreground any-pointer-fine:grid">{i + 1}</kbd>
				{/if}
			</svelte:element>
		{/each}
	</div>
{/snippet}

<section aria-label="The agent asks you" class="flex max-h-[min(50dvh,32rem)] flex-col">
	<div class="flex min-h-10 items-center gap-2 py-1.5 pr-1.5 pl-3.5 text-[12.5px]">
		<MessageCircleQuestion class="size-4 shrink-0 text-run-ink" />
		<button
			type="button"
			class="flex min-w-0 flex-1 items-center gap-1.5 text-left"
			onclick={() => (collapsed = !collapsed)}
			aria-expanded={!collapsed}
			title={collapsed ? 'Show the question' : 'Fold the question to one line'}
		>
			{#if !q}
				<span class="font-medium text-foreground">A question from the agent</span>
			{:else if readonly}
				<span class="shrink-0 font-medium text-foreground">{questions.length > 1 ? `${questions.length} questions` : title(q, 0)}</span>
				{#if collapsed}<span class="min-w-0 truncate text-muted-foreground">· {questions[0].question}</span>{/if}
			{:else}
				<span class="shrink-0 font-medium text-foreground">{title(q, draft.step)}</span>
				{#if questions.length > 1}<span class="tnum shrink-0 text-muted-foreground">{draft.step + 1}/{questions.length}</span>{/if}
				{#if collapsed}<span class="min-w-0 truncate text-muted-foreground">· {q.question}</span>{/if}
			{/if}
		</button>
		<span class="tnum inline-flex shrink-0 items-center gap-1 text-[11.5px] text-muted-foreground" title="The agent carries on without an answer when the time runs out">
			<Clock class="size-3" />{left}
		</span>
		<button
			type="button"
			class="grid size-8 shrink-0 place-items-center rounded-full text-muted-foreground hover:bg-accent hover:text-foreground"
			onclick={() => (collapsed = !collapsed)}
			aria-label={collapsed ? 'Show the question' : 'Fold the question'}
		>
			{#if collapsed}<ChevronUp class="size-4" />{:else}<ChevronDown class="size-4" />{/if}
		</button>
		{#if !readonly && ondismiss}
			<button
				type="button"
				class="grid size-8 shrink-0 place-items-center rounded-full text-muted-foreground hover:bg-accent hover:text-foreground disabled:opacity-40"
				onclick={ondismiss}
				disabled={dismissing}
				aria-label="Dismiss question"
				title="Dismiss question: the agent carries on with its best judgment"
			>
				<X class="size-4" />
			</button>
		{/if}
	</div>

	{#if !collapsed}
		<div class="min-h-0 overflow-y-auto overscroll-contain px-2 pb-2 [scrollbar-width:thin]">
			{#if !q}
				<p class="px-1.5 text-[13px] text-muted-foreground">This question can't be shown here: it didn't arrive in full.{#if !readonly && ondismiss} Dismiss it and the agent carries on with its best judgment.{/if}</p>
			{:else if readonly}
				<p class="px-1.5 pb-2 text-[12.5px] text-muted-foreground">Only the task's owner can answer.</p>
				{#each questions as rq, i (i)}
					<div class="px-1.5 {i ? 'mt-3' : ''}">
						<p class="text-[14px] leading-snug font-medium text-foreground">{rq.question}</p>
						{@render options(rq, i, false)}
					</div>
				{/each}
			{:else}
				<div class="px-1.5">
					<p class="text-[14px] leading-snug font-medium text-foreground">{q.question}</p>
					{#if q.options.length}
						<p class="mt-0.5 text-[12px] text-muted-foreground">{q.multiSelect ? 'Pick any that apply.' : 'Pick one.'}{#if typed} Your typed answer is used instead.{/if}</p>
					{/if}
				</div>
				{@render options(q, draft.step, true)}
			{/if}
		</div>
	{/if}
</section>
