<script lang="ts">
	// "What your policies saw": in watch mode, what Balanced would have held or stopped so far,
	// with the way to turn it on. Shown on Overview once a command was flagged (or a few were
	// checked); until then a line says when it will appear.
	import { onMount } from 'svelte';
	import { toast } from 'svelte-sonner';
	import { Button } from '#lib/components/ui/button';
	import { fleet } from '../../state.svelte';
	import { control } from '../../control.svelte';
	import { getInsight, writeError, type Insight } from '../../control';
	import Chip from './Chip.svelte';
	import Eye from '@lucide/svelte/icons/eye';

	let insight = $state<Insight | null>(null);
	const KEPT = 'sidefleet_keep_watching_';
	let dismissed = $state(false);
	$effect(() => {
		try { dismissed = !!fleet.orgId && localStorage.getItem(KEPT + fleet.orgId) === '1'; } catch { dismissed = false; }
	});

	async function load() {
		if (control.mode !== 'watch') return;
		try {
			insight = await getInsight();
		} catch {
			insight = null;
		}
	}
	onMount(() => {
		void load();
		const t = setInterval(load, 30_000);
		return () => clearInterval(t);
	});
	$effect(() => { if (control.mode === 'watch') void load(); });

	// One flagged command is enough; with nothing flagged, wait for a few checked ones.
	const QUIET = 3;
	const flagged = $derived(insight ? insight.would_need_approval + insight.would_deny : 0);
	const wanted = $derived(control.mode === 'watch' && !dismissed && !!insight);
	const show = $derived(wanted && (flagged > 0 || insight!.checked >= QUIET));
	const days = $derived(insight?.since ? Math.max(1, Math.round((fleet.now - Date.parse(insight.since)) / 86_400_000)) : 0);
	const span = $derived(days ? `in ${days === 1 ? 'a day' : `${days} days`}` : 'so far');
	const times = (n: number) => (n === 1 ? 'once' : n === 2 ? 'twice' : `${n} times`);
	const sentence = $derived.by(() => {
		if (!insight) return '';
		const a = insight.would_need_approval;
		const d = insight.would_deny;
		if (!a && !d) return `Nothing was blocked, and Balanced would not have stopped anything either ${span}.`;
		const asked = a ? `you would have been asked ${times(a)} ${span}` : '';
		const stopped = d ? `${d === 1 ? 'one command' : `${d} commands`} would have been stopped` : '';
		return `Nothing was blocked. Had Balanced been on, ${[asked, stopped].filter(Boolean).join(', and ')}.`;
	});

	let busy = $state(false);
	async function turnOn() {
		busy = true;
		try {
			await control.set('balanced');
			toast.success('Balanced is on from the next task.', { description: 'Held commands wait for you on this page, your phone, or in chat.' });
		} catch (e) {
			toast.error('Could not turn on Balanced', { description: writeError(e) });
		}
		busy = false;
	}
	function keep() {
		try { localStorage.setItem(KEPT + fleet.orgId, '1'); } catch { /* storage blocked */ }
		dismissed = true;
	}
</script>

{#if show && insight}
	<section class="overflow-hidden rounded-xl border bg-card" aria-labelledby="insight-title">
		<div class="flex flex-col gap-1.5 px-5.5 pt-5 pb-4">
			<div class="text-[12.5px] text-muted-foreground">Watch only</div>
			<h2 id="insight-title" class="text-[19px] font-semibold tracking-tight">What your policies saw</h2>
			<p class="max-w-[640px] text-[13px] text-muted-foreground">{sentence}</p>
		</div>
		<dl class="grid grid-cols-2 border-y sm:grid-cols-4">
			<div class="flex flex-col gap-0.5 border-r border-b px-5.5 py-3.5 sm:border-b-0"><dt class="text-[12px] text-muted-foreground">Tasks</dt><dd class="tnum text-[22px] font-semibold">{insight.tasks}</dd></div>
			<div class="flex flex-col gap-0.5 border-b px-5.5 py-3.5 sm:border-r sm:border-b-0"><dt class="text-[12px] text-muted-foreground">Commands checked</dt><dd class="tnum text-[22px] font-semibold">{insight.checked.toLocaleString()}</dd></div>
			<div class="flex flex-col gap-0.5 border-r px-5.5 py-3.5"><dt class="text-[12px] text-muted-foreground">Would need your OK</dt><dd class="tnum text-[22px] font-semibold text-queue-ink">{insight.would_need_approval}</dd></div>
			<div class="flex flex-col gap-0.5 px-5.5 py-3.5"><dt class="text-[12px] text-muted-foreground">Would be blocked</dt><dd class="tnum text-[22px] font-semibold text-err-ink">{insight.would_deny}</dd></div>
		</dl>
		{#if insight.items.length}
			<ul class="flex flex-col">
				{#each insight.items as it, i (i)}
					<li class="flex flex-wrap items-center gap-x-3.5 gap-y-1.5 border-b px-5.5 py-3">
						<Chip tone={it.outcome === 'would_deny' ? 'err' : 'warn'} class="min-w-32 justify-center">{it.outcome === 'would_deny' ? 'Would be blocked' : 'Would need your OK'}</Chip>
						<div class="min-w-0 flex-[1_1_260px]">
							<div class="truncate font-mono text-[12.5px]" title={it.command}>{it.command}</div>
							<div class="text-[12px] text-muted-foreground">{#if it.task}Task “{it.task}”{:else}A task{/if}{#if it.policy}{' · '}rule: {it.policy.name}{/if}</div>
						</div>
						{#if it.run_id}<a href="#/runs/{it.run_id}" class="text-[12.5px] text-muted-foreground hover:text-foreground">Open task</a>{/if}
					</li>
				{/each}
			</ul>
		{/if}
		<div class="flex flex-wrap items-center gap-2 bg-background/60 px-5.5 py-3.5">
			{#if fleet.isOwner}<Button size="sm" class="h-8" onclick={turnOn} disabled={busy}>{busy ? 'Turning on…' : 'Turn on Balanced'}</Button>{/if}
			<Button size="sm" variant="outline" class="h-8" href="#/control/policies">Review the rules</Button>
			<Button size="sm" variant="ghost" class="h-8 text-muted-foreground" onclick={keep}>Keep watching</Button>
			<span class="ml-auto text-[12px] text-muted-foreground">Balanced asks you on this page, your phone, or in chat.</span>
		</div>
	</section>
{:else if wanted}
	<p class="flex items-center gap-2 text-[12.5px] text-muted-foreground" role="status">
		<Eye class="size-3.5 shrink-0" />Watch only is on. What Balanced would have held or stopped shows here as soon as it flags a command, or after {QUIET} commands are checked.
	</p>
{/if}
