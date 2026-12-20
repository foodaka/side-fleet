<script lang="ts">
	// The repo menu: a search box over every repo on your machines, with the ones you used last and the
	// ones you pinned on top. Used by the new-task composer and the new-benchmark dialog.
	import { Popover } from 'bits-ui';
	import { toast } from 'svelte-sonner';
	import { untrack } from 'svelte';
	import Search from '@lucide/svelte/icons/search';
	import Check from '@lucide/svelte/icons/check';
	import ChevronDown from '@lucide/svelte/icons/chevron-down';
	import Pin from '@lucide/svelte/icons/pin';
	import FolderPlus from '@lucide/svelte/icons/folder-plus';
	import { Kbd } from '#lib/components/ui/kbd';
	import { cn } from '#lib/utils';
	import { fleet } from '../state.svelte';
	import { repoKey, repoLabel } from '../format';
	import { hiddenCount, labelParts, recentRepos, repoRows, type RepoSection } from '../repoMenu';
	import ProjectIcon from './ProjectIcon.svelte';

	let {
		value,
		repos,
		onpick,
		unavailable = () => '',
		onnewproject,
		triggerClass = '',
		align = 'start'
	}: {
		/** The chosen repo's key, '' for none. */
		value: string;
		/** Every repo the menu offers. */
		repos: string[];
		onpick: (repo: string) => void;
		/** Why a repo can't be chosen right now ('offline'), '' when it can. */
		unavailable?: (repo: string) => string;
		/** Offer "New project…" at the bottom. */
		onnewproject?: () => void;
		triggerClass?: string;
		align?: 'start' | 'center' | 'end';
	} = $props();

	let open = $state(false);
	let q = $state('');
	let act = $state(0);
	let input: HTMLInputElement | undefined = $state();
	let list: HTMLDivElement | undefined = $state();
	// Sections are worked out with the pins as they were when the menu opened, so pinning a repo
	// marks it in place instead of moving it out from under the pointer.
	let pinnedAtOpen = $state<ReadonlySet<string>>(new Set());
	let recentAtOpen = $state<string[]>([]);

	$effect(() => {
		if (!open) return;
		untrack(() => {
			pinnedAtOpen = new Set(fleet.added ?? []);
			recentAtOpen = recentRepos(fleet.runs.filter((r) => !fleet.othersRun(r) && r.kind === 'agent' && !r.review_of));
			q = '';
		});
	});

	// A machine's folder name for a repo is searched too: it can differ from the repo's name.
	const folders = $derived.by(() => {
		const m = new Map<string, string[]>();
		fleet.workers.forEach((w) =>
			(w.capabilities.repos ?? []).forEach((r) => {
				const k = repoKey(r);
				if (r.name !== repoLabel(k).split('/').pop()) m.set(k, [...(m.get(k) ?? []), r.name]);
			})
		);
		return m;
	});
	const menu = $derived({ repos, pinned: pinnedAtOpen, recent: recentAtOpen, current: value, query: q, label: repoLabel, aliases: (r: string) => folders.get(r) ?? [] });
	const rows = $derived(repoRows(menu));
	const hidden = $derived(hiddenCount(menu));
	const pickable = (r: string) => !unavailable(r);

	// Start on the chosen repo (or the first one) each time the list changes.
	$effect(() => {
		const rs = rows;
		untrack(() => {
			const i = q ? 0 : rs.findIndex((r) => r.repo === value);
			act = Math.max(0, i);
			if (!q) requestAnimationFrame(() => scrollTo(act));
		});
	});

	const HEADINGS: Record<RepoSection, string> = { recent: 'Recent', pinned: 'Pinned', other: 'Other repos', all: '', matches: '' };

	function scrollTo(i: number) {
		list?.querySelector(`[data-i="${i}"]`)?.scrollIntoView({ block: 'nearest' });
	}
	function move(d: number) {
		if (!rows.length) return;
		act = (act + d + rows.length) % rows.length;
		scrollTo(act);
	}
	function pick(r: string) {
		if (!pickable(r)) return;
		open = false;
		onpick(r);
	}
	async function togglePin(r: string) {
		try {
			await fleet.togglePinned(r);
		} catch (e) {
			toast.error(fleet.added?.has(r) ? 'Could not unpin' : 'Could not pin', { description: (e as Error).message });
		}
	}
	function onkey(e: KeyboardEvent) {
		if (e.isComposing) return;
		if (e.key === 'ArrowDown') { e.preventDefault(); move(1); }
		else if (e.key === 'ArrowUp') { e.preventDefault(); move(-1); }
		else if (e.key === 'Home' && !q) { e.preventDefault(); act = 0; scrollTo(0); }
		else if (e.key === 'End' && !q) { e.preventDefault(); act = rows.length - 1; scrollTo(act); }
		else if (e.key === 'Enter') {
			e.preventDefault();
			// Enter with nothing highlighted can't happen while there are rows; a lone match is picked.
			if (rows[act]) pick(rows[act].repo);
		}
	}
	const optionId = (i: number) => `repo-menu-${uid}-${i}`;
	const uid = Math.random().toString(36).slice(2, 8);
</script>

