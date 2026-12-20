<script lang="ts">
	import { Button } from '#lib/components/ui/button';
	import * as Tooltip from '#lib/components/ui/tooltip';
	import CircleCheck from '@lucide/svelte/icons/circle-check';
	import TriangleAlert from '@lucide/svelte/icons/triangle-alert';
	import RefreshCw from '@lucide/svelte/icons/refresh-cw';
	import { toast } from 'svelte-sonner';
	import { api } from '../api';
	import { fleet } from '../state.svelte';
	import { fileSize, parseBuild, pct, rel, repoKey, uptime, plural } from '../format';
	import Gauge from './Gauge.svelte';
	import { telemetry } from '../telemetry.svelte';
	import { duration } from '../format';
	import { topic } from '../topic';
	import StatusDot from './StatusDot.svelte';
	import Avatar from './Avatar.svelte';
	import CleanupDialog from './CleanupDialog.svelte';
	import KeyRound from '@lucide/svelte/icons/key-round';
	import { canKeepSignedIn, claudeTokenOf, isSignedOut, longDate, signInDialog, tokenEnds } from '../signin.svelte';
	import type { Worker } from '../types';

	let { w, hot = false, onhover }: { w: Worker; hot?: boolean; onhover?: (id: string | null) => void } = $props();
	const c = $derived(w.capabilities);
	const yours = $derived(w.mine !== false);
	/** Its owner, or an org owner (to clean up after someone who left), may remove it. */
	const canRemove = $derived(yours || fleet.isOwner);
	const canUpdate = $derived(fleet.canUpdate(w));
	const sys = $derived(c.system);
	const slots = $derived(c.slots);
	const build = $derived(parseBuild(c.version));
	// Count projects, not folders: several clones of one project count once.
	const keys = $derived(new Set((c.repos ?? []).map(repoKey)));
	const repos = $derived(keys.size);
	const chosen = $derived(fleet.added ? [...keys].filter((k) => fleet.added!.has(k)).length : 0);
	let requesting = $state(false);
	const AGENT_NAMES = { claude: 'Claude Code', codex: 'Codex', opencode: 'opencode', antigravity: 'Antigravity' } as const;
	// Agents this machine takes no tasks for until their usage limit resets.
	const limits = $derived(
		Object.entries(w.limited_until ?? {})
			.filter(([, until]) => until && Date.parse(until) > fleet.now)
			.map(([agent, until]) => ({ name: AGENT_NAMES[agent as keyof typeof AGENT_NAMES] ?? agent, until: clock(until!) }))
	);
	// Name the agent unless it is the only one here.
	const several = $derived([c.agents.claude, c.agents.codex, c.agents.opencode, c.agents.antigravity].filter(Boolean).length > 1);
	function clock(iso: string) {
		const d = new Date(iso);
		const time = d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
		return d.toDateString() === new Date(fleet.now).toDateString() ? time : `${d.toLocaleDateString([], { weekday: 'short' })} ${time}`;
	}
	const tasks = $derived(fleet.runs.filter((r) => r.thread_status === 'running' && r.worker_id === w.id));
	const history = $derived(telemetry.cpu[w.id] ?? []);
	// Sparkline over the readings collected while the page is open (one per heartbeat).
	const spark = $derived.by(() => {
		const h = history.length === 1 ? [history[0], history[0]] : history;
		if (!h.length) return null;
		const pts = h.map((v, i) => [(i / (h.length - 1)) * 120, 50 - (Math.min(v, 100) / 100) * 48]);
		const line = pts.map((p, i) => (i ? 'L' : 'M') + p[0].toFixed(1) + ' ' + p[1].toFixed(1)).join('');
		return { line, area: line + 'L120 52L0 52Z', end: pts[pts.length - 1] };
	});

	async function update() {
		requesting = true;
		try {
			await api(`/v1/workers/${encodeURIComponent(w.id)}/update`, { method: 'POST' });
			toast.success(`${w.display_name} will update`, { description: 'It pulls, rebuilds and restarts as soon as it has no running tasks.' });
			await fleet.refresh();
		} catch (e) {
			toast.error('Could not request the update', { description: (e as Error).message });
		}
		requesting = false;
	}

	// Claude Code's one-year sign-in: whose it is and until when, and changing it, for whoever may.
	const token = $derived(claudeTokenOf(w));
	const tokenEnd = $derived(tokenEnds(token?.saved_at));
	const canKeep = $derived(w.online && canKeepSignedIn(w.id));
	const claudeOut = $derived(isSignedOut(w, 'claude'));
	function claudeSignIn(mode: 'long_lived' | 'sign_out') {
		signInDialog.open({ worker_id: w.id, machine: w.display_name, agent: 'claude', mode });
	}

	const cleanup = $derived(w.worktree_cleanup);
	const canClean = $derived(canUpdate && w.online && !!c.can_clean_worktrees);
	const cleanupNote = $derived.by(() => {
		if (!cleanup) return 'Worktrees of finished tasks stay on this machine until cleaned up';
		const changed = cleanup.kept_in_use + cleanup.kept_changes + cleanup.kept_unmerged + cleanup.failed;
		return `Cleaned up ${rel(cleanup.at, fleet.now)}: removed ${cleanup.removed}, freed ${fileSize(cleanup.freed_bytes)}${changed ? `, kept ${changed} that changed` : ''}`;
	});
	let cleanupOpen = $state(false);
	let cleanupView = $state<'preview' | 'removed'>('preview');
	function showCleanup(view: 'preview' | 'removed') {
		cleanupView = view;
		cleanupOpen = true;
	}

	/** Forget an offline machine (frees a slot on the plan). It comes back if it connects again with a valid token. */
	async function remove() {
		if (!confirm(`Remove ${w.display_name}? It reappears if it connects again; revoke its token to keep it out.`)) return;
		try {
			await api(`/v1/workers/${encodeURIComponent(w.id)}`, { method: 'DELETE' });
			toast(`Removed ${w.display_name}`);
			await fleet.refresh();
		} catch (e) {
			toast.error('Could not remove the machine', { description: (e as Error).message });
		}
	}
