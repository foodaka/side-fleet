<script lang="ts">
	// The control plane's pages, as tabs over each of them (the sidebar has one link to them all).
	import { page } from '$app/state';
	import { control } from '#lib/sf/control.svelte';
	import type { LayoutProps } from './$types';

	let { children }: LayoutProps = $props();

	const path = $derived(page.url.hash.replace(/^#/, '') || '/');
	const tabs = [
		{ href: '#/control', label: 'Dashboard', on: (p: string) => p === '/control' },
		{ href: '#/control/agents', label: 'Agents', on: (p: string) => p.startsWith('/control/agents') },
		{ href: '#/control/activity', label: 'Activity', on: (p: string) => p.startsWith('/control/activity') },
		{ href: '#/control/approvals', label: 'Approvals', on: (p: string) => p.startsWith('/control/approvals') },
		{ href: '#/control/policies', label: 'Policies', on: (p: string) => p.startsWith('/control/policies') },
		{ href: '#/control/audit', label: 'Audit log', on: (p: string) => p.startsWith('/control/audit') }
	];

	// On a phone the row scrolls: keep the open tab in sight.
	let row = $state<HTMLElement | null>(null);
	$effect(() => {
		// The counts make their tabs wider when they arrive.
		void [path, control.agents, control.pending];
		row?.querySelector('[aria-current]')?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
	});
</script>

{#if control.available && control.mode && control.mode !== 'off'}
	<nav class="mx-auto w-full max-w-6xl px-4 pt-3 md:px-8" aria-label="Control plane">
		<div bind:this={row} class="flex gap-1 overflow-x-auto border-b [scrollbar-width:none]">
			{#each tabs as t (t.href)}
				{@const on = t.on(path)}
				<a
					href={t.href}
					aria-current={on ? 'page' : undefined}
					class="flex h-10 shrink-0 items-center gap-1.5 border-b-2 px-3 text-[13px] transition-colors {on ? 'border-foreground font-medium text-foreground' : 'border-transparent text-muted-foreground hover:text-foreground'}"
				>
					{t.label}
					{#if t.href === '#/control/agents' && control.agents !== null}
						<span class="tnum text-[11.5px] font-normal text-muted-foreground">{control.agents}</span>
					{:else if t.href === '#/control/approvals' && control.pending > 0}
						<span class="tnum inline-flex h-4.5 min-w-5 items-center justify-center rounded-full bg-queue-soft px-1.5 text-[11px] font-semibold text-queue-ink" aria-label="{control.pending} pending">{control.pending}</span>
					{/if}
				</a>
			{/each}
		</div>
	</nav>
{/if}
{@render children()}
