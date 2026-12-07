<script lang="ts">
	// Briefs backlog: tasks queued from each project’s briefs/ folder, grouped by project and state.
	import { page } from '$app/state';
	import { goto } from '$app/navigation';
	import { untrack } from 'svelte';
	import { toast } from 'svelte-sonner';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu';
	import { Button } from '#lib/components/ui/button';
	import Search from '@lucide/svelte/icons/search';
	import ListFilter from '@lucide/svelte/icons/list-filter';
	import RefreshCw from '@lucide/svelte/icons/refresh-cw';
	import RotateCcw from '@lucide/svelte/icons/rotate-ccw';
	import FileText from '@lucide/svelte/icons/file-text';
	import X from '@lucide/svelte/icons/x';
	import { api, ApiError } from '#lib/sf/api';
	import { fleet } from '#lib/sf/state.svelte';
	import { briefs } from '#lib/sf/briefs.svelte';
	import {
		briefPrLabel,
		briefsHref,
		briefTitle,
		emptyBriefsCopy,
		groupBriefsByProject,
		repoFromUrl,
		type BriefGroupId
	} from '#lib/sf/briefs';
	import { agentModel, agentName, plural, rel, repoKey, repoLabel } from '#lib/sf/format';
	import { projectName } from '#lib/sf/projects.svelte';
	import type { BriefRef, BriefRow, Run } from '#lib/sf/types';
	import AgentIcon from '#lib/sf/ui/AgentIcon.svelte';
	import PrIcon from '#lib/sf/ui/PrIcon.svelte';
	import ProjectIcon from '#lib/sf/ui/ProjectIcon.svelte';
	import StatusDot from '#lib/sf/ui/StatusDot.svelte';
	import { cn } from '#lib/utils';

	const repoFilter = $derived(repoFromUrl(page.url.hash, page.url.search));
	const empty = emptyBriefsCopy();

	let query = $state('');
	let requeuing = $state<Set<string>>(new Set());

	$effect(() => {
		const r = repoFilter;
		void fleet.orgId;
		if (!fleet.loaded) return;
		return untrack(() => briefs.watchPage(r));
	});

	const unavailable = $derived(briefs.available === false);
	const rows = $derived<BriefRow[] | null>(
		repoFilter ? briefs.filteredRows : briefs.loaded ? briefs.rows : null
	);
	const error = $derived(repoFilter ? briefs.pageError : briefs.error);

	/** Repos at least one of your own registered machines has (so a retry can run). */
	const myRepos = $derived(
		new Set(
			fleet.mine.flatMap((w) =>
				(w.capabilities.repos ?? []).flatMap((r) => (r.id ? [r.id, r.name] : [r.name]))
			)
		)
	);

	/** Every repo with briefs in this org (plus the active filter, if set). */
	const repos = $derived.by(() => {
		const set = new Set<string>();
		for (const r of briefs.rows) set.add(r.repo);
		for (const r of rows ?? []) set.add(r.repo);
		if (repoFilter) set.add(repoFilter);
		return [...set].sort((a, b) => a.localeCompare(b));
	});

	const filtered = $derived.by(() => {
		const list = rows ?? [];
		const q = query.trim().toLowerCase();
		if (!q) return list;
		return list.filter((r) =>
			[briefTitle(r), r.path, r.repo, repoLabel(r.repo), r.worker_id ?? '', fleet.workerName(r.worker_id)]
				.some((s) => s.toLowerCase().includes(q))
		);
	});

	const sections = $derived(groupBriefsByProject(filtered));

	function pickRepo(next: string) {
		void goto(briefsHref(next), { replaceState: true });
	}

	async function queueAgain(row: BriefRow) {
		if (!myRepos.has(row.repo) || requeuing.has(row.run_id)) return;
		const adding = new Set(requeuing);
		adding.add(row.run_id);
		requeuing = adding;
		try {
			const prev = await api<Run>(`/v1/runs/${encodeURIComponent(row.run_id)}`);
			if (!prev.task?.trim()) {
				toast.error('Couldn’t queue the brief again', { description: 'The previous run has no task text.' });
				return;
			}
			const targetRepo = prev.repo || row.repo;
			// Only keep a pinned machine if it is still one of your own registered machines with this repo.
			const pinnedMine =
				prev.pinned_worker_id &&
				fleet.mine.some(
					(w) =>
						w.id === prev.pinned_worker_id &&
						(w.capabilities.repos ?? []).some((r) => repoKey(r) === targetRepo || r.name === targetRepo)
				)
					? prev.pinned_worker_id
					: undefined;
			const brief: BriefRef = prev.brief?.path
				? prev.brief
				: { path: row.path, title: row.title || briefTitle(row), sha256: row.sha256 ?? '' };
			const created = await api<{ id: string }>('/v1/runs', {
				method: 'POST',
				body: JSON.stringify({
					task: prev.task,
					agent: prev.agent,
					model: prev.model,
					effort: prev.effort || undefined,
					repo: targetRepo,
					permission_mode: prev.permission_mode || undefined,
					isolation: prev.isolation || 'worktree',
					failover: prev.failover ?? true,
					worker_id: pinnedMine,
					brief,
					again: true
				})
			});
			toast('Brief queued again', {
				description: briefTitle(row),
				action: { label: 'Open', onClick: () => void goto('#/runs/' + created.id) }
			});
			void fleet.refresh();
			await briefs.refresh({ force: true, both: true });
		} catch (e) {
			if (e instanceof ApiError && e.status === 409) {
				toast('Already queued', { description: e.message });
				await briefs.refresh({ force: true, both: true });
			} else {
				toast.error('Couldn’t queue the brief again', { description: (e as Error).message });
			}
		} finally {
			const done = new Set(requeuing);
			done.delete(row.run_id);
			requeuing = done;
		}
	}