</script>

<article
	id="machine-{w.id}"
	class="flex flex-col gap-5 rounded-xl border bg-card p-5 transition-[border-color,box-shadow] duration-200 {w.online ? '' : 'opacity-70'} {hot ? 'border-run/50 shadow-[0_0_0_4px_color-mix(in_oklab,var(--run)_10%,transparent)]' : ''}"
	onmouseenter={() => onhover?.(w.id)}
	onmouseleave={() => onhover?.(null)}
>
	<header class="flex items-start justify-between gap-3">
		<div class="min-w-0">
			<h2 class="flex min-w-0 items-center gap-2 text-[15px] font-semibold tracking-tight">
				<span class="truncate">{w.display_name}</span>
				{#if fleet.multi && w.owner}
					{#if yours}
						<span class="shrink-0 rounded-full bg-ok-soft px-1.5 py-px text-[11px] font-medium text-ok-ink">Yours</span>
					{:else}
						<span class="inline-flex shrink-0 items-center gap-1 rounded-full bg-muted py-px pr-1.5 pl-0.5 text-[11px] font-normal text-muted-foreground" title="Runs only @{w.owner.login}'s tasks">
							<Avatar login={w.owner.login} size={14} class="ring-0" />@{w.owner.login}
						</span>
					{/if}
				{/if}
			</h2>
			<p class="mt-0.5 truncate text-xs text-muted-foreground">
				{c.os}{#if w.display_name !== c.hostname && c.hostname}, {c.hostname}{/if}{#if sys}, up {uptime(sys.uptime_secs)}{/if}
			</p>
		</div>
		<span class="flex shrink-0 items-center gap-1.5 text-xs {w.online ? 'text-ok-ink' : 'text-muted-foreground'}">
			<StatusDot status={w.online ? 'online' : 'offline'} />{w.online ? 'Online' : `Last seen ${rel(w.last_heartbeat_at, fleet.now)}`}
		</span>
	</header>

	{#if sys}
		<div class="grid grid-cols-[auto_1fr] items-end gap-4">
			<div>
				<div class="tnum text-[30px] leading-none font-medium tracking-tight">{Math.round(sys.cpu_percent)}%</div>
				<div class="mt-1 text-xs text-muted-foreground">CPU, {sys.cpu_cores} cores</div>
			</div>
			<svg class="h-[52px] w-full" viewBox="0 0 120 52" preserveAspectRatio="none" role="img" aria-label="CPU while this page has been open">
				<defs><linearGradient id="spark-{w.id}" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="var(--run)" stop-opacity="0.25" /><stop offset="1" stop-color="var(--run)" stop-opacity="0" /></linearGradient></defs>
				<line x1="0" y1="26" x2="120" y2="26" stroke="var(--border)" stroke-dasharray="2 3" vector-effect="non-scaling-stroke" />
				{#if spark}
					<path d={spark.area} fill="url(#spark-{w.id})" />
					<path d={spark.line} fill="none" stroke="var(--run)" stroke-width="1.6" stroke-linejoin="round" vector-effect="non-scaling-stroke" />
				{/if}
			</svg>
		</div>
		<div class="grid grid-cols-1 gap-x-5 gap-y-3.5 sm:grid-cols-2">
			<Gauge label="Memory" value="{(sys.mem_used_mb / 1024).toFixed(1)} / {Math.round(sys.mem_total_mb / 1024)} GB" percent={pct(sys.mem_used_mb, sys.mem_total_mb)} />
			<Gauge label="Disk" value="{Math.round(sys.disk_free_gb).toLocaleString()} GB free" percent={pct(sys.disk_total_gb - sys.disk_free_gb, sys.disk_total_gb)} />
		</div>
		{#if slots}
			<div class="flex flex-col gap-2">
				<div class="flex justify-between text-xs"><span class="text-muted-foreground">Tasks</span><span class="tnum text-foreground/80">{tasks.length} of {slots.parallel} running</span></div>
				<div class="grid gap-1.5" style="grid-template-columns: repeat({slots.parallel}, minmax(0, 1fr))">
					{#each Array(slots.parallel) as _, i}
						<div class="h-2 overflow-hidden rounded {i < tasks.length ? 'sf-slot-busy bg-run-soft' : 'bg-muted'}"></div>
					{/each}
				</div>
				{#each tasks as t (t.id)}
					<a href="#/runs/{t.id}" class="flex min-w-0 items-center gap-2 text-[12.5px] hover:underline">
						<span class="size-1.5 shrink-0 rounded-full bg-run"></span>
						<span class="min-w-0 flex-1 truncate">{topic(t)}</span>
						<span class="tnum shrink-0 text-muted-foreground">{duration(t.started_at, null, fleet.now)}</span>
					</a>
				{/each}
			</div>
		{/if}
	{:else if w.online}
		<p class="rounded-lg bg-muted px-3 py-2.5 text-xs leading-relaxed text-muted-foreground">
			No live numbers yet: this machine runs an older Sidefleet. Update it and CPU, memory and disk appear here.
		</p>
	{/if}

	<div class="flex flex-wrap gap-1.5">
		{#if c.agents.claude}
			<Tooltip.Root>
				<Tooltip.Trigger class="inline-flex h-6 items-center gap-1.5 rounded-md border px-2 text-xs {c.agents.claude.signed_in ? '' : 'border-err/40 text-err-ink'}">
					{#if c.agents.claude.signed_in}<CircleCheck class="size-3.5 text-ok" />{:else}<TriangleAlert class="size-3.5" />{/if}
					Claude Code <span class="tnum text-muted-foreground">{c.agents.claude.version}</span>
				</Tooltip.Trigger>
				<Tooltip.Content>{token ? `Signed in for a year${token.by ? ` by @${token.by}` : ''}; tasks run with that account` : c.agents.claude.signed_in ? 'Signed in; tasks run with this account' : 'Not signed in: run `claude` on this machine once'}</Tooltip.Content>
			</Tooltip.Root>
		{/if}
		{#if c.agents.codex}
			{@const out = c.agents.codex.signed_in === false}
			<Tooltip.Root>
				<Tooltip.Trigger class="inline-flex h-6 items-center gap-1.5 rounded-md border px-2 text-xs {out ? 'border-err/40 text-err-ink' : ''}">
					{#if out}<TriangleAlert class="size-3.5" />{:else if c.agents.codex.signed_in}<CircleCheck class="size-3.5 text-ok" />{/if}
					Codex <span class="tnum text-muted-foreground">{c.agents.codex.version}</span>
				</Tooltip.Trigger>
				<Tooltip.Content>{out ? 'Not signed in: run `codex login` on this machine once' : c.agents.codex.signed_in ? `Signed in; ${plural(c.agents.codex.models?.length ?? 0, 'model')}` : 'Sign-in not checked (older Sidefleet)'}</Tooltip.Content>
			</Tooltip.Root>
		{/if}
		{#if c.agents.opencode}
			{@const none = !c.agents.opencode.models_total}
			<Tooltip.Root>
				<Tooltip.Trigger class="inline-flex h-6 items-center gap-1.5 rounded-md border px-2 text-xs {none ? 'border-err/40 text-err-ink' : ''}">
					{#if none}<TriangleAlert class="size-3.5" />{:else}<CircleCheck class="size-3.5 text-ok" />{/if}
					opencode <span class="tnum text-muted-foreground">{none ? c.agents.opencode.version : plural(c.agents.opencode.models_total ?? 0, 'model')}</span>
				</Tooltip.Trigger>
				<Tooltip.Content>{none ? 'No provider set up: run `opencode auth login` on this machine (e.g. OpenRouter)' : `Version ${c.agents.opencode.version}`}</Tooltip.Content>
			</Tooltip.Root>
		{/if}
		{#if c.agents.antigravity}
			{@const out = c.agents.antigravity.signed_in === false}
			<Tooltip.Root>
				<Tooltip.Trigger class="inline-flex h-6 items-center gap-1.5 rounded-md border px-2 text-xs {out ? 'border-err/40 text-err-ink' : ''}">
					{#if out}<TriangleAlert class="size-3.5" />{:else if c.agents.antigravity.signed_in}<CircleCheck class="size-3.5 text-ok" />{/if}
					Antigravity <span class="tnum text-muted-foreground">{c.agents.antigravity.version}</span>
				</Tooltip.Trigger>
				<Tooltip.Content>{out ? 'Not signed in: run `agy` on this machine once to sign in with Google' : c.agents.antigravity.signed_in ? `Signed in; ${plural(c.agents.antigravity.models.length, 'model')}` : `Version ${c.agents.antigravity.version}`}</Tooltip.Content>
			</Tooltip.Root>
		{/if}
		{#if c.agents.ollama}<span class="inline-flex h-6 items-center gap-1.5 rounded-md border px-2 text-xs">Ollama <span class="tnum text-muted-foreground">{plural(c.agents.ollama.models.length, 'model')}</span></span>{/if}
		{#if !c.agents.claude && !c.agents.codex && !c.agents.opencode && !c.agents.antigravity}<span class="inline-flex h-6 items-center rounded-md border border-dashed px-2 text-xs text-muted-foreground">No coding agent found</span>{/if}
		{#each limits as l (l.name)}
			<Tooltip.Root>
				<Tooltip.Trigger class="inline-flex h-6 items-center gap-1.5 rounded-md border border-queue/50 px-2 text-xs text-queue-ink">
					<TriangleAlert class="size-3.5" />{several ? `${l.name}: ` : ''}usage limit until <span class="tnum">{l.until}</span>
				</Tooltip.Trigger>
				<Tooltip.Content>This machine's {l.name} account hit its usage limit. Its {l.name} tasks go to other machines until then.</Tooltip.Content>
			</Tooltip.Root>
		{/each}
		<button type="button" onclick={() => (fleet.pickerOpen = true)} class="inline-flex h-6 items-center rounded-md px-2 text-xs text-muted-foreground hover:bg-accent hover:text-foreground">
			<span class="tnum">{plural(repos, 'repo')}{fleet.added?.size ? `, ${chosen} pinned` : ''}</span>
		</button>
	</div>

	{#if token && c.agents.claude}
		<div class="flex items-center justify-between gap-3 text-xs">
			<span class="flex min-w-0 items-start gap-1.5">
				<KeyRound class="mt-px size-3.5 shrink-0 text-muted-foreground" />
				{#if token.removable}
					<span class="flex min-w-0 flex-col">
						<span class="text-foreground/80">Claude Code signed in for a year</span>
						<span class="text-muted-foreground" title="A token from `claude setup-token` lasts a year from when it was made">{#if token.by}<span class="whitespace-nowrap">by @{token.by}</span>{/if}{#if token.by && tokenEnd}{' · '}{/if}{#if tokenEnd}<span class="whitespace-nowrap">until {longDate(tokenEnd)}</span>{/if}</span>
					</span>
				{:else}
					<span class="min-w-0 text-muted-foreground">Claude Code uses a token set outside Sidefleet (<code class="font-mono">CLAUDE_CODE_OAUTH_TOKEN</code>)</span>
				{/if}
			</span>
			{#if canKeep && token.removable}
				<Button size="sm" variant="outline" class="h-7 shrink-0 rounded-full" aria-label={`Remove Claude Code's one-year sign-in from ${w.display_name}`} onclick={() => claudeSignIn('sign_out')}>Remove</Button>
			{/if}
		</div>
	{:else if canKeep && !claudeOut}
		<button type="button" class="flex items-center gap-1.5 self-start text-xs text-muted-foreground hover:text-foreground" onclick={() => claudeSignIn('long_lived')}>
			<KeyRound class="size-3.5 shrink-0" />Keep Claude Code signed in for a year
		</button>
	{/if}

	{#if canClean || cleanup}
		<div class="flex items-center justify-between gap-3 text-xs">
			<span class="min-w-0 text-muted-foreground">
				{cleanupNote}
				{#if cleanup?.removed && canUpdate}<button type="button" class="underline underline-offset-2 hover:text-foreground" onclick={() => showCleanup('removed')}>View</button>{/if}
			</span>
			{#if w.worktree_cleanup_pending === 'remove'}
				<span class="flex shrink-0 items-center gap-1.5 text-run-ink"><RefreshCw class="size-3.5 animate-spin [animation-duration:2.5s]" />Cleaning up</span>
			{:else if canClean}
				<Button size="sm" variant="outline" class="h-7 shrink-0 rounded-full" onclick={() => showCleanup('preview')}>Clean up</Button>
			{/if}
		</div>
		<CleanupDialog {w} view={cleanupView} bind:open={cleanupOpen} />
	{/if}

	<footer class="mt-auto flex items-center justify-between gap-3 border-t pt-3.5 text-xs">
		<span class="min-w-0 truncate text-muted-foreground" title={c.version}>
			{#if build.sha}Sidefleet {build.version}, build <span class="font-mono">{build.sha}</span>{:else}Version unknown{/if}
		</span>
		{#if !w.online && canRemove}
			<button type="button" class="shrink-0 text-muted-foreground hover:text-err-ink" onclick={remove}>Remove</button>
		{:else if !canUpdate}
			<span class="shrink-0 text-muted-foreground">Runs only {w.owner ? `@${w.owner.login}'s` : 'its owner\'s'} tasks</span>
		{:else if w.update_requested}
			<span class="flex shrink-0 items-center gap-1.5 text-run-ink"><RefreshCw class="size-3.5 animate-spin [animation-duration:2.5s]" />Updating when idle</span>
		{:else if w.outdated && w.online}
			<Button size="sm" variant="outline" class="h-7 shrink-0 rounded-full border-queue/50 text-queue-ink" onclick={update} disabled={requesting}>Update to latest</Button>
		{:else if w.online && c.version && w.nothing_newer}
			<button type="button" class="shrink-0 text-muted-foreground hover:text-foreground" onclick={update} disabled={requesting} title="Its last update found nothing newer: it installs releases, and this control plane runs a newer build of main. Click to look again.">Newest release</button>
		{:else if w.online && c.version}
			<button type="button" class="shrink-0 text-muted-foreground hover:text-foreground" onclick={update} disabled={requesting}>Up to date</button>
		{/if}
	</footer>
</article>
