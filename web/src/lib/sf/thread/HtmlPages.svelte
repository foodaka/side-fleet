<script lang="ts">
	// Pages a tool showed (show_html: a mockup, a chart, a report), live under its line
	// in the narration. Each opens full screen at desktop, tablet or phone width.
	import * as Dialog from '#lib/components/ui/dialog';
	import { Button } from '#lib/components/ui/button';
	import AppWindow from '@lucide/svelte/icons/app-window';
	import Maximize from '@lucide/svelte/icons/maximize-2';
	import Monitor from '@lucide/svelte/icons/monitor';
	import Tablet from '@lucide/svelte/icons/tablet';
	import Smartphone from '@lucide/svelte/icons/smartphone';
	import FileWarning from '@lucide/svelte/icons/file-warning';
	import { loadPage, pageSize, type PageRef } from '../page';
	import PageFrame from './PageFrame.svelte';

	/** `inset` lines the pages up under a tool row's text. */
	let { pages, inset = true }: { pages: PageRef[]; inset?: boolean } = $props();

	const widths = [
		{ id: 'desktop', label: 'Desktop', icon: Monitor, px: null },
		{ id: 'tablet', label: 'Tablet', icon: Tablet, px: 820 },
		{ id: 'phone', label: 'Phone', icon: Smartphone, px: 390 }
	] as const;
	type Width = (typeof widths)[number]['id'];

	let open = $state<PageRef | null>(null);
	// A phone opens at phone width; anything wider at desktop width.
	let width = $state<Width>('desktop');
	const px = $derived(widths.find((w) => w.id === width)?.px ?? null);

	function show(page: PageRef) {
		width = window.matchMedia('(max-width: 640px)').matches ? 'phone' : 'desktop';
		open = page;
	}
</script>

<div class="mt-1 mb-2 flex flex-col gap-2 {inset ? 'ml-7.5' : ''}">
	{#each pages as page (page.id)}
		<figure class="overflow-hidden rounded-xl border bg-card">
			<figcaption class="flex items-center gap-2 border-b px-3 py-2 text-[13px]">
				<AppWindow class="size-4 shrink-0 text-muted-foreground" />
				<span class="min-w-0 truncate font-medium">{page.title}</span>
				<span class="shrink-0 text-xs text-muted-foreground">{pageSize(page.bytes)}</span>
				<Button variant="ghost" size="xs" class="ml-auto" onclick={() => show(page)}>
					<Maximize />Open
				</Button>
			</figcaption>
			{#await loadPage(page.id)}
				<div class="h-56 animate-pulse bg-muted"></div>
			{:then html}
				<PageFrame {html} title={page.title} fit />
			{:catch err}
				<p class="flex items-center gap-1.5 px-3 py-3 text-xs text-muted-foreground"><FileWarning class="size-3.5" />{err.message}</p>
			{/await}
		</figure>
	{/each}
</div>

<Dialog.Root open={open !== null} onOpenChange={(o) => { if (!o) open = null; }}>
	<Dialog.Content
		class="flex h-[95dvh] w-[95vw] max-w-[95vw] flex-col gap-0 overflow-hidden p-0 sm:max-w-[95vw]"
		showCloseButton={false}
	>
		{#if open}
			<div class="flex items-center gap-2 border-b px-3 py-2">
				<AppWindow class="size-4 shrink-0 text-muted-foreground" />
				<Dialog.Title class="min-w-0 truncate text-sm font-medium">{open.title}</Dialog.Title>
				<div class="ml-auto flex shrink-0 items-center gap-0.5 rounded-lg bg-muted p-0.5" role="radiogroup" aria-label="Width">
					{#each widths as w (w.id)}
						{@const Icon = w.icon}
						<button
							type="button"
							role="radio"
							aria-checked={width === w.id}
							title={w.label}
							class="inline-flex h-7 items-center gap-1.5 rounded-md px-2 text-xs text-muted-foreground transition-colors hover:text-foreground aria-checked:bg-background aria-checked:text-foreground aria-checked:shadow-sm"
							onclick={() => (width = w.id)}
						>
							<Icon class="size-3.5" /><span class="hidden sm:inline">{w.label}</span>
						</button>
					{/each}
				</div>
				<Dialog.Close>
					{#snippet child({ props })}
						<Button variant="ghost" size="xs" {...props}>Close</Button>
					{/snippet}
				</Dialog.Close>
			</div>
			<div class="min-h-0 flex-1 overflow-auto bg-muted/60 {px ? 'p-3 sm:p-5' : ''}">
				{#await loadPage(open.id) then html}
					<div class="mx-auto h-full overflow-hidden {px ? 'rounded-lg shadow-lg ring-1 ring-foreground/10' : ''}" style={px ? `width:min(100%, ${px}px)` : ''}>
						<PageFrame {html} title={open.title} class="h-full" />
					</div>
				{:catch err}
					<p class="p-4 text-sm text-muted-foreground">{err.message}</p>
				{/await}
			</div>
		{/if}
	</Dialog.Content>
</Dialog.Root>