</script>

<svelte:head><title>{repoFilter ? `${projectName(repoFilter)} briefs` : 'Briefs'} · Sidefleet</title></svelte:head>

{#snippet briefRow(row: BriefRow, group: BriefGroupId)}
	{@const title = briefTitle(row)}
	{@const machine = fleet.workerName(row.worker_id)}
	{@const at = row.finished_at || row.created_at}
	{@const busy = requeuing.has(row.run_id)}
	<li class="group/row relative flex flex-wrap items-start gap-x-3 gap-y-2 rounded-xl px-2.5 py-2.5 transition-colors hover:bg-accent/40 sm:flex-nowrap">
		<span class="grid h-5 w-2.5 shrink-0 place-items-center">
			<StatusDot status={row.state} class={group === 'done' ? 'opacity-45' : ''} />
		</span>
		<div class="min-w-0 flex-1 basis-52">
			<p class="flex min-w-0 items-center gap-1.5 text-[14px]">
				<!-- The title covers the row: clicking anywhere opens the task. -->
				<a
					href="#/runs/{row.run_id}"
					class="min-w-0 truncate font-medium after:absolute after:inset-0 after:rounded-xl"
					{title}
				>{title}</a>
				{#if group === 'failed' && row.state === 'stopped'}
					<span class="shrink-0 rounded-full bg-muted px-1.5 py-px text-[11px] text-muted-foreground">Stopped</span>
				{/if}
			</p>
			<p class="mt-0.5 flex min-w-0 flex-wrap items-center gap-x-2.5 gap-y-0.5 text-xs text-muted-foreground">
				<span class="max-w-[22rem] truncate font-mono text-[11.5px]" title={row.path}>{row.path}</span>
				<span class="inline-flex shrink-0 items-center gap-1" title={agentModel(row.agent, row.model ?? '')}>
					<AgentIcon agent={row.agent} class="size-3" />
					<span class="max-sm:hidden">{agentName(row.agent)}</span>
				</span>
				{#if machine}
					<span class="max-w-[12rem] truncate" title="Machine: {machine}">{machine}</span>
				{/if}
			</p>
		</div>
		<div class="ml-auto flex shrink-0 items-center gap-2 self-center pl-5.5 sm:pl-0">
			{#if row.pr}
				<a
					href={row.pr.url}
					target="_blank"
					rel="noopener noreferrer"
					class="relative z-10 inline-flex items-center gap-1 rounded-md bg-muted px-1.5 py-0.5 text-xs text-muted-foreground hover:text-foreground"
					title={row.pr.number ? `Open pull request #${row.pr.number} on GitHub` : 'Open pull request on GitHub'}
				>
					<PrIcon state={row.pr.state} draft={!!row.pr.draft} />
					{#if row.pr.number}<span class="tnum text-foreground/80">#{row.pr.number}</span>{/if}
					<span>{briefPrLabel(row.pr)}</span>
				</a>
			{/if}
			{#if group === 'failed' && myRepos.has(row.repo)}
				<Button
					variant="outline"
					size="xs"
					class="relative z-10 rounded-full"
					disabled={busy}
					onclick={() => void queueAgain(row)}
				>
					<RotateCcw class={cn('size-3', busy && 'animate-spin')} />{busy ? 'Queueing…' : 'Queue again'}
				</Button>
			{/if}
			<span
				class="tnum min-w-[3.5rem] text-right text-xs text-muted-foreground"
				title={at ? new Date(at).toLocaleString() : ''}
			>{rel(at, fleet.now)}</span>
		</div>
	</li>
{/snippet}

<section class="mx-auto flex w-full max-w-4xl flex-col gap-5 px-4 py-8 md:px-8">
	<header class="flex flex-col gap-1">
		<h1 class="text-[22px] font-semibold tracking-tight">Briefs</h1>
		<p class="text-[13px] leading-relaxed text-muted-foreground">
			Tasks queued from each project’s <code class="font-mono text-[12px] text-foreground/80">briefs/</code> folder, grouped by where they stand.
		</p>
	</header>

	{#if !unavailable}
		<div class="flex flex-wrap items-center gap-2">
			<label class="relative min-w-[14rem] flex-1">
				<span class="sr-only">Search briefs</span>
				<Search class="pointer-events-none absolute top-1/2 left-3 size-3.5 -translate-y-1/2 text-muted-foreground" />
				<input
					bind:value={query}
					placeholder="Search briefs"
					class="h-9 w-full rounded-full border border-input bg-card pr-3 pl-8.5 text-[13px] outline-none placeholder:text-faint focus:shadow-[0_0_0_4px_color-mix(in_oklab,var(--ring)_8%,transparent)]"
				/>
			</label>
			{#if repos.length > 1 || repoFilter}
				<DropdownMenu.Root>
					<DropdownMenu.Trigger class={cn('inline-flex h-9 max-w-[16rem] items-center gap-1.5 rounded-full border bg-card px-3 text-[12.5px] hover:text-foreground', repoFilter ? 'text-foreground' : 'text-muted-foreground')}>
						{#if repoFilter}
							<ProjectIcon repo={repoFilter} size={14} />
							<span class="truncate">{projectName(repoFilter)}</span>
						{:else}
							<ListFilter class="size-3.5" />All projects
						{/if}
					</DropdownMenu.Trigger>
					<DropdownMenu.Content align="end" class="w-60">
						<DropdownMenu.Label class="text-xs text-muted-foreground">Project</DropdownMenu.Label>
						<DropdownMenu.RadioGroup value={repoFilter} onValueChange={pickRepo}>
							<DropdownMenu.RadioItem value="">All projects</DropdownMenu.RadioItem>
							{#each repos as r (r)}
								<DropdownMenu.RadioItem value={r}>
									<ProjectIcon repo={r} size={14} /><span class="truncate font-mono text-[12px]">{repoLabel(r)}</span>
								</DropdownMenu.RadioItem>
							{/each}
						</DropdownMenu.RadioGroup>
					</DropdownMenu.Content>
				</DropdownMenu.Root>
				{#if repoFilter}
					<button
						type="button"
						onclick={() => pickRepo('')}
						class="inline-flex h-9 items-center gap-1 rounded-full border bg-card px-3 text-[12.5px] text-muted-foreground hover:text-foreground"
						title="Show briefs from all projects"
					>
						<X class="size-3.5" />Clear filter
					</button>
				{/if}
			{/if}
			<button
				type="button"
				onclick={() => void briefs.refresh({ force: true, loud: true, both: true })}
				disabled={briefs.refreshing}
				class="inline-flex size-9 items-center justify-center rounded-full border bg-card text-muted-foreground hover:text-foreground disabled:opacity-70"
				aria-label="Refresh briefs"
				title="Refresh briefs"
			>
				<RefreshCw class={cn('size-3.5', briefs.refreshing && 'animate-spin')} />
			</button>
		</div>
	{/if}

	{#if unavailable}
		<div class="flex flex-col items-start gap-2 rounded-xl border border-dashed p-6">
			<FileText class="size-5 text-muted-foreground" />
			<h2 class="text-[15px] font-medium">Briefs aren’t available yet</h2>
			<p class="max-w-lg text-[13px] leading-relaxed text-muted-foreground">
				This control plane doesn’t serve the briefs endpoint yet. Update the server to use the briefs backlog.
			</p>
		</div>
	{:else if error && rows === null}
		<p class="rounded-xl border border-err/30 bg-err-soft/40 p-4 text-[13px] text-err-ink">Couldn’t load briefs: {error}</p>
	{:else if rows === null}
		<div class="grid gap-2">
			{#each [0, 1, 2, 3] as i (i)}<div class="h-16 animate-pulse rounded-xl bg-muted"></div>{/each}
		</div>
	{:else if !rows.length}
		<div class="flex flex-col items-start gap-2 rounded-xl border border-dashed p-6">
			<FileText class="size-5 text-muted-foreground" />
			<p class="max-w-lg text-[13px] leading-relaxed text-muted-foreground">
				{#if repoFilter}
					No briefs in <span class="font-medium text-foreground">{projectName(repoFilter)}</span> yet. Write one with <code class="rounded bg-code px-1.5 py-0.5 font-mono text-[12px] text-foreground">{empty.add}</code>{empty.between}<code class="rounded bg-code px-1.5 py-0.5 font-mono text-[12px] text-foreground">{empty.queue}</code>{empty.after}
				{:else}
					{empty.beforeAdd}<code class="rounded bg-code px-1.5 py-0.5 font-mono text-[12px] text-foreground">{empty.add}</code>{empty.between}<code class="rounded bg-code px-1.5 py-0.5 font-mono text-[12px] text-foreground">{empty.queue}</code>{empty.after}
				{/if}
			</p>
			{#if repoFilter && briefs.rows.length > 0}
				<a href="#/briefs" class="mt-1 text-[13px] font-medium text-foreground underline underline-offset-2">Show all projects</a>
			{/if}
		</div>
	{:else if !sections.length}
		<div class="flex flex-col items-start gap-2 rounded-xl border border-dashed p-6">
			<FileText class="size-5 text-muted-foreground" />
			<h2 class="text-[15px] font-medium">Nothing matches</h2>
			<p class="max-w-lg text-[13px] leading-relaxed text-muted-foreground">
				Try another search, or clear the search box.
			</p>
		</div>
	{:else}
		<div class="flex flex-col gap-8">
			{#each sections as section (section.repo)}
				<div class="flex flex-col gap-3">
					<div class="flex items-center gap-2.5">
						<ProjectIcon repo={section.repo} size={20} />
						<h2 class="min-w-0 truncate text-[15px] font-semibold tracking-tight" title={section.repo}>{projectName(section.repo)}</h2>
						{#if repoLabel(section.repo) !== projectName(section.repo)}
							<span class="hidden truncate font-mono text-[12px] text-muted-foreground sm:inline">{repoLabel(section.repo)}</span>
						{/if}
						<span class="tnum ml-auto shrink-0 text-xs text-muted-foreground">{plural(section.total, 'brief')}</span>
					</div>
					<div class="flex flex-col gap-4">
						{#each section.groups as g (g.id)}
							<div class="flex flex-col">
								<h3 class="flex items-center gap-2 pb-1.5 text-xs font-medium text-muted-foreground">
									{g.label}<span class="tnum font-normal">{g.items.length}</span><span class="h-px flex-1 bg-border"></span>
								</h3>
								<ul class="flex flex-col">
									{#each g.items as row (row.repo + ':' + row.path)}
										{@render briefRow(row, g.id)}
									{/each}
								</ul>
							</div>
						{/each}
					</div>
				</div>
			{/each}
		</div>
	{/if}
</section>
