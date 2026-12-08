<script lang="ts">
	// One HTML page full screen, at desktop, tablet or phone width. Used for pages
	// an agent showed (show_html), fenced HTML blocks and changed .html files.
	import * as Dialog from '#lib/components/ui/dialog';
	import { Button } from '#lib/components/ui/button';
	import AppWindow from '@lucide/svelte/icons/app-window';
	import Monitor from '@lucide/svelte/icons/monitor';
	import Tablet from '@lucide/svelte/icons/tablet';
	import Smartphone from '@lucide/svelte/icons/smartphone';
	import PageFrame from './PageFrame.svelte';

	let {
		open = $bindable(false),
		title,
		html
	}: {
		open?: boolean;
		title: string;
		/** Already framed (`framedHtml` or `loadPage`). */
		html: string | Promise<string> | null;
	} = $props();

	const widths = [
		{ id: 'desktop', label: 'Desktop', icon: Monitor, px: null },
		{ id: 'tablet', label: 'Tablet', icon: Tablet, px: 820 },
		{ id: 'phone', label: 'Phone', icon: Smartphone, px: 390 }
	] as const;
	type Width = (typeof widths)[number]['id'];

	// A phone opens at phone width; anything wider at desktop width.
	let width = $state<Width>('desktop');
	const px = $derived(widths.find((w) => w.id === width)?.px ?? null);

	$effect(() => {
		if (open) width = window.matchMedia('(max-width: 640px)').matches ? 'phone' : 'desktop';
	});
</script>

<Dialog.Root bind:open>
	<Dialog.Content
		class="flex h-[95dvh] w-[95vw] max-w-[95vw] flex-col gap-0 overflow-hidden p-0 sm:max-w-[95vw]"
		showCloseButton={false}
	>
		{#if open && html !== null}
			<div class="flex items-center gap-2 border-b px-3 py-2">
				<AppWindow class="size-4 shrink-0 text-muted-foreground" />
				<Dialog.Title class="min-w-0 truncate text-sm font-medium">{title}</Dialog.Title>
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
				{#if typeof html === 'string'}
					<div class="mx-auto h-full overflow-hidden {px ? 'rounded-lg shadow-lg ring-1 ring-foreground/10' : ''}" style={px ? `width:min(100%, ${px}px)` : ''}>
						<PageFrame {html} {title} class="h-full" />
					</div>
				{:else}
					{#await html then src}
						<div class="mx-auto h-full overflow-hidden {px ? 'rounded-lg shadow-lg ring-1 ring-foreground/10' : ''}" style={px ? `width:min(100%, ${px}px)` : ''}>
							<PageFrame html={src} {title} class="h-full" />
						</div>
					{:catch err}
						<p class="p-4 text-sm text-muted-foreground">{err.message}</p>
					{/await}
				{/if}
			</div>
		{/if}
	</Dialog.Content>
</Dialog.Root>
