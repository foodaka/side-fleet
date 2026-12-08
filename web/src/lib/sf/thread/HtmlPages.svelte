<script lang="ts">
	// Pages a tool showed (show_html: a mockup, a chart, a report), live under its line
	// in the narration. Each opens full screen at desktop, tablet or phone width.
	import { Button } from '#lib/components/ui/button';
	import AppWindow from '@lucide/svelte/icons/app-window';
	import Maximize from '@lucide/svelte/icons/maximize-2';
	import FileWarning from '@lucide/svelte/icons/file-warning';
	import { loadPage, pageSize, type PageRef } from '../page';
	import PageDialog from './PageDialog.svelte';
	import PageFrame from './PageFrame.svelte';

	/** `inset` lines the pages up under a tool row's text. */
	let { pages, inset = true }: { pages: PageRef[]; inset?: boolean } = $props();

	let open = $state<PageRef | null>(null);
</script>

<div class="mt-1 mb-2 flex flex-col gap-2 {inset ? 'ml-7.5' : ''}">
	{#each pages as page (page.id)}
		<figure class="overflow-hidden rounded-xl border bg-card">
			<figcaption class="flex items-center gap-2 border-b px-3 py-2 text-[13px]">
				<AppWindow class="size-4 shrink-0 text-muted-foreground" />
				<span class="min-w-0 truncate font-medium">{page.title}</span>
				<span class="shrink-0 text-xs text-muted-foreground">{pageSize(page.bytes)}</span>
				<Button variant="ghost" size="xs" class="ml-auto" onclick={() => (open = page)}>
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

<PageDialog
	bind:open={() => open !== null, (v) => { if (!v) open = null; }}
	title={open?.title ?? ''}
	html={open ? loadPage(open.id) : null}
/>
