<script lang="ts">
	import Plus from '@lucide/svelte/icons/plus';
	import { onMount, tick } from 'svelte';
	import { goto } from '$app/navigation';
	import { fleet } from '../state.svelte';
	import { seen } from '../seen.svelte';
	import { held, inbox, inboxDetail, reasonInk, reasonTone, shortLabel } from '../inbox.svelte';
	import { canSignIn, signInDialog } from '../signin.svelte';
	import { busyText } from '../busy';
	import { agentModel, agentName, ago, dayGroup, duration, modelName, repoKey, repoLabel, scheduled, startTime, plural } from '../format';
	import { topic, writesTitles } from '../topic';
	import type { InboxItem, RunSummary } from '../types';
	import StatusDot from './StatusDot.svelte';
	import PrIcon from './PrIcon.svelte';
	import AgentIcon from './AgentIcon.svelte';
	import NotifyItem from './NotifyItem.svelte';
	import Avatar from './Avatar.svelte';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu';
	import Ellipsis from '@lucide/svelte/icons/ellipsis';
	import GitFork from '@lucide/svelte/icons/git-fork';
	import Check from '@lucide/svelte/icons/check';
	import Archive from '@lucide/svelte/icons/archive';
	import ArchiveRestore from '@lucide/svelte/icons/archive-restore';
	import ChevronRight from '@lucide/svelte/icons/chevron-right';
	import AlarmClock from '@lucide/svelte/icons/alarm-clock';
	import FolderGit2 from '@lucide/svelte/icons/folder-git-2';
	import Pin from '@lucide/svelte/icons/pin';
	import PinOff from '@lucide/svelte/icons/pin-off';
	import Pencil from '@lucide/svelte/icons/pencil';
	import RefreshCw from '@lucide/svelte/icons/refresh-cw';
	import * as Dialog from '#lib/components/ui/dialog';
	import { Button } from '#lib/components/ui/button';
	import { prefs } from '../prefs.svelte';
	import { isSnoozed, localInput, presetTime, wakeLabel } from '../snooze';
	import { projects, projectName } from '../projects.svelte';
	import { reviewState, verdictLabel, verdictTone } from '../review';
	import ProjectIcon from './ProjectIcon.svelte';
	import ProjectIconPicker from './ProjectIconPicker.svelte';
	import ReviewSettings from './ReviewSettings.svelte';
	import SquarePen from '@lucide/svelte/icons/square-pen';
	import Sparkles from '@lucide/svelte/icons/sparkles';
	import Smile from '@lucide/svelte/icons/smile';
	import Eye from '@lucide/svelte/icons/eye';
	import EyeOff from '@lucide/svelte/icons/eye-off';
	import CircleCheck from '@lucide/svelte/icons/circle-check';
	import CircleX from '@lucide/svelte/icons/circle-x';
	import TriangleAlert from '@lucide/svelte/icons/triangle-alert';
	import ChevronsDownUp from '@lucide/svelte/icons/chevrons-down-up';
	import ChevronsUpDown from '@lucide/svelte/icons/chevrons-up-down';
	import ListFilter from '@lucide/svelte/icons/list-filter';

	let { query = '', activeId = null }: { query?: string; activeId?: string | null } = $props();

	let scroller = $state<HTMLElement | null>(null);
	let showArchived = $state(false);
	let showSnoozed = $state(false);

	// "Pick a date and time…" for one thread.
	let picking = $state<RunSummary | null>(null);
	let pickAt = $state('');
	function pick(r: RunSummary) {
		picking = r;
		pickAt = localInput(presetTime({ label: '', time: '09:00', day: 'tomorrow' }, Date.now()));
	}
	const pickedTime = $derived(pickAt ? new Date(pickAt) : null);
	const pickOk = $derived(!!pickedTime && !isNaN(pickedTime.getTime()) && pickedTime.getTime() > fleet.now);
	function snoozePicked(e: Event) {
		e.preventDefault();
		if (!picking || !pickOk) return;
		void fleet.setSnoozed(picking, pickedTime);
		picking = null;
	}

	function toggleArchived() {
		showArchived = !showArchived;
		if (showArchived) void fleet.loadArchived();
	}

	const live = (r: RunSummary) => r.thread_status === 'running' || r.thread_status === 'queued';

	// With teammates: your own tasks, or everyone's. The choice sticks.
	const SCOPE = 'sidefleet_runs_scope';
	let scope = $state<'mine' | 'team'>('mine');
	try { if (localStorage.getItem(SCOPE) === 'team') scope = 'team'; } catch { /* storage blocked */ }
	function setScope(s: 'mine' | 'team') {
		scope = s;
		try { localStorage.setItem(SCOPE, s); } catch { /* storage blocked */ }
	}
	const filtering = $derived(fleet.multi && !!fleet.userId);
	const scoped = $derived(filtering && scope === 'mine' ? fleet.runs.filter((r) => r.created_by === fleet.userId) : fleet.runs);
	// Snoozed threads wait in their own section and come back on their own when the time comes.
	const awake = $derived(scoped.filter((r) => !isSnoozed(r, fleet.now)));
	// Each task is in one place: Needs you, else Pinned (in the order they were pinned), else Running,
	// else by project or time.
	const byId = $derived(new Map(fleet.runs.map((r) => [r.id, r])));
	// Yours whichever of Mine and Team is chosen: the inbox is. The open task's row stays until you go
	// elsewhere, unless it's moved on: you replied, snoozed or archived it.
	const needs = $derived(
		inbox.needs.filter((i) => {
			if (inbox.items.some((x) => x.id === i.id)) return true;
			const r = byId.get(i.id);
			return !!r && !live(r) && !isSnoozed(r, fleet.now);
		})
	);
	const needIds = $derived(new Set(needs.map((i) => i.id)));
	const NEEDS_SHOWN = 5;
	let allNeeds = $state(false);
	const shownNeeds = $derived(allNeeds ? needs : needs.filter((i, n) => n < NEEDS_SHOWN || i.id === activeId));
	const needCount = $derived(needs.length + (fleet.updateNotice ? 1 : 0));
	const rest = $derived(awake.filter((r) => !needIds.has(r.id)));
	const pinned = $derived(rest.filter((r) => r.pinned_at).sort((a, b) => a.pinned_at!.localeCompare(b.pinned_at!)));
	const runs = $derived(rest.filter((r) => !r.pinned_at));

	function openMachines() {
		fleet.clearUpdateNotice();
		void goto('#/machines');
	}
	function clearNeeds() {
		fleet.clearUpdateNotice();
		void inbox.clearAll();
	}
	function signIn(i: InboxItem) {
		const s = i.sign_in;
		if (s?.worker_id) signInDialog.open({ worker_id: s.worker_id, machine: s.machine ?? s.worker_id, agent: s.agent });
	}
	const snoozed = $derived(scoped.filter((r) => isSnoozed(r, fleet.now)).sort((a, b) => a.snoozed_until!.localeCompare(b.snoozed_until!)));
	const theirs = $derived(filtering ? fleet.runs.filter((r) => r.created_by !== fleet.userId && !isSnoozed(r, fleet.now)).length : 0);

	/** The repo most runs are in; rows from any other repo say which one. */
	const homeRepo = $derived.by(() => {
		const n = new Map<string, number>();
		awake.forEach((r) => n.set(r.repo, (n.get(r.repo) ?? 0) + 1));
		return [...n.entries()].sort((a, b) => b[1] - a[1])[0]?.[0] ?? '';
	});

	const q = $derived(query.trim().toLowerCase());
	// Archived tasks are searched too once their list has been opened.
	const matches = $derived(
		q ? [...fleet.runs, ...(fleet.archived ?? [])].filter((r) => [r.title ?? '', r.task, repoLabel(r.repo), r.worker_id ?? '', fleet.workerName(r.latest_worker_id)].some((s) => s.toLowerCase().includes(q))) : []
	);

	// Threads waiting on you first, then running, then queued, then those scheduled for later (soonest first).
	const later = (r: RunSummary) => scheduled(r, fleet.now);
	const rank = (r: RunSummary) => (r.pending_approvals ? 0 : r.thread_status === 'running' ? 1 : later(r) ? 3 : 2);
	const byStart = (a: RunSummary, b: RunSummary) => (later(a) && later(b) ? new Date(a.start_at!).getTime() - new Date(b.start_at!).getTime() : 0);
	const running = $derived(runs.filter((r) => live(r) && !later(r)).sort((a, b) => rank(a) - rank(b)));
	const upcoming = $derived(runs.filter((r) => live(r) && later(r)).sort(byStart));
	const groups = $derived.by(() => {
		const out: { label: string; runs: RunSummary[] }[] = [];
		for (const r of runs) {
			if (live(r)) continue;
			const label = dayGroup(r.last_activity_at, fleet.now);
			if (out.at(-1)?.label !== label) out.push({ label, runs: [] });
			out.at(-1)!.runs.push(r);
		}
		return out;
	});

	// By project: one group per repo, the latest first. A repo keeps its group while all its tasks are
	// in the sections above, so it doesn't come and go.
	const SHOWN = 5;
	const byProject = $derived(projects.view === 'project');
	// The view button says what the list shows, so the choice stays visible with the menu closed.
	const viewLabel = $derived([filtering ? (scope === 'team' ? 'Team' : 'Mine') : '', byProject ? 'By project' : 'By time'].filter(Boolean).join(' · '));
	const projectGroups = $derived.by(() => {
		const by = new Map<string, RunSummary[]>();
		for (const r of awake) {
			if (r.pinned_at && !needIds.has(r.id)) continue;
			if (!by.has(r.repo)) by.set(r.repo, []);
			by.get(r.repo)!.push(r);
		}
		const listed = (r: RunSummary) => !needIds.has(r.id) && (!live(r) || later(r));
		const sorted = (rs: RunSummary[]) => rs.sort((a, b) => rank(a) - rank(b) || byStart(a, b) || b.last_activity_at.localeCompare(a.last_activity_at));
		return [...by.entries()]
			.map(([repo, all]) => ({ repo, all, runs: sorted(all.filter(listed)), latest: all.reduce((m, r) => (r.last_activity_at > m ? r.last_activity_at : m), '') }))
			.sort((a, b) => b.latest.localeCompare(a.latest));
	});
	const shownGroups = $derived(projectGroups.filter((g) => !projects.hidden.has(g.repo)));
	const hiddenCount = $derived(projectGroups.length - shownGroups.length);
	// Repos one of your machines has now: a new task can start there.
	const myRepos = $derived(new Set(fleet.myOnline.flatMap((w) => (w.capabilities.repos ?? []).map(repoKey))));

	function newTaskIn(repo: string) {
		projects.composeIn = repo;
		void goto('#/');
	}

	/** Why it needs you, in full, for the row's tooltip. */
	const needDetail = (i: InboxItem) => [i.label, inboxDetail(i.detail)].filter(Boolean).join(': ');

	onMount(() => void projects.load());

	// Keep the open run in view, e.g. after opening it from somewhere else.
	$effect(() => {
		const id = activeId;
		if (!id || !scroller) return;
		void tick().then(() => scroller?.querySelector(`[data-run="${CSS.escape(id)}"]`)?.scrollIntoView({ block: 'nearest' }));
	});
