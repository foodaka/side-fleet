<script lang="ts">
	import Code from 'streamdown-svelte/code';
	import { getContext, onDestroy, untrack, type ComponentProps } from 'svelte';
	import AppWindow from '@lucide/svelte/icons/app-window';
	import CodeXml from '@lucide/svelte/icons/code-xml';
	import Maximize from '@lucide/svelte/icons/maximize-2';
	import { Button } from '#lib/components/ui/button';
	import CopyButton from '#lib/sf/ui/CopyButton.svelte';
	import PageDialog from '#lib/sf/thread/PageDialog.svelte';
	import PageFrame from '#lib/sf/thread/PageFrame.svelte';
	import { framedHtml, htmlTitle, isHtmlDocument, isPreviewableHtml, pageSize, utf8Bytes } from '#lib/sf/page';

	let { token, id, isIncomplete = false }: ComponentProps<typeof Code> = $props();

	// Streamdown puts each block's state in this context (the key is its STREAMDOWN_BLOCK_CONTEXT).
	const block = getContext<{ isIncompleteCodeFence: boolean } | undefined>('STREAMDOWN_BLOCK');
	const previewCtx = getContext<{ auto: boolean } | undefined>('SF_HTML_PREVIEW');
	const open = $derived(Boolean(block ? block.isIncompleteCodeFence : isIncomplete));

	// While a fence is still open the agent's text arrives whole every ~100 ms, and Streamdown would run shiki
	// over the entire block each time: work that grows with the block, for text nobody can read at that speed.
	// Instead the block takes on new lines at most every `gap` ms, and only the lines that are finished
	// (the one being written waits for its newline). Once the fence closes, the whole block is highlighted once.
	const finished = (t: string) => t.slice(0, Math.max(0, t.lastIndexOf('\n')));
	const gap = (t: string) => Math.min(500, 150 + 4 * t.split('\n').length);

	// The token handed to Code. It is only replaced when the text or language changes: a new object on every
	// update would make Code highlight again even though nothing it shows has changed.
	let view = $state.raw(untrack(() => ({ ...token, text: open ? finished(token.text) : token.text })));
	let latest = untrack(() => token);
	let last = 0;
	let timer: ReturnType<typeof setTimeout> | undefined;

	function show(text: string) {
		clearTimeout(timer);
		timer = undefined;
		last = performance.now();
		view = { ...latest, text };
	}

	$effect(() => {
		latest = token;
		const text = token.text;
		const lang = token.lang;
		const streaming = open;
		untrack(() => {
			const next = streaming ? finished(text) : text;
			if (next === view.text) {
				if (view.lang !== lang) show(next);
				return;
			}
			const wait = streaming ? gap(next) - (performance.now() - last) : 0;
			if (wait <= 0) show(next);
			else if (!timer) timer = setTimeout(() => show(streaming ? finished(latest.text) : latest.text), wait);
		});
	});
	onDestroy(() => clearTimeout(timer));

	// Fenced HTML blocks can be previewed live in the same sandboxed frame as `show_html`.
	// Full HTML documents (prototypes, mockups) open in Preview once the fence finishes;
	// small HTML snippets start as Code with a one-click Preview toggle.
	const previewable = $derived(isPreviewableHtml(token.lang, token.text));
	let choice = $state<'preview' | 'code' | null>(null);
	const mode = $derived<'preview' | 'code'>(
		!previewable || open
			? 'code'
			: choice ?? ((previewCtx?.auto ?? true) && isHtmlDocument(token.text) ? 'preview' : 'code')
	);
	let dialogOpen = $state(false);
	const title = $derived(previewable ? htmlTitle(token.text, 'HTML') : '');
	const size = $derived(previewable ? pageSize(utf8Bytes(token.text)) : '');
	const framed = $derived(previewable && !open && (mode === 'preview' || dialogOpen) ? framedHtml(token.text) : '');
</script>

{#if previewable}
	<figure class="my-3 overflow-hidden rounded-xl border bg-card">
		<figcaption class="flex items-center gap-2 border-b px-3 py-2 text-[13px]">
			<AppWindow class="size-4 shrink-0 text-muted-foreground" />
			<span class="min-w-0 truncate font-medium">{title}</span>
			<span class="shrink-0 text-xs text-muted-foreground">{size}</span>
			<span class="ml-auto flex shrink-0 items-center gap-1.5">
				<span class="flex items-center rounded-md border p-px" role="group" aria-label="Show as">
					{#each [['preview', 'Preview', AppWindow], ['code', 'Code', CodeXml]] as const as [v, label, Icon] (v)}
						<button
							type="button"
							disabled={open && v === 'preview'}
							class="flex h-5 items-center gap-1 rounded-[5px] px-1.5 text-[11.5px] disabled:opacity-40 {mode === v ? 'bg-muted font-medium text-foreground' : 'text-muted-foreground hover:text-foreground'}"
							aria-pressed={mode === v}
							title={v === 'preview' ? 'Show the page rendered' : 'Show the HTML source'}
							onclick={() => (choice = v)}
						>
							<Icon class="size-3.5" /><span class="max-sm:hidden">{label}</span>
						</button>
					{/each}
				</span>
				<Button variant="ghost" size="xs" disabled={open} onclick={() => (dialogOpen = true)}>
					<Maximize /><span class="max-sm:hidden">Open</span>
				</Button>
				<CopyButton
					text={() => token.text}
					label=""
					class="h-6 shrink-0 bg-transparent px-1.5 text-muted-foreground hover:bg-muted hover:text-foreground"
				/>
			</span>
		</figcaption>
		{#if mode === 'preview'}
			<PageFrame html={framed} {title} fit />
		{:else}
			<div class="[&_[data-streamdown=code-block]]:my-0 [&_[data-streamdown=code-block]]:rounded-none [&_[data-streamdown=code-block]]:border-0 [&_[data-streamdown=code-block-header]]:hidden [&_[data-streamdown=code-block-actions-shell]]:hidden">
				<Code {id} {isIncomplete} token={view} />
			</div>
		{/if}
	</figure>
	<PageDialog bind:open={dialogOpen} {title} html={framed} />
{:else}
	<Code {id} {isIncomplete} token={view} />
{/if}