<Popover.Root bind:open>
	<Popover.Trigger
		data-repo-trigger
		aria-label="Repo: {repoLabel(value) || 'none chosen'}"
		class={cn(
			'inline-flex h-8 min-w-0 items-center gap-1.5 rounded-full px-2.5 font-mono text-[12.5px] outline-none transition-colors hover:bg-accent focus-visible:ring-3 focus-visible:ring-ring/50 data-[state=open]:bg-accent',
			triggerClass
		)}
	>
		{#if value}<ProjectIcon repo={value} size={14} />{/if}
		<span class="truncate">{repoLabel(value) || 'Choose a repo'}</span>
		<ChevronDown class="size-3.5 shrink-0 opacity-60" />
	</Popover.Trigger>
	<Popover.Portal>
		<Popover.Content
			{align}
			sideOffset={4}
			collisionPadding={8}
			class="z-50 flex w-[min(22rem,calc(100vw-1rem))] flex-col overflow-hidden rounded-lg bg-popover text-popover-foreground shadow-md ring-1 ring-foreground/10 outline-none data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=open]:animate-in data-[state=open]:fade-in-0"
			onOpenAutoFocus={(e) => { e.preventDefault(); input?.focus(); }}
		>
			<div class="relative border-b">
				<Search class="pointer-events-none absolute top-1/2 left-3 size-3.5 -translate-y-1/2 text-muted-foreground" />
				<input
					bind:this={input}
					bind:value={q}
					class="h-10 w-full bg-transparent pr-3 pl-8.5 text-[13px] outline-none placeholder:text-muted-foreground"
					placeholder={repos.length > 1 ? `Search ${repos.length} repos` : 'Search repos'}
					role="combobox"
					aria-expanded="true"
					aria-controls="repo-menu-{uid}"
					aria-activedescendant={rows[act] ? optionId(act) : undefined}
					aria-autocomplete="list"
					autocomplete="off"
					spellcheck="false"
					onkeydown={onkey}
				/>
			</div>
			<div bind:this={list} id="repo-menu-{uid}" role="listbox" aria-label="Repos" class="max-h-[min(20rem,50vh)] overflow-y-auto overscroll-contain p-1">
				{#each rows as row, i (row.repo)}
					{@const heading = HEADINGS[row.section]}
					{#if heading && row.section !== rows[i - 1]?.section}
						<div class="px-2 pt-2 pb-1 text-[11px] font-medium text-muted-foreground {i ? 'mt-1 border-t' : ''}" role="presentation">{heading}</div>
					{/if}
					{@const why = unavailable(row.repo)}
					{@const pinnedNow = !!fleet.added?.has(row.repo)}
					<div
						id={optionId(i)}
						data-i={i}
						role="option"
						aria-selected={row.repo === value}
						aria-disabled={!!why}
						tabindex="-1"
						class="group flex h-8 cursor-default items-center gap-2 rounded-md pr-1 pl-2 select-none {i === act ? 'bg-accent text-accent-foreground' : ''} {why ? 'opacity-55' : ''}"
						onmousemove={() => (act = i)}
						onclick={() => pick(row.repo)}
						onkeydown={() => {}}
					>
						<ProjectIcon repo={row.repo} size={14} />
						<span class="min-w-0 flex-1 truncate font-mono text-[12.5px]" title={repoLabel(row.repo)}>
							{#each labelParts(repoLabel(row.repo), q) as p}<span class={cn(p.dim && 'text-muted-foreground', p.mark && 'rounded-[2px] bg-queue-soft text-foreground')}>{p.t}</span>{/each}
						</span>
						{#if why}<span class="shrink-0 text-xs text-muted-foreground">{why}</span>{/if}
						<button
							type="button"
							tabindex="-1"
							class="grid size-6 shrink-0 place-items-center rounded text-muted-foreground transition-opacity hover:bg-background/70 hover:text-foreground {pinnedNow ? 'opacity-100' : 'opacity-0 group-hover:opacity-100 focus-visible:opacity-100'} {i === act ? 'opacity-100' : ''}"
							aria-label={pinnedNow ? `Unpin ${repoLabel(row.repo)}` : `Pin ${repoLabel(row.repo)}`}
							title={pinnedNow ? 'Unpin' : 'Pin to the top of this menu'}
							onclick={(e) => { e.stopPropagation(); void togglePin(row.repo); }}
						>
							<Pin class="size-3.5 {pinnedNow ? 'fill-current' : ''}" />
						</button>
						<span class="grid size-4 shrink-0 place-items-center">{#if row.repo === value}<Check class="size-3.5" />{/if}</span>
					</div>
				{:else}
					<div class="px-3 py-6 text-center text-[13px] text-muted-foreground">
						{repos.length ? `No repo matches “${q.trim()}”.` : 'No repos on your online machines yet.'}
					</div>
				{/each}
				{#if hidden > 0}
					<button
						type="button"
						tabindex="-1"
						class="mt-1 w-full border-t px-2 pt-2 pb-1 text-left text-xs text-muted-foreground hover:text-foreground"
						onclick={() => input?.focus()}
					>Type to search {hidden} more {hidden === 1 ? 'repo' : 'repos'}</button>
				{/if}
			</div>
			<div class="flex items-center gap-1 border-t bg-muted/40 px-1.5 py-1">
				{#if onnewproject}
					<button type="button" class="inline-flex h-7 items-center gap-1.5 rounded-md px-2 text-xs text-muted-foreground hover:bg-accent hover:text-foreground" onclick={() => { open = false; onnewproject(); }}>
						<FolderPlus class="size-3.5" />New project
					</button>
				{/if}
				<button type="button" class="inline-flex h-7 items-center gap-1.5 rounded-md px-2 text-xs text-muted-foreground hover:bg-accent hover:text-foreground" onclick={() => { open = false; fleet.pickerOpen = true; }}>
					<Pin class="size-3.5" />Pin repos…
				</button>
				<span class="ml-auto hidden items-center gap-1 pr-1 text-[11px] text-muted-foreground md:flex"><Kbd>↑</Kbd><Kbd>↓</Kbd><Kbd>↵</Kbd></span>
			</div>
		</Popover.Content>
	</Popover.Portal>
</Popover.Root>