</script>

{#snippet row(r: RunSummary, detail: boolean, asleep = false, grouped = false, need: InboxItem | null = null)}
	{@const on = r.id === activeId}
	{@const waiting = on || need ? undefined : inbox.byId.get(r.id)}
	{@const unread = !on && (!!waiting || !!need || seen.unread(r))}
	{@const other = !grouped && (byProject || r.repo !== homeRepo)}
	{@const asking = !!r.pending_approvals && live(r)}
	{@const rev = reviewState(r)}
	{@const inReview = !!rev?.inReview}
	<div class="group/row relative">
	<a
		href="#/runs/{r.id}"
		data-run={r.id}
		aria-current={on ? 'page' : undefined}
		title={need ? `${r.task}\n${needDetail(need)}` : r.task}
		class="group flex items-start gap-2.5 rounded-md px-2.5 py-[7px] text-[13px] leading-[18px] transition-colors pointer-coarse:pr-9 {on
			? 'bg-sidebar-accent text-foreground'
			: 'text-foreground/80 hover:bg-sidebar-accent/60 hover:text-foreground'}"
	>
		<span class="grid h-[18px] w-2 shrink-0 place-items-center">
			{#if need && !held(need)}
				<span aria-hidden="true" class="inline-block size-1.5 shrink-0 rounded-full {reasonTone(need.reason)}"></span>
			{:else if asking || need}
				<span aria-hidden="true" class="inline-block size-1.5 shrink-0 rounded-full bg-queue pulse-run"></span>
			{:else}
				<StatusDot status={r.thread_status} class={r.thread_status === 'succeeded' && !unread ? 'opacity-45' : ''} />
			{/if}
		</span>
		<span class="flex min-w-0 flex-1 flex-col">
			<span class="flex min-w-0 items-center gap-1.5">
				{#if filtering && fleet.othersRun(r)}<Avatar login={fleet.login(r.created_by)} size={14} class="ring-0" />{/if}
				<span class="min-w-0 flex-1 truncate {unread ? 'font-medium text-foreground' : ''} {fleet.retitling[r.id] ? 'animate-pulse' : ''}">{topic(r)}</span>
				{#if !inReview && rev?.verdict}
					{@const tone = verdictTone(rev.verdict)}
					<span
						class="inline-flex shrink-0 items-center group-hover/row:invisible {tone === 'ok' ? 'text-ok-ink' : tone === 'warn' ? 'text-queue-ink' : tone === 'err' ? 'text-err-ink' : 'text-muted-foreground'}"
						title="{rev.agent ? `Reviewed by ${agentName(rev.agent)}` : 'Reviewed'}: {verdictLabel(rev.verdict).toLowerCase()}"
						aria-label={verdictLabel(rev.verdict)}
					>
						{#if rev.verdict === 'ship'}<CircleCheck class="size-3.5" />
						{:else if rev.verdict === 'fix'}<TriangleAlert class="size-3.5" />
						{:else if rev.verdict === 'start_over'}<CircleX class="size-3.5" />
						{:else}<Eye class="size-3.5" />{/if}
					</span>
				{/if}
				{#if r.pr}
					<span class="tnum flex shrink-0 items-center gap-0.5 text-[11px] text-muted-foreground group-hover/row:invisible" title="Pull request #{r.pr.number}: {r.pr.state}">
						<PrIcon state={r.pr.state} />{r.pr.number}
					</span>
				{/if}
				{#if waiting}
					<span class="size-2 shrink-0 rounded-full {reasonTone(waiting.reason)} ring-2 ring-sidebar group-hover/row:invisible" role="img" aria-label="Waiting on you: {waiting.label}" title={waiting.label}></span>
				{:else if need}
					<span class="tnum shrink-0 text-[11px] text-faint group-hover:text-muted-foreground group-hover/row:invisible" title="Waiting since {new Date(need.since).toLocaleString()}">{ago(need.since, fleet.now)}</span>
				{:else if unread}
					<span class="size-1.5 shrink-0 rounded-full bg-foreground group-hover/row:invisible" aria-label="New"></span>
				{:else if !detail && !asleep}
					<span class="tnum shrink-0 text-[11px] text-faint group-hover:text-muted-foreground group-hover/row:invisible">{ago(r.last_activity_at, fleet.now)}</span>
				{/if}
			</span>
			<span class="flex min-w-0 items-center gap-1.5 text-[11.5px] text-muted-foreground">
				{#if r.forked_from}<span class="shrink-0" title="Forked from another thread" aria-label="Forked"><GitFork class="size-3 text-faint" /></span>{/if}
				{#if r.isolation === 'checkout'}<span class="shrink-0" title="In the repo's own checkout, not a worktree"><FolderGit2 class="size-3 text-faint" /></span>{/if}
				<span class="tnum min-w-0 flex-1 truncate">
					{#if need}
						<span class="font-medium {reasonInk(need.reason)}">{shortLabel(need)}</span>
					{:else if asking}
						<span class="font-medium text-queue-ink">Waiting on you{#if r.pending_approvals! > 1}&nbsp;· {r.pending_approvals} tool calls{/if}</span>
					{:else if inReview}
						<span class="font-medium text-run-ink" title={rev?.agent ? `In review by ${agentName(rev.agent)}` : 'In review'}>In review{#if rev?.agent}&nbsp;· {agentName(rev.agent)}{/if}</span>
					{:else if detail}
						{#if r.thread_status === 'running'}
							<span class="flex min-w-0 gap-1" title={r.latest_worker_id ? `On ${fleet.workerName(r.latest_worker_id)}` : undefined}><span class="truncate">{#if other}{@render repoTag(r.repo, true)}{:else}{r.latest_worker_id ? fleet.workerName(r.latest_worker_id) : 'Starting'}{/if}</span><span class="shrink-0">· {duration(r.started_at, null, fleet.now) || 'starting'}</span></span>
						{:else if r.start_at && later(r)}
							Scheduled · {startTime(r.start_at, fleet.now)}{#if other}&nbsp;· {@render repoTag(r.repo)}{/if}
						{:else if r.blocked?.reason === 'busy'}
							<span title={busyText(r.blocked)}>{#if other}{@render repoTag(r.repo)}&nbsp;·&nbsp;{/if}Waiting for a free slot on {r.blocked.machine}</span>
						{:else if r.blocked}
							<span class="text-err-ink" title="Suspended{r.blocked.by ? ` by ${r.blocked.by}` : ''}{r.blocked.why ? `: ${r.blocked.why}` : ''}">{agentName(r.blocked.agent)} suspended on {r.blocked.machine}</span>{#if other}&nbsp;· {@render repoTag(r.repo)}{/if}
						{:else}
							<span title="Waiting for a machine">{#if other}{@render repoTag(r.repo)}&nbsp;·&nbsp;{/if}Waiting for a machine</span>
						{/if}
					{:else if asleep}
						<AlarmClock class="mr-1 inline size-3 align-[-2px]" />Back {wakeLabel(r.snoozed_until!, fleet.now)}{#if other}&nbsp;· {@render repoTag(r.repo)}{/if}
					{:else}
						{#if other}{@render repoTag(r.repo)}{/if}{#if other && fleet.workers.length > 1}&nbsp;·&nbsp;{/if}{#if fleet.workers.length > 1}{fleet.workerName(r.latest_worker_id)}{/if}
					{/if}
				</span>
				{#if need}
					<!-- The project's short name in either view, so the reason keeps its room. -->
					<span class="max-w-[55%] shrink-0 truncate" title={need.repo}>{@render repoTag(r.repo, true)}</span>
				{:else}
				<span class="flex max-w-[55%] shrink-0 items-center gap-1 text-faint" title="{agentModel(r.latest_agent, r.latest_model)}{r.latest_effort ? ` · ${r.latest_effort}` : ''}">
					{#if !asking}<span class="truncate text-[11px]">{r.latest_model ? modelName(r.latest_model, r.latest_agent) : 'default'}{#if r.latest_effort}&nbsp;· {r.latest_effort}{/if}</span>{/if}
					<AgentIcon agent={r.latest_agent} class="size-3 {r.latest_agent === 'claude' ? 'opacity-80' : ''}" />
				</span>
				{/if}
			</span>
		</span>
	</a>
	<DropdownMenu.Root>
		<DropdownMenu.Trigger
			class="absolute top-[5px] right-1.5 grid size-[22px] place-items-center rounded text-muted-foreground opacity-0 transition-opacity group-hover/row:opacity-100 hover:bg-sidebar-accent hover:text-foreground focus-visible:opacity-100 data-[state=open]:bg-sidebar-accent data-[state=open]:opacity-100 pointer-coarse:opacity-100"
			aria-label="Actions for {topic(r).slice(0, 60)}"
		>
			<Ellipsis class="size-3.5" />
		</DropdownMenu.Trigger>
		<DropdownMenu.Content align="start" side="right" class="w-52">
			{#if need && !held(need) && inbox.byId.has(r.id)}
				<DropdownMenu.Item onclick={() => void inbox.dismiss(r.id)}><Check class="size-3.5" />Clear from Needs you</DropdownMenu.Item>
				<DropdownMenu.Separator />
			{/if}
			<DropdownMenu.Item onclick={() => { fleet.forkThread = r.id; void goto('#/runs/' + r.id); }}>
				<GitFork class="size-3.5" /><span class="flex flex-col"><span>{fleet.othersRun(r) ? 'Continue on my machine…' : 'Fork…'}</span><span class="text-xs text-muted-foreground">New thread from its latest message, any agent, model or machine{fleet.othersRun(r) ? ' of yours' : ''}</span></span>
			</DropdownMenu.Item>
			{#if !fleet.othersRun(r) || fleet.isOwner}
				<DropdownMenu.Item onclick={() => (fleet.renamingThread = { id: r.id, title: topic(r) })}><Pencil class="size-3.5" />Rename…</DropdownMenu.Item>
			{/if}
			{#if !fleet.othersRun(r) && writesTitles(r)}
				<DropdownMenu.Item class={fleet.retitling[r.id] ? 'text-muted-foreground' : ''} onclick={() => void fleet.regenerateTitle(r.id)}>
					<RefreshCw class="size-3.5 {fleet.retitling[r.id] ? 'animate-spin' : ''}" />{fleet.retitling[r.id] ? 'Regenerating…' : 'Regenerate title'}
				</DropdownMenu.Item>
			{/if}
			{#if r.pinned_at}
				<DropdownMenu.Item onclick={() => fleet.setPinned(r, false)}><PinOff class="size-3.5" />Unpin</DropdownMenu.Item>
			{:else}
				<DropdownMenu.Item onclick={() => fleet.setPinned(r, true)}><Pin class="size-3.5" />Pin to top</DropdownMenu.Item>
			{/if}
			{#if r.archived_at}
				<DropdownMenu.Item onclick={() => fleet.setArchived(r, false)}><ArchiveRestore class="size-3.5" />Unarchive</DropdownMenu.Item>
			{:else}
				{#if isSnoozed(r, fleet.now)}
					<DropdownMenu.Item onclick={() => fleet.setSnoozed(r, null)}><AlarmClock class="size-3.5" />Unsnooze</DropdownMenu.Item>
				{/if}
				<DropdownMenu.Sub>
					<DropdownMenu.SubTrigger><AlarmClock class="size-3.5" />{isSnoozed(r, fleet.now) ? 'Snooze until…' : 'Snooze'}</DropdownMenu.SubTrigger>
					<DropdownMenu.SubContent class="min-w-56">
						{#each prefs.snoozePresets as p, i (i)}
							<DropdownMenu.Item onclick={() => fleet.setSnoozed(r, presetTime(p, Date.now()))}>
								<span class="flex-1 whitespace-nowrap">{p.label}</span><span class="tnum ml-4 text-xs whitespace-nowrap text-muted-foreground">{wakeLabel(presetTime(p, fleet.now), fleet.now)}</span>
							</DropdownMenu.Item>
						{/each}
						<DropdownMenu.Separator />
						<DropdownMenu.Item onclick={() => pick(r)}>Pick a date and time…</DropdownMenu.Item>
						<DropdownMenu.Item onclick={() => void goto('#/settings')}><span class="text-muted-foreground">Edit these choices…</span></DropdownMenu.Item>
					</DropdownMenu.SubContent>
				</DropdownMenu.Sub>
				<DropdownMenu.Item onclick={() => fleet.setArchived(r, true)}><Archive class="size-3.5" />Archive</DropdownMenu.Item>
			{/if}
		</DropdownMenu.Content>
	</DropdownMenu.Root>
	</div>
{/snippet}

{#snippet repoTag(repo: string, short = byProject)}<span class="inline-flex items-baseline gap-1"><ProjectIcon {repo} size={11} class="self-center" />{short ? projectName(repo) : repoLabel(repo)}</span>{/snippet}

{#snippet project(g: { repo: string; runs: RunSummary[]; all: RunSummary[]; latest: string })}
	{@const open = !projects.folded.has(g.repo)}
	{@const asking = g.all.filter((r) => r.pending_approvals && live(r)).length}
	{@const busy = g.all.filter((r) => r.thread_status === 'running' && !r.pending_approvals).length}
	{@const fresh = g.runs.some((r) => r.id !== activeId && seen.unread(r))}
	{@const all = projects.showAll.has(g.repo)}
	{@const shown = open && all ? g.runs : g.runs.filter((r, i) => (open && i < SHOWN) || r.id === activeId)}
	<div class="group/proj relative mt-1.5">
		<button
			type="button"
			aria-expanded={open}
			title={g.repo}
			class="flex w-full items-center gap-2 rounded-md py-[5px] pr-9 pl-1.5 text-left transition-colors hover:bg-sidebar-accent/60"
			onclick={() => projects.toggleFolded(g.repo)}
		>
			<ChevronRight class="size-3 shrink-0 text-faint transition-transform {open ? 'rotate-90' : ''}" />
			<ProjectIcon repo={g.repo} size={18} />
			<span class="min-w-0 flex-1 truncate text-[13px] font-semibold text-foreground">{projectName(g.repo)}</span>
			<span class="flex shrink-0 items-center gap-1 group-hover/proj:invisible pointer-coarse:hidden">
				{#if asking}<span class="tnum grid h-4 min-w-4 place-items-center rounded-full bg-queue-soft px-1 text-[10.5px] font-semibold text-queue-ink" title="{asking} waiting on you">{asking}</span>{/if}
				{#if busy}<span class="tnum grid h-4 min-w-4 place-items-center rounded-full bg-run-soft px-1 text-[10.5px] font-semibold text-run-ink" title="{busy} running">{busy}</span>{/if}
				{#if !open && !asking && !busy}
					{#if fresh}<span class="size-1.5 rounded-full bg-foreground" aria-label="New"></span>
					{:else}<span class="tnum text-[11px] text-faint">{ago(g.latest, fleet.now)}</span>{/if}
				{/if}
			</span>
		</button>
		<DropdownMenu.Root>
			<DropdownMenu.Trigger
				class="absolute top-1/2 right-1.5 grid size-[22px] -translate-y-1/2 place-items-center rounded text-muted-foreground opacity-0 transition-opacity group-hover/proj:opacity-100 hover:bg-sidebar-accent hover:text-foreground focus-visible:opacity-100 data-[state=open]:bg-sidebar-accent data-[state=open]:opacity-100 pointer-coarse:opacity-100"
				aria-label="Actions for {projectName(g.repo)}"
			>
				<Ellipsis class="size-3.5" />
			</DropdownMenu.Trigger>
			<DropdownMenu.Content align="start" side="right" class="w-56">
				<DropdownMenu.Item onclick={() => (projects.picking = g.repo)}><Smile class="size-3.5" />Set icon…</DropdownMenu.Item>
				{#if projects.reviewAvailable}
					<DropdownMenu.Item onclick={() => (projects.reviewEditing = g.repo)}><Eye class="size-3.5" />Review settings…</DropdownMenu.Item>
				{/if}
				<DropdownMenu.Item disabled={!myRepos.has(g.repo)} onclick={() => newTaskIn(g.repo)}>
					<SquarePen class="size-3.5" /><span class="flex flex-col"><span>New task in {projectName(g.repo)}</span>{#if !myRepos.has(g.repo)}<span class="text-xs text-muted-foreground">None of your machines online has it</span>{/if}</span>
				</DropdownMenu.Item>
				<DropdownMenu.Item disabled={!myRepos.has(g.repo)} onclick={() => (fleet.agentFilesRepo = g.repo)}>
					<Sparkles class="size-3.5" /><span class="flex flex-col"><span>Add agent files…</span>{#if !myRepos.has(g.repo)}<span class="text-xs text-muted-foreground">None of your machines online has it</span>{/if}</span>
				</DropdownMenu.Item>
				<DropdownMenu.Separator />
				<DropdownMenu.Item onclick={() => projects.toggleFolded(g.repo)}>
					{#if open}<ChevronsDownUp class="size-3.5" />Fold{:else}<ChevronsUpDown class="size-3.5" />Unfold{/if}
				</DropdownMenu.Item>
				<DropdownMenu.Item onclick={() => projects.hide(g.repo)}><EyeOff class="size-3.5" />Hide from the list</DropdownMenu.Item>
				<DropdownMenu.Separator />
				<DropdownMenu.Label class="truncate text-xs font-normal text-muted-foreground">{g.repo}</DropdownMenu.Label>
			</DropdownMenu.Content>
		</DropdownMenu.Root>
	</div>
	<!-- Folded, a group still shows the task you have open. -->
	{#if open || shown.length}
		<div class="ml-[13px] border-l border-sidebar-border pl-1.5">
			{#each shown as r (r.id)}{@render row(r, live(r), false, true)}{/each}
			{#if open && !g.runs.length}
				<p class="px-2.5 py-1 text-[11.5px] text-faint">{g.all.length === 1 ? 'Its task is' : 'Its tasks are'} listed above</p>
			{/if}
			{#if open && g.runs.length > SHOWN}
				<button type="button" class="px-2.5 py-1 text-[11.5px] text-faint hover:text-muted-foreground" onclick={() => projects.toggleShowAll(g.repo)}>
					{all ? 'Show fewer' : `Show ${g.runs.length - shown.length} more`}
				</button>
			{/if}
		</div>
	{/if}
{/snippet}

<!-- What waits on you, above everything else. -->
{#snippet needsYou()}
	<section aria-label="Needs you">
		<div class="mt-2 flex h-6 items-center gap-1.5 pr-1 pl-2.5">
			<h3 class="text-[11px] font-medium {needCount ? 'text-foreground' : 'text-faint'}">Needs you</h3>
			{#if needCount}
				<span class="tnum grid h-4 min-w-4 place-items-center rounded-full bg-queue-soft px-1 text-[10.5px] font-semibold text-queue-ink">{needCount > 99 ? '99+' : needCount}</span>
			{:else}
				<span class="text-[11px] text-faint">Nothing right now</span>
			{/if}
			<DropdownMenu.Root>
				<DropdownMenu.Trigger
					class="ml-auto grid size-6 place-items-center rounded text-muted-foreground transition-colors hover:bg-sidebar-accent hover:text-foreground data-[state=open]:bg-sidebar-accent data-[state=open]:text-foreground"
					aria-label="Needs you: notifications and clearing"
				>
					<Ellipsis class="size-3.5" />
				</DropdownMenu.Trigger>
				<DropdownMenu.Content align="end" class="w-72">
					<DropdownMenu.Item disabled={!fleet.updateNotice && inbox.items.every(held)} onclick={clearNeeds}><Check class="size-3.5" />Clear all</DropdownMenu.Item>
					<DropdownMenu.Separator />
					<NotifyItem />
				</DropdownMenu.Content>
			</DropdownMenu.Root>
		</div>
		{#each shownNeeds as i (i.id)}
			{@const r = byId.get(i.id)}
			{#if r}
				{@render row(r, false, false, false, i)}
			{:else}
				<!-- About a machine, or a task too old for the list. -->
				{@render plainNeed(i.kind === 'machine' ? '#/machines' : i.kind === 'budget' ? '#/benchmarks/' + i.id : '#/runs/' + i.id, i.title, shortLabel(i), reasonTone(i.reason), reasonInk(i.reason), needDetail(i), () => inbox.open(i.id))}
			{/if}
			{#if i.reason === 'signed_out' && i.sign_in?.worker_id && canSignIn(i.sign_in.worker_id, i.sign_in.agent)}
				<button type="button" class="mb-1 ml-7 rounded-md border px-2 py-1 text-left text-[12px] font-medium text-foreground hover:bg-sidebar-accent" title="On {i.sign_in.machine ?? i.sign_in.worker_id}" onclick={() => signIn(i)}>
					Sign in to {agentName(i.sign_in.agent)}
				</button>
			{/if}
		{/each}
		{#if needs.length > NEEDS_SHOWN}
			<button type="button" class="px-2.5 py-1 text-[11.5px] text-faint hover:text-muted-foreground" aria-expanded={allNeeds} onclick={() => (allNeeds = !allNeeds)}>
				{allNeeds ? 'Show fewer' : `Show ${needs.length - shownNeeds.length} more`}
			</button>
		{/if}
		{#if fleet.updateNotice}
			{@render plainNeed('#/machines', fleet.updateLabel, 'Open Machines to update', 'bg-queue', '', '', openMachines)}
		{/if}
	</section>
{/snippet}

{#snippet plainNeed(href: string, title: string, label: string, tone: string, ink: string, hint: string, onclick: () => void)}
	<a {href} {onclick} title={hint || title} class="flex items-start gap-2.5 rounded-md px-2.5 py-[7px] text-[13px] leading-[18px] text-foreground transition-colors hover:bg-sidebar-accent/60">
		<span class="grid h-[18px] w-2 shrink-0 place-items-center"><span aria-hidden="true" class="inline-block size-1.5 rounded-full {tone}"></span></span>
		<span class="flex min-w-0 flex-1 flex-col">
			<span class="truncate font-medium">{title}</span>
			<span class="truncate text-[11.5px] {ink || 'text-muted-foreground'}">{label}</span>
		</span>
	</a>
{/snippet}

{#snippet heading(label: string, count?: number)}
	<h3 class="flex items-center gap-1.5 px-2.5 pt-4 pb-1 text-[11px] font-medium text-faint">
		{label}{#if count}<span class="tnum rounded-full bg-run-soft px-1.5 text-[10.5px] leading-4 text-run-ink">{count}</span>{/if}
	</h3>
{/snippet}

<div
	bind:this={scroller}
	class="min-h-0 flex-1 overflow-y-auto overscroll-contain px-2 pb-3 [mask-image:linear-gradient(to_bottom,transparent,black_10px,black_calc(100%-24px),transparent)] [scrollbar-width:thin]"
>
	{#if !fleet.loaded}
		<div class="flex flex-col gap-1 px-2.5 pt-4" aria-hidden="true">
			{#each [72, 88, 60, 80, 66, 84] as w}
				<div class="flex h-8 items-center gap-2.5">
					<span class="size-1.5 rounded-full bg-muted"></span>
					<span class="h-3 animate-pulse rounded bg-muted" style="width: {w}%"></span>
				</div>
			{/each}
		</div>
	{:else if q}
		{@render heading(matches.length ? `${matches.length} match${matches.length === 1 ? '' : 'es'}` : 'No matches')}
		{#each matches as r (r.id)}{@render row(r, false)}{/each}
		{#if !matches.length}
			<p class="px-2.5 py-2 text-xs text-muted-foreground">Nothing in the latest {plural(fleet.runs.length, 'task')} mentions “{query.trim()}”.</p>
		{/if}
	{:else}
		{#if inbox.loaded && (fleet.runs.length || needCount)}{@render needsYou()}{/if}
		<div class="mt-3 flex items-center gap-1 pr-1 pl-2.5">
			<h3 class="text-[11px] font-medium text-faint">Tasks</h3>
			<DropdownMenu.Root>
				<DropdownMenu.Trigger
					class="ml-auto flex h-6 min-w-0 items-center gap-1.5 rounded px-1.5 text-[11.5px] font-medium text-muted-foreground transition-colors hover:bg-sidebar-accent hover:text-foreground data-[state=open]:bg-sidebar-accent data-[state=open]:text-foreground"
					aria-label="Change the list view: {viewLabel}"
				>
					<ListFilter class="size-3 shrink-0" /><span class="truncate">{viewLabel}</span>
				</DropdownMenu.Trigger>
				<DropdownMenu.Content align="end" class="w-52">
					{#if filtering}
						<DropdownMenu.Label class="text-xs font-normal text-muted-foreground">Show</DropdownMenu.Label>
						<DropdownMenu.RadioGroup value={scope} onValueChange={(v) => setScope(v as 'mine' | 'team')}>
							<DropdownMenu.RadioItem value="mine">Mine</DropdownMenu.RadioItem>
							<DropdownMenu.RadioItem value="team">
								<span class="flex-1">Team</span>{#if theirs}<span class="tnum ml-2 text-xs text-muted-foreground">{theirs} more</span>{/if}
							</DropdownMenu.RadioItem>
						</DropdownMenu.RadioGroup>
						<DropdownMenu.Separator />
					{/if}
					<DropdownMenu.Label class="text-xs font-normal text-muted-foreground">Group by</DropdownMenu.Label>
					<DropdownMenu.RadioGroup value={projects.view} onValueChange={(v) => projects.setView(v as 'time' | 'project')}>
						<DropdownMenu.RadioItem value="time">Time</DropdownMenu.RadioItem>
						<DropdownMenu.RadioItem value="project">Project</DropdownMenu.RadioItem>
					</DropdownMenu.RadioGroup>
				</DropdownMenu.Content>
			</DropdownMenu.Root>
		</div>
	{/if}
	{#if fleet.loaded && !q && !awake.length}
		<div class="mx-1 mt-4 rounded-lg border border-dashed border-sidebar-border px-3 py-4 text-xs leading-relaxed text-muted-foreground">
			{#if filtering && scope === 'mine' && fleet.runs.length}
				You haven't started a task here yet. Choose Team in the view menu above to see what everyone else is running.
			{:else}
				No tasks yet. Each one you start shows up here, so you can jump between them.
			{/if}
		</div>
	{:else if fleet.loaded && !q}
		{#if pinned.length}
			{@render heading('Pinned')}
			{#each pinned as r (r.id)}{@render row(r, live(r))}{/each}
		{/if}
		{#if running.length}
			{@render heading('Running', running.length)}
			{#each running as r (r.id)}{@render row(r, true)}{/each}
		{/if}
		{#if byProject}
			{#if (pinned.length || running.length) && shownGroups.length}{@render heading('Projects')}{:else}<div class="h-1.5"></div>{/if}
			{#each shownGroups as g (g.repo)}{@render project(g)}{/each}
			<button type="button" class="mt-1 flex items-center gap-1.5 px-2.5 py-1 text-[11.5px] text-faint hover:text-muted-foreground" onclick={() => (fleet.newProjectOpen = true)}>
				<Plus class="size-3" />New project
			</button>
			{#if hiddenCount}
				<button type="button" class="mt-2 px-2.5 py-1 text-[11.5px] text-faint hover:text-muted-foreground" onclick={() => projects.unhideAll()}>
					Show {hiddenCount} hidden project{hiddenCount === 1 ? '' : 's'}
				</button>
			{/if}
		{:else}
			{#if upcoming.length}
				{@render heading('Scheduled')}
				{#each upcoming as r (r.id)}{@render row(r, true)}{/each}
			{/if}
			{#each groups as g (g.label)}
				{@render heading(g.label)}
				{#each g.runs as r (r.id)}{@render row(r, false)}{/each}
			{/each}
		{/if}
		{#if fleet.runs.length >= 100}
			<p class="px-2.5 pt-4 text-[11px] text-faint">Showing the latest {plural(fleet.runs.length, 'task')}{filtering ? ' in the team' : ''}.</p>
		{/if}
	{/if}
	{#if fleet.loaded && !q && snoozed.length}
		<button
			type="button"
			aria-expanded={showSnoozed}
			onclick={() => (showSnoozed = !showSnoozed)}
			class="mt-3 flex w-full items-center gap-1 rounded-md px-2.5 py-1 text-[11px] font-medium text-faint hover:text-muted-foreground"
		>
			<ChevronRight class="size-3 transition-transform {showSnoozed ? 'rotate-90' : ''}" />Snoozed
			<span class="tnum font-normal">{snoozed.length}</span>
		</button>
		{#if showSnoozed}
			{#each snoozed as r (r.id)}{@render row(r, false, true)}{/each}
			<p class="px-2.5 pt-1 text-[11px] leading-relaxed text-faint">Each comes back at its time, or sooner if it finishes, fails or asks you something.</p>
		{/if}
	{/if}
	{#if fleet.loaded && !q}
		<button
			type="button"
			aria-expanded={showArchived}
			onclick={toggleArchived}
			class="mt-3 flex w-full items-center gap-1 rounded-md px-2.5 py-1 text-[11px] font-medium text-faint hover:text-muted-foreground"
		>
			<ChevronRight class="size-3 transition-transform {showArchived ? 'rotate-90' : ''}" />Archived
			{#if fleet.archived?.length}<span class="tnum font-normal">{fleet.archived.length}</span>{/if}
		</button>
		{#if showArchived}
			{#if !fleet.archived}
				<p class="px-2.5 py-1 text-xs text-muted-foreground">Loading…</p>
			{:else if !fleet.archived.length}
				<p class="px-2.5 py-1 text-xs text-muted-foreground">Nothing archived. Archive a task from its ⋯ menu to tidy this list.</p>
			{:else}
				{#each fleet.archived as r (r.id)}{@render row(r, false)}{/each}
			{/if}
		{/if}
	{/if}
</div>

<ProjectIconPicker />
<ReviewSettings />

<Dialog.Root open={!!picking} onOpenChange={(o) => { if (!o) picking = null; }}>
	<Dialog.Content class="sm:max-w-[24rem]">
		<Dialog.Header>
			<Dialog.Title>Snooze until…</Dialog.Title>
			<Dialog.Description class="truncate">{picking && topic(picking)}</Dialog.Description>
		</Dialog.Header>
		<form class="flex flex-col gap-3" onsubmit={snoozePicked}>
			<input
				type="datetime-local"
				bind:value={pickAt}
				min={localInput(new Date(fleet.now))}
				aria-label="Snooze until"
				class="h-9 w-full rounded-lg border border-input bg-card px-3 text-[14px] outline-none focus:shadow-[0_0_0_4px_color-mix(in_oklab,var(--ring)_8%,transparent)]"
			/>
			<p class="text-[12px] text-muted-foreground">
				{#if pickOk}It comes back {wakeLabel(pickedTime!, fleet.now)}, or sooner if it finishes, fails or asks you something.{:else}Pick a time ahead.{/if}
			</p>
			<Button type="submit" class="h-9 rounded-full" disabled={!pickOk}>Snooze</Button>
		</form>
	</Dialog.Content>
</Dialog.Root>
