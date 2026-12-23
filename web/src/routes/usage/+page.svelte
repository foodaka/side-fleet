<script lang="ts">
	import { onMount, untrack } from 'svelte';
	import { toast } from 'svelte-sonner';
	import RefreshCw from '@lucide/svelte/icons/refresh-cw';
	import DollarSign from '@lucide/svelte/icons/dollar-sign';
	import ChevronDown from '@lucide/svelte/icons/chevron-down';
	import Info from '@lucide/svelte/icons/info';
	import X from '@lucide/svelte/icons/x';
	import Check from '@lucide/svelte/icons/check';
	import TriangleAlert from '@lucide/svelte/icons/triangle-alert';
	import CircleCheck from '@lucide/svelte/icons/circle-check';
	import { Button } from '#lib/components/ui/button';
	import AgentIcon from '#lib/sf/ui/AgentIcon.svelte';
	import StatusDot from '#lib/sf/ui/StatusDot.svelte';
	import { fleet } from '#lib/sf/state.svelte';
	import { agentName, repoLabel } from '#lib/sf/format';
	import {
		agentColor,
		cacheHitRate,
		costPerMillion,
		deleteUsagePrice,
		fmtBucketShort,
		fmtPct,
		fmtTokens,
		fmtUsd,
		getUsage,
		niceMax,
		setUsagePrice,
		smoothCurve,
		type ModelUsageRow,
		type SeriesPoint,
		type UsageResponse
	} from '#lib/sf/usage';

	type Period = 1 | 7 | 30 | 90;
	type Metric = 'cost' | 'tokens' | 'limits';
	type Breakdown = 'model' | 'time' | 'repo' | 'machine';

	let days = $state<Period>(30);
	let metric = $state<Metric>('cost');
	let breakdown = $state<Breakdown>('model');
	let selectedMachines = $state<string[]>([]);
	let selectedAgents = $state<string[]>([]);
	let selectedRepos = $state<string[]>([]);
	let focusedAgent = $state<string | null>(null);

	let data = $state<UsageResponse | null>(null);
	let loading = $state(false);
	let error = $state('');

	let openMenu = $state<'machine' | 'agent' | 'repo' | null>(null);
	let inspectModel = $state<ModelUsageRow | null>(null);
	let pricesOpen = $state(false);
	let highlightPriceModel = $state<string | null>(null);
	let savingPrices = $state(false);

	// Hover state for charts
	let mainHoverIdx = $state<number | null>(null);
	let modalHoverIdx = $state<number | null>(null);

	// Price editor draft map: model -> { input, cacheRead, output }
	let priceDrafts = $state<Record<string, { input: string; cacheRead: string; output: string }>>({});
	let newPriceModel = $state('');

	let reqSeq = 0;
	async function load() {
		const seq = ++reqSeq;
		loading = true;
		try {
			const res = await getUsage({
				days,
				machines: selectedMachines.length ? selectedMachines : undefined,
				agents: focusedAgent ? [focusedAgent] : selectedAgents.length ? selectedAgents : undefined,
				repos: selectedRepos.length ? selectedRepos : undefined
			});
			if (seq !== reqSeq) return;
			data = res;
			error = '';
			if (inspectModel) {
				inspectModel =
					res.models.find((m) => m.agent === inspectModel!.agent && m.model === inspectModel!.model) ?? null;
			}
		} catch (e) {
			if (seq !== reqSeq) return;
			error = (e as Error).message || 'Could not load usage';
		} finally {
			if (seq === reqSeq) loading = false;
		}
	}

	// Reload whenever org, period, or active filters change.
	$effect(() => {
		const ready = fleet.loaded && !fleet.needsSignIn;
		void fleet.orgId;
		void days;
		void selectedMachines.join(',');
		void selectedAgents.join(',');
		void selectedRepos.join(',');
		void focusedAgent;
		if (ready) untrack(() => void load());
	});

	onMount(() => {
		const closeMenus = () => (openMenu = null);
		window.addEventListener('click', closeMenus);
		return () => window.removeEventListener('click', closeMenus);
	});

	function onkeydown(e: KeyboardEvent) {
		const t = e.target as HTMLElement | null;
		if (t && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName))) {
			if (e.key === 'Escape') {
				inspectModel = null;
				pricesOpen = false;
			}
			return;
		}
		if (e.key === 'Escape') {
			inspectModel = null;
			pricesOpen = false;
			openMenu = null;
			return;
		}
		if (e.metaKey || e.ctrlKey || e.altKey) return;
		const k = e.key.toLowerCase();
		if (k === 'c') metric = 'cost';
		else if (k === 't') metric = 'tokens';
		else if (k === 'l') metric = 'limits';
		else if (k === '1') days = 1;
		else if (k === '2') days = 7;
		else if (k === '3') days = 30;
		else if (k === '4') days = 90;
	}

	const hourly = $derived(data?.resolution === 'hour' || days === 1);
	const fmtVal = $derived((v: number) => (metric === 'tokens' ? fmtTokens(v) : fmtUsd(v)));

	const windowLabel = $derived.by(() => {
		if (!data?.series.length) return days === 1 ? 'Past 24 hours' : `Past ${days} days`;
		if (hourly) return 'Past 24 hours (hourly)';
		const first = data.series[0].bucket;
		const last = data.series[data.series.length - 1].bucket;
		return `${fmtBucketShort(first, false)} – ${fmtBucketShort(last, false)}`;
	});

	const hasFilters = $derived(
		selectedMachines.length > 0 || selectedAgents.length > 0 || selectedRepos.length > 0 || focusedAgent !== null
	);

	function resetFilters() {
		selectedMachines = [];
		selectedAgents = [];
		selectedRepos = [];
		focusedAgent = null;
	}

	function toggleIn(list: string[], value: string): string[] {
		return list.includes(value) ? list.filter((x) => x !== value) : [...list, value];
	}

	const sortedAgents = $derived.by(() => {
		const list = data?.agents ?? [];
		return [...list].sort((a, b) =>
			metric === 'tokens' ? b.tokens - a.tokens : b.cost_usd - a.cost_usd || b.tokens - a.tokens
		);
	});

	const sortedModels = $derived.by(() => {
		const list = data?.models ?? [];
		return [...list].sort((a, b) =>
			metric === 'tokens' ? b.tokens - a.tokens : b.cost_usd - a.cost_usd || b.tokens - a.tokens
		);
	});

	const sortedRepos = $derived.by(() => {
		const list = data?.repos ?? [];
		return [...list].sort((a, b) =>
			metric === 'tokens' ? b.tokens - a.tokens : b.cost_usd - a.cost_usd || b.tokens - a.tokens
		);
	});

	const sortedMachines = $derived.by(() => {
		const list = data?.machines ?? [];
		return [...list].sort((a, b) =>
			metric === 'tokens' ? b.tokens - a.tokens : b.cost_usd - a.cost_usd || b.tokens - a.tokens
		);
	});

	const chartAgents = $derived(sortedAgents.map((a) => a.agent));

	// Main SVG chart geometry
	const CHART_W = 800;
	const CHART_H = 228;
	const CHART_TOP = 10;
	const CHART_BOT = CHART_H - 4;

	const mainChart = $derived.by(() => {
		const pts: SeriesPoint[] = data?.series ?? [];
		const ags = chartAgents;
		let peak = 0;
		for (const p of pts) {
			for (const a of ags) {
				const cell = p.by_agent[a];
				const v = cell ? (metric === 'tokens' ? cell.tokens : cell.cost_usd) : 0;
				if (v > peak) peak = v;
			}
		}
		const maxVal = niceMax(peak);
		const ticks = [0, maxVal / 3, (maxVal * 2) / 3, maxVal];
		const toY = (v: number) => CHART_BOT - (v / maxVal) * (CHART_BOT - CHART_TOP);
		const stepX = pts.length > 1 ? CHART_W / (pts.length - 1) : CHART_W;

		const series = ags.map((agent) => {
			const coords = pts.map((p, idx) => {
				const cell = p.by_agent[agent];
				const val = cell ? (metric === 'tokens' ? cell.tokens : cell.cost_usd) : 0;
				return { x: idx * stepX, y: toY(val), val };
			});
			const line = smoothCurve(coords);
			const area =
				coords.length > 1
					? `${line} L${coords[coords.length - 1].x.toFixed(2)},${CHART_BOT} L${coords[0].x.toFixed(2)},${CHART_BOT} Z`
					: '';
			return { agent, coords, line, area, color: agentColor(agent) };
		});

		return { pts, ticks, toY, stepX, series };
	});

	function onChartMove(e: MouseEvent, count: number, setter: (i: number) => void) {
		if (!count) return;
		const rect = (e.currentTarget as HTMLElement).getBoundingClientRect();
		const rx = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width));
		setter(Math.round(rx * (count - 1)));
	}

	const totalCacheHit = $derived(
		data
			? cacheHitRate(data.totals.input_tokens, data.totals.cache_read_tokens, data.totals.cache_write_tokens)
			: null
	);

	// Share bars
	type Segment = { label: string; value: number; color: string };
	const ink = (pct: number) => `color-mix(in oklab, var(--foreground) ${pct}%, var(--background))`;

	const primarySegments = $derived.by((): Segment[] => {
		if (!data) return [];
		if (metric === 'tokens') {
			return [
				{ label: 'Cache read', value: data.totals.cache_read_tokens, color: ink(30) },
				{ label: 'Input', value: data.totals.input_tokens, color: ink(58) },
				{ label: 'Cache write', value: data.totals.cache_write_tokens, color: ink(74) },
				{ label: 'Output', value: data.totals.output_tokens, color: ink(100) }
			].filter((s) => s.value > 0);
		}
		const c = data.totals.category_cost;
		return [
			{ label: 'Output', value: c.output, color: ink(100) },
			{ label: 'Cache write', value: c.cache_write, color: ink(74) },
			{ label: 'Input', value: c.input, color: ink(58) },
			{ label: 'Cache read', value: c.cache_read, color: ink(30) },
			{ label: 'Unsplit', value: c.unsplit >= 0.005 ? c.unsplit : 0, color: ink(44) }
		].filter((s) => s.value > 0);
	});

	const repoSegments = $derived.by((): Segment[] => {
		const shades = [ink(100), ink(74), ink(52), ink(34), ink(20)];
		return sortedRepos
			.slice(0, 5)
			.map((r, i) => ({
				label: repoLabel(r.repo),
				value: metric === 'tokens' ? r.tokens : r.cost_usd,
				color: shades[i % shades.length]
			}))
			.filter((s) => s.value > 0);
	});

	// Model drill-down chart
	const MODAL_H = 172;
	const MODAL_BOT = MODAL_H - 4;
	const modalChart = $derived.by(() => {
		if (!inspectModel || !data) return null;
		const key = `${inspectModel.agent}:${inspectModel.model}`;
		const pts = data.model_series[key] ?? [];
		const useTokens = inspectModel.unpriced || metric === 'tokens';
		let peak = 0;
		for (const p of pts) {
			const v = useTokens ? p.tokens : p.cost_usd;
			if (v > peak) peak = v;
		}
		const maxVal = niceMax(peak);
		const ticks = [0, maxVal / 3, (maxVal * 2) / 3, maxVal];
		const toY = (v: number) => MODAL_BOT - (v / maxVal) * (MODAL_BOT - CHART_TOP);
		const stepX = pts.length > 1 ? CHART_W / (pts.length - 1) : CHART_W;
		const coords = pts.map((p, idx) => {
			const val = useTokens ? p.tokens : p.cost_usd;
			return { x: idx * stepX, y: toY(val), val };
		});
		const line = smoothCurve(coords);
		const area =
			coords.length > 1
				? `${line} L${coords[coords.length - 1].x.toFixed(2)},${MODAL_BOT} L${coords[0].x.toFixed(2)},${MODAL_BOT} Z`
				: '';
		return { pts, useTokens, ticks, toY, stepX, coords, line, area, color: agentColor(inspectModel.agent) };
	});

	// Price modal helpers
	const editableModels = $derived.by(() => {
		const names = new Set<string>();
		for (const m of data?.models ?? []) names.add(m.model);
		for (const o of data?.price_overrides ?? []) names.add(o.model);
		if (highlightPriceModel) names.add(highlightPriceModel);
		return [...names].sort();
	});

	function openPricesModal(model?: string) {
		inspectModel = null;
		highlightPriceModel = model ?? null;
		const next: Record<string, { input: string; cacheRead: string; output: string }> = {};
		const byModel = new Map((data?.models ?? []).map((m) => [m.model, m.rate]));
		const byOverride = new Map((data?.price_overrides ?? []).map((o) => [o.model, o]));
		for (const name of new Set([...byModel.keys(), ...byOverride.keys(), ...(model ? [model] : [])])) {
			const ov = byOverride.get(name);
			const rt = byModel.get(name);
			if (ov) {
				next[name] = {
					input: String(ov.input_per_m),
					cacheRead: ov.cache_read_m != null ? String(ov.cache_read_m) : '',
					output: String(ov.output_per_m)
				};
			} else if (rt) {
				next[name] = {
					input: String(rt.input_per_m),
					cacheRead: String(rt.cache_read_m),
					output: String(rt.output_per_m)
				};
			} else {
				next[name] = { input: '', cacheRead: '', output: '' };
			}
		}
		priceDrafts = next;
		newPriceModel = '';
		pricesOpen = true;
	}

	function addPriceRow() {
		const m = newPriceModel.trim();
		if (!m) return;
		if (!priceDrafts[m]) {
			priceDrafts = { ...priceDrafts, [m]: { input: '', cacheRead: '', output: '' } };
		}
		highlightPriceModel = m;
		newPriceModel = '';
	}

	async function savePrices() {
		savingPrices = true;
		try {
			const existingOv = new Map((data?.price_overrides ?? []).map((o) => [o.model, o]));
			const existingRate = new Map((data?.models ?? []).map((m) => [m.model, m.rate]));
			for (const [model, draft] of Object.entries(priceDrafts)) {
				const inp = draft.input.trim();
				const out = draft.output.trim();
				const cr = draft.cacheRead.trim();
				if (!inp && !out) {
					if (existingOv.has(model)) await deleteUsagePrice(model);
					continue;
				}
				const iNum = Number(inp || 0);
				const oNum = Number(out || 0);
				const cNum = cr === '' ? null : Number(cr);
				const prev = existingRate.get(model);
				const changed =
					!prev ||
					!prev.is_override && (prev.input_per_m !== iNum || prev.output_per_m !== oNum || (cNum != null && prev.cache_read_m !== cNum)) ||
					prev.is_override && (prev.input_per_m !== iNum || prev.output_per_m !== oNum || (cNum ?? iNum * 0.1) !== prev.cache_read_m);
				if (changed) {
					await setUsagePrice({
						model,
						input_per_m: iNum,
						output_per_m: oNum,
						cache_read_m: cNum
					});
				}
			}
			pricesOpen = false;
			toast.success('Updated model prices');
			await load();
		} catch (e) {
			toast.error((e as Error).message || 'Could not save prices');
		} finally {
			savingPrices = false;
		}
	}

	async function resetAllPrices() {
		savingPrices = true;
		try {
			await deleteUsagePrice();
			pricesOpen = false;
			toast.success('Reset custom model prices');
			await load();
		} catch (e) {
			toast.error((e as Error).message || 'Could not reset prices');
		} finally {
			savingPrices = false;
		}
	}

	function formatResetCountdown(iso: string | null): string {
		if (!iso) return '';
		const diffMs = Date.parse(iso) - fleet.now;
		if (diffMs <= 0) return 'resetting now';
		const mins = Math.ceil(diffMs / 60_000);
		if (mins < 60) return `resets in ${mins}m`;
		const hrs = Math.floor(mins / 60);
		const rem = mins % 60;
		return rem ? `resets in ${hrs}h ${rem}m` : `resets in ${hrs}h`;
	}

	// Group fleet limits by machine for the Limits tab
	const limitsByMachine = $derived.by(() => {
		const map = new Map<string, { worker_id: string; display_name: string; online: boolean; rows: NonNullable<typeof data>['limits'] }>();
		for (const row of data?.limits ?? []) {
			let entry = map.get(row.worker_id);
			if (!entry) {
				entry = { worker_id: row.worker_id, display_name: row.display_name, online: row.online, rows: [] };
				map.set(row.worker_id, entry);
			}
			entry.rows.push(row);
		}
		return [...map.values()];
	});

	const activeLimitCount = $derived((data?.limits ?? []).filter((l) => l.limited_until).length);
</script>

<svelte:head><title>Usage · Sidefleet</title></svelte:head>
<svelte:window {onkeydown} />

<section class="mx-auto flex w-full max-w-6xl flex-col gap-5 px-4 pt-8 pb-[calc(3rem+env(safe-area-inset-bottom))] md:px-8">
	<header class="flex flex-wrap items-end justify-between gap-4">
		<div>
			<h1 class="text-[22px] font-semibold tracking-tight">Usage</h1>
			<p class="mt-1 text-[13px] text-muted-foreground">Model spend, token volume, cache savings, and fleet limits across your machines.</p>
		</div>
		<div class="flex flex-wrap items-center gap-2">
			{#if metric !== 'limits'}
				<div class="inline-flex items-center gap-0.5 rounded-lg border bg-muted p-0.5" role="tablist" aria-label="Time window">
					{#each [1, 7, 30, 90] as d, idx (d)}
						<button
							type="button"
							role="tab"
							aria-selected={days === d}
							title="{d === 1 ? 'Past 24 hours' : `Past ${d} days`} ({idx + 1})"
							onclick={() => (days = d as Period)}
							class="h-7 rounded-md px-2.5 text-[12.5px] font-medium transition-colors {days === d ? 'bg-card text-foreground shadow-xs' : 'text-muted-foreground hover:text-foreground'}"
						>
							{d === 1 ? '24h' : `${d}d`}
						</button>
					{/each}
				</div>
			{/if}

			<div class="inline-flex items-center gap-0.5 rounded-lg border bg-muted p-0.5" role="tablist" aria-label="Usage metric">
				{#each [['cost', 'Cost', 'C'], ['tokens', 'Tokens', 'T'], ['limits', 'Limits', 'L']] as const as [id, label, key] (id)}
					<button
						type="button"
						role="tab"
						aria-selected={metric === id}
						title="{label} ({key})"
						onclick={() => (metric = id)}
						class="inline-flex h-7 items-center gap-1.5 rounded-md px-2.5 text-[12.5px] font-medium transition-colors {metric === id ? 'bg-card text-foreground shadow-xs' : 'text-muted-foreground hover:text-foreground'}"
					>
						{label}
						{#if id === 'limits' && activeLimitCount > 0}
							<span class="tnum inline-flex h-4 min-w-4 items-center justify-center rounded-full bg-queue-soft px-1 text-[10.5px] font-semibold text-queue-ink">{activeLimitCount}</span>
						{/if}
					</button>
				{/each}
			</div>

			<Button variant="outline" size="sm" class="h-8 gap-1.5 text-[12.5px]" onclick={() => openPricesModal()}>
				<DollarSign class="size-3.5" />Model prices
			</Button>
			<Button variant="outline" size="icon-sm" class="size-8" aria-label="Refresh usage" onclick={() => void load()} disabled={loading}>
				<RefreshCw class="size-3.5 {loading ? 'animate-spin' : ''}" />
			</Button>
		</div>
	</header>

	{#if metric !== 'limits'}
		<div class="flex flex-wrap items-center gap-2">
			<!-- Machine filter -->
			<div class="relative">
				<button
					type="button"
					onclick={(e) => { e.stopPropagation(); openMenu = openMenu === 'machine' ? null : 'machine'; }}
					class="inline-flex h-8 items-center gap-1.5 rounded-lg border bg-card px-2.5 text-[12.5px] font-medium shadow-xs hover:bg-accent {selectedMachines.length ? 'border-foreground/30' : ''}"
				>
					<span class="font-normal text-muted-foreground">Machine</span>
					<span>{selectedMachines.length === 0 ? 'All machines' : selectedMachines.length === 1 ? (data?.filters.machines.find((m) => m.worker_id === selectedMachines[0])?.display_name ?? selectedMachines[0]) : `${selectedMachines.length} machines`}</span>
					<ChevronDown class="size-3.5 text-muted-foreground" />
				</button>
				{#if openMenu === 'machine'}
					<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
					<div role="menu" tabindex="-1" class="absolute top-full left-0 z-40 mt-1.5 min-w-52 rounded-xl border bg-popover p-1 shadow-lg" onclick={(e) => e.stopPropagation()}>
						<button type="button" class="flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-[12.5px] hover:bg-accent" onclick={() => (selectedMachines = [])}>
							<span class="grid size-3.5 place-items-center rounded border {selectedMachines.length === 0 ? 'border-primary bg-primary text-primary-foreground' : 'border-input'}">
								{#if selectedMachines.length === 0}<Check class="size-2.5" />{/if}
							</span>
							All machines
						</button>
						{#if data?.filters.machines.length}
							<div class="my-1 h-px bg-border"></div>
							{#each data.filters.machines as m (m.worker_id)}
								{@const on = selectedMachines.includes(m.worker_id)}
								<button type="button" class="flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-[12.5px] hover:bg-accent" onclick={() => (selectedMachines = toggleIn(selectedMachines, m.worker_id))}>
									<span class="grid size-3.5 place-items-center rounded border {on ? 'border-primary bg-primary text-primary-foreground' : 'border-input'}">
										{#if on}<Check class="size-2.5" />{/if}
									</span>
									<StatusDot status={m.online ? 'online' : 'offline'} />
									<span class="truncate">{m.display_name}</span>
								</button>
							{/each}
						{/if}
					</div>
				{/if}
			</div>

			<!-- Agent filter -->
			<div class="relative">
				<button
					type="button"
					onclick={(e) => { e.stopPropagation(); openMenu = openMenu === 'agent' ? null : 'agent'; }}
					class="inline-flex h-8 items-center gap-1.5 rounded-lg border bg-card px-2.5 text-[12.5px] font-medium shadow-xs hover:bg-accent {selectedAgents.length ? 'border-foreground/30' : ''}"
				>
					<span class="font-normal text-muted-foreground">Agents</span>
					<span>{selectedAgents.length === 0 ? 'All agents' : selectedAgents.length === 1 ? agentName(selectedAgents[0]) : `${selectedAgents.length} agents`}</span>
					<ChevronDown class="size-3.5 text-muted-foreground" />
				</button>
				{#if openMenu === 'agent'}
					<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
					<div role="menu" tabindex="-1" class="absolute top-full left-0 z-40 mt-1.5 min-w-48 rounded-xl border bg-popover p-1 shadow-lg" onclick={(e) => e.stopPropagation()}>
						<button type="button" class="flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-[12.5px] hover:bg-accent" onclick={() => { selectedAgents = []; focusedAgent = null; }}>
							<span class="grid size-3.5 place-items-center rounded border {selectedAgents.length === 0 ? 'border-primary bg-primary text-primary-foreground' : 'border-input'}">
								{#if selectedAgents.length === 0}<Check class="size-2.5" />{/if}
							</span>
							All agents
						</button>
						{#if data?.filters.agents.length}
							<div class="my-1 h-px bg-border"></div>
							{#each data.filters.agents as a (a)}
								{@const on = selectedAgents.includes(a)}
								<button type="button" class="flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-[12.5px] hover:bg-accent" onclick={() => { focusedAgent = null; selectedAgents = toggleIn(selectedAgents, a); }}>
									<span class="grid size-3.5 place-items-center rounded border {on ? 'border-primary bg-primary text-primary-foreground' : 'border-input'}">
										{#if on}<Check class="size-2.5" />{/if}
									</span>
									<AgentIcon agent={a} />
									<span>{agentName(a)}</span>
								</button>
							{/each}
						{/if}
					</div>
				{/if}
			</div>

			<!-- Repo filter -->
			<div class="relative">
				<button
					type="button"
					onclick={(e) => { e.stopPropagation(); openMenu = openMenu === 'repo' ? null : 'repo'; }}
					class="inline-flex h-8 items-center gap-1.5 rounded-lg border bg-card px-2.5 text-[12.5px] font-medium shadow-xs hover:bg-accent {selectedRepos.length ? 'border-foreground/30' : ''}"
				>
					<span class="font-normal text-muted-foreground">Repo</span>
					<span class="max-w-44 truncate">{selectedRepos.length === 0 ? 'All repos' : selectedRepos.length === 1 ? repoLabel(selectedRepos[0]) : `${selectedRepos.length} repos`}</span>
					<ChevronDown class="size-3.5 text-muted-foreground" />
				</button>
				{#if openMenu === 'repo'}
					<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
					<div role="menu" tabindex="-1" class="absolute top-full left-0 z-40 mt-1.5 max-h-72 min-w-56 overflow-y-auto rounded-xl border bg-popover p-1 shadow-lg" onclick={(e) => e.stopPropagation()}>
						<button type="button" class="flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-[12.5px] hover:bg-accent" onclick={() => (selectedRepos = [])}>
							<span class="grid size-3.5 place-items-center rounded border {selectedRepos.length === 0 ? 'border-primary bg-primary text-primary-foreground' : 'border-input'}">
								{#if selectedRepos.length === 0}<Check class="size-2.5" />{/if}
							</span>
							All repos
						</button>
						{#if data?.filters.repos.length}
							<div class="my-1 h-px bg-border"></div>
							{#each data.filters.repos as r (r)}
								{@const on = selectedRepos.includes(r)}
								<button type="button" class="flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-[12.5px] hover:bg-accent" onclick={() => (selectedRepos = toggleIn(selectedRepos, r))}>
									<span class="grid size-3.5 place-items-center rounded border {on ? 'border-primary bg-primary text-primary-foreground' : 'border-input'}">
										{#if on}<Check class="size-2.5" />{/if}
									</span>
									<span class="truncate font-mono text-[12px]">{repoLabel(r)}</span>
								</button>
							{/each}
						{/if}
					</div>
				{/if}
			</div>

			{#if hasFilters}
				<button type="button" onclick={resetFilters} class="h-8 rounded-lg border bg-card px-2.5 text-[12px] text-muted-foreground hover:bg-accent hover:text-foreground">
					Reset filters
				</button>
			{/if}

			<span class="tnum ml-auto text-xs text-muted-foreground max-sm:ml-0 max-sm:w-full">{windowLabel}</span>
		</div>
	{/if}

	{#if error && !data}
		<p class="rounded-xl border border-dashed p-5 text-[13px] text-muted-foreground">Could not load usage: {error}</p>
	{:else if metric === 'limits'}
		<!-- Fleet Limits View -->
		<div class="flex flex-col gap-4">
			<div class="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-run/25 bg-run-soft px-4 py-3 text-[12.5px] text-run-ink">
				<span><strong>Automatic limit routing:</strong> When an agent hits its account limit on one machine, Sidefleet pauses that agent there until reset and routes tasks to other machines.</span>
			</div>

			{#if limitsByMachine.length === 0}
				<div class="rounded-xl border bg-card p-10 text-center text-[13px] text-muted-foreground">
					No machines connected yet. Connect a machine to see its agents and active rate limits.
				</div>
			{:else}
				<div class="grid grid-cols-[repeat(auto-fit,minmax(300px,1fr))] gap-3.5">
					{#each limitsByMachine as m (m.worker_id)}
						<div class="flex flex-col gap-3 rounded-xl border bg-card p-4.5">
							<div class="flex items-center justify-between gap-2">
								<div class="flex items-center gap-2 text-[14px] font-semibold">
									<StatusDot status={m.online ? 'online' : 'offline'} />
									<span>{m.display_name}</span>
								</div>
								<span class="text-xs text-muted-foreground">{m.online ? 'Online' : 'Offline'}</span>
							</div>
							<div class="flex flex-col gap-2">
								{#each m.rows as row (row.agent)}
									<div class="flex items-center justify-between gap-3 rounded-lg border bg-background/60 px-3 py-2 text-[12.5px]">
										<span class="flex items-center gap-2 font-medium">
											<AgentIcon agent={row.agent} />
											{agentName(row.agent)}
										</span>
										{#if row.signed_out}
											<span class="inline-flex items-center gap-1 rounded-full bg-err-soft px-2 py-0.5 text-[11px] font-medium text-err-ink">
												<TriangleAlert class="size-3" />Signed out
											</span>
										{:else if row.limited_until}
											<span class="tnum inline-flex items-center gap-1 rounded-full bg-queue-soft px-2 py-0.5 text-[11px] font-medium text-queue-ink">
												<TriangleAlert class="size-3" />Limit hit · {formatResetCountdown(row.limited_until)}
											</span>
										{:else}
											<span class="inline-flex items-center gap-1 rounded-full bg-ok-soft px-2 py-0.5 text-[11px] font-medium text-ok-ink">
												<CircleCheck class="size-3" />Available
											</span>
										{/if}
									</div>
								{/each}
							</div>
						</div>
					{/each}
				</div>
			{/if}
		</div>
	{:else if !data}
		<!-- Loading skeleton -->
		<div class="grid gap-4">
			<div class="h-72 animate-pulse rounded-xl border bg-card"></div>
			<div class="h-24 animate-pulse rounded-xl border bg-card"></div>
			<div class="h-64 animate-pulse rounded-xl border bg-card"></div>
		</div>
	{:else if data.totals.runs === 0 && !hasFilters}
		<div class="flex flex-col items-center gap-2 rounded-xl border bg-card px-6 py-16 text-center">
			<p class="text-[14px] font-medium">No usage recorded in the last {days === 1 ? '24 hours' : `${days} days`}.</p>
			<p class="max-w-md text-[13px] text-muted-foreground">Finish a task with Claude Code, Codex, Antigravity, or opencode and token counts, cache hit rates, and estimated costs will appear here.</p>
			<a href="#/" class="mt-2 text-[13px] font-medium underline underline-offset-2">Start a task</a>
		</div>
	{:else}
		<!-- Hero: Left Totals & Ranked Agents | Right Smooth Area Chart -->
		<section class="grid overflow-hidden rounded-xl border bg-card lg:grid-cols-[272px_minmax(0,1fr)]">
			<div class="flex flex-col gap-5 border-b p-5 lg:border-r lg:border-b-0">
				<div>
					<div class="tnum text-[34px] leading-none font-semibold tracking-tight">
						{metric === 'cost' ? fmtUsd(data.totals.cost_usd) : fmtTokens(data.totals.tokens)}
					</div>
					<div class="tnum mt-2 flex flex-wrap items-center gap-1.5 text-xs text-muted-foreground">
						<span>{data.totals.runs.toLocaleString()} {data.totals.runs === 1 ? 'run' : 'runs'} · {data.totals.threads.toLocaleString()} {data.totals.threads === 1 ? 'thread' : 'threads'}</span>
						{#if metric === 'cost'}
							<span>· API estimate</span>
							<span
								class="inline-flex cursor-help items-center text-muted-foreground"
								title="Uses provider-reported USD when available (Claude Code, opencode) and API-equivalent rates for subscription agents (Codex, Antigravity). Not your subscription invoice."
							>
								<Info class="size-3.5" />
							</span>
						{/if}
					</div>
				</div>

				<div class="flex flex-col gap-1">
					{#each sortedAgents as a (a.agent)}
						{@const isFocused = focusedAgent === a.agent}
						{@const share = metric === 'cost' ? a.cost_share : a.token_share}
						<button
							type="button"
							onclick={() => (focusedAgent = focusedAgent === a.agent ? null : a.agent)}
							title="Click to filter to {agentName(a.agent)}"
							class="-mx-2 flex flex-col gap-0.5 rounded-lg border px-2.5 py-2 text-left transition-colors {isFocused ? 'border-border bg-accent' : 'border-transparent hover:bg-accent/60'}"
						>
							<div class="flex items-baseline justify-between gap-2">
								<span class="flex min-w-0 items-center gap-1.5 text-[13px] font-medium">
									<span class="size-2 shrink-0 rounded-full" style:background={agentColor(a.agent)}></span>
									<AgentIcon agent={a.agent} />
									<span class="truncate">{agentName(a.agent)}</span>
									<span class="tnum shrink-0 text-[11px] font-normal text-faint">{a.runs}</span>
								</span>
								<span class="tnum shrink-0 text-[13px] font-semibold">
									{metric === 'cost' ? fmtUsd(a.cost_usd) : fmtTokens(a.tokens)}
								</span>
							</div>
							<span class="tnum pl-3.5 text-[11.5px] text-muted-foreground">
								{#if metric === 'cost'}
									{fmtPct(share)} of cost · {fmtTokens(a.tokens)} tokens
								{:else}
									{fmtPct(share)} of tokens · {fmtUsd(a.cost_usd)}
								{/if}
							</span>
						</button>
					{:else}
						<p class="text-xs text-muted-foreground">No matching runs in this window.</p>
					{/each}
				</div>
			</div>

			<div class="flex min-w-0 flex-col gap-3 p-5">
				<div class="flex flex-wrap items-center justify-between gap-2">
					<h2 class="text-[13.5px] font-semibold">
						{hourly ? (metric === 'cost' ? 'Hourly API-equivalent cost' : 'Hourly processed tokens') : metric === 'cost' ? 'Daily API-equivalent cost' : 'Daily processed tokens'}
					</h2>
					<div class="flex flex-wrap gap-3 text-[11.5px] text-muted-foreground">
						{#each chartAgents as ag (ag)}
							<span class="inline-flex items-center gap-1.5">
								<span class="size-2 rounded-full" style:background={agentColor(ag)}></span>
								{agentName(ag)}
							</span>
						{/each}
					</div>
				</div>

				<div class="flex flex-col gap-1.5">
					<div class="flex gap-2.5">
						<div class="tnum relative h-[228px] w-13 shrink-0" aria-hidden="true">
							{#each mainChart.ticks as tick (tick)}
								<span class="absolute right-0 -translate-y-1/2 text-[11px] text-faint" style:top="{(mainChart.toY(tick) / CHART_H) * 100}%">
									{tick === 0 ? '0' : fmtVal(tick)}
								</span>
							{/each}
						</div>

						<!-- svelte-ignore a11y_no_static_element_interactions -->
						<div
							class="relative h-[228px] flex-1 cursor-crosshair select-none"
							onmousemove={(e) => onChartMove(e, mainChart.pts.length, (i) => (mainHoverIdx = i))}
							onmouseleave={() => (mainHoverIdx = null)}
						>
							<svg viewBox="0 0 {CHART_W} {CHART_H}" preserveAspectRatio="none" class="block size-full overflow-visible">
								{#each mainChart.ticks as tick (tick)}
									<line x1="0" x2={CHART_W} y1={mainChart.toY(tick)} y2={mainChart.toY(tick)} stroke="var(--border)" stroke-width="1" vector-effect="non-scaling-stroke" />
								{/each}
								{#each mainChart.series as s (s.agent)}
									{#if s.area}<path d={s.area} fill={s.color} fill-opacity="0.11" />{/if}
								{/each}
								{#each mainChart.series as s (s.agent)}
									{#if s.line}<path d={s.line} fill="none" stroke={s.color} stroke-width="2" vector-effect="non-scaling-stroke" />{/if}
								{/each}
								{#if mainHoverIdx !== null && mainChart.pts[mainHoverIdx]}
									{@const hx = mainHoverIdx * mainChart.stepX}
									<line x1={hx} x2={hx} y1={CHART_TOP} y2={CHART_BOT} stroke="var(--faint)" stroke-width="1" stroke-dasharray="3 3" vector-effect="non-scaling-stroke" />
								{/if}
							</svg>

							{#if mainHoverIdx !== null && mainChart.pts[mainHoverIdx]}
								{@const pt = mainChart.pts[mainHoverIdx]}
								{@const pctLeft = mainChart.pts.length > 1 ? (mainHoverIdx / (mainChart.pts.length - 1)) * 100 : 0}
								{@const flipLeft = pctLeft > 62}
								<div
									class="tnum pointer-events-none absolute top-1.5 z-20 min-w-44 rounded-lg border bg-popover px-3 py-2 text-xs shadow-lg"
									style:left={flipLeft ? undefined : `calc(${pctLeft}% + 12px)`}
									style:right={flipLeft ? `calc(${100 - pctLeft}% + 12px)` : undefined}
								>
									<div class="mb-1 font-semibold">{fmtBucketShort(pt.bucket, hourly)}</div>
									{#each mainChart.series as s (s.agent)}
										{@const val = s.coords[mainHoverIdx]?.val ?? 0}
										<div class="flex items-center justify-between gap-4 py-0.5 text-muted-foreground">
											<span class="inline-flex items-center gap-1.5">
												<span class="size-2 rounded-full" style:background={s.color}></span>
												{agentName(s.agent)}
											</span>
											<span class="font-medium text-foreground">{fmtVal(val)}</span>
										</div>
									{/each}
									{#if mainChart.series.length > 1}
										<div class="mt-1.5 flex justify-between border-t pt-1.5 font-semibold text-foreground">
											<span>Total</span>
											<span>{fmtVal(metric === 'tokens' ? pt.tokens : pt.cost_usd)}</span>
										</div>
									{/if}
								</div>
							{/if}
						</div>
					</div>

					<div class="flex justify-between pl-15.5 text-[11px] uppercase tracking-wide text-faint">
						<span>{mainChart.pts[0] ? fmtBucketShort(mainChart.pts[0].bucket, hourly) : ''}</span>
						<span>{mainChart.pts[Math.floor(mainChart.pts.length / 2)] ? fmtBucketShort(mainChart.pts[Math.floor(mainChart.pts.length / 2)].bucket, hourly) : ''}</span>
						<span>{mainChart.pts.at(-1) ? fmtBucketShort(mainChart.pts.at(-1)!.bucket, hourly) : ''}</span>
					</div>
				</div>
			</div>
		</section>

		<!-- Totals 5-col Strip -->
		<dl class="grid grid-cols-2 overflow-hidden rounded-xl border bg-card md:grid-cols-5">
			<div class="flex flex-col gap-0.5 border-r border-b p-4 md:border-b-0">
				<dt class="text-xs text-muted-foreground">Processed tokens</dt>
				<dd class="tnum text-[21px] font-semibold tracking-tight">{fmtTokens(data.totals.tokens)}</dd>
				<dd class="tnum text-[11.5px] text-faint">{data.totals.runs.toLocaleString()} {data.totals.runs === 1 ? 'run' : 'runs'}</dd>
			</div>
			<div class="flex flex-col gap-0.5 border-b p-4 md:border-r md:border-b-0">
				<dt class="text-xs text-muted-foreground">Cached input</dt>
				<dd class="tnum text-[21px] font-semibold tracking-tight">{fmtTokens(data.totals.cache_read_tokens)}</dd>
				<dd class="tnum text-[11.5px] text-ok-ink">{totalCacheHit !== null ? `${fmtPct(totalCacheHit)} cache hit rate` : 'No cached input'}</dd>
			</div>
			<div class="flex flex-col gap-0.5 border-r border-b p-4 md:border-b-0">
				<dt class="text-xs text-muted-foreground">Uncached input</dt>
				<dd class="tnum text-[21px] font-semibold tracking-tight">{fmtTokens(data.totals.input_tokens)}</dd>
				<dd class="tnum text-[11.5px] text-faint">{fmtTokens(data.totals.cache_write_tokens)} cache writes</dd>
			</div>
			<div class="flex flex-col gap-0.5 border-b p-4 md:border-r md:border-b-0">
				<dt class="text-xs text-muted-foreground">Output</dt>
				<dd class="tnum text-[21px] font-semibold tracking-tight">{fmtTokens(data.totals.output_tokens)}</dd>
				<dd class="tnum text-[11.5px] text-faint">{fmtTokens(data.totals.reasoning_tokens)} reasoning</dd>
			</div>
			<div class="col-span-2 flex flex-col gap-0.5 p-4 md:col-span-1">
				<dt class="text-xs text-muted-foreground">Cache savings</dt>
				<dd class="tnum text-[21px] font-semibold tracking-tight">{fmtUsd(data.totals.cache_savings_usd)}</dd>
				<dd class="text-[11.5px] text-faint">vs uncached rates</dd>
			</div>
		</dl>

		<!-- Share Bars -->
		{#if primarySegments.length > 0 || repoSegments.length > 0}
			<section class="grid gap-4 lg:grid-cols-2">
				{#if primarySegments.length > 0}
					{@const total = primarySegments.reduce((s, x) => s + x.value, 0)}
					<div class="flex flex-col gap-2.5 rounded-xl border bg-card p-4.5">
						<div class="flex items-baseline justify-between gap-2">
							<h3 class="text-[13.5px] font-semibold">{metric === 'cost' ? 'Cost by token type' : 'Tokens by type'}</h3>
							<span class="tnum text-xs text-muted-foreground">
								{metric === 'cost' && data.totals.cache_savings_usd > 0 ? `Saved ${fmtUsd(data.totals.cache_savings_usd)} via cache` : totalCacheHit !== null ? `${fmtPct(totalCacheHit)} cache hit` : ''}
							</span>
						</div>
						<div class="flex h-2.5 gap-0.5 overflow-hidden rounded-full">
							{#each primarySegments as seg (seg.label)}
								<div class="h-full min-w-1 rounded-xs first:rounded-l-full last:rounded-r-full" style="flex: {seg.value} 1 0; background: {seg.color}" title="{seg.label}: {fmtVal(seg.value)} ({fmtPct(seg.value / total)})"></div>
							{/each}
						</div>
						<ul class="flex flex-wrap gap-x-4 gap-y-1 text-xs">
							{#each primarySegments as seg (seg.label)}
								<li class="inline-flex items-center gap-1.5">
									<span class="size-2 rounded-xs" style:background={seg.color}></span>
									<span class="text-muted-foreground">{seg.label}</span>
									<span class="tnum font-medium text-foreground">{fmtVal(seg.value)}</span>
									<span class="tnum text-[11px] text-faint">{fmtPct(seg.value / total)}</span>
								</li>
							{/each}
						</ul>
					</div>
				{/if}

				{#if repoSegments.length > 0}
					{@const total = repoSegments.reduce((s, x) => s + x.value, 0)}
					<div class="flex flex-col gap-2.5 rounded-xl border bg-card p-4.5">
						<div class="flex items-baseline justify-between gap-2">
							<h3 class="text-[13.5px] font-semibold">{metric === 'cost' ? 'Cost by repository' : 'Tokens by repository'}</h3>
							<span class="tnum text-xs text-muted-foreground">{sortedRepos.length} active {sortedRepos.length === 1 ? 'repo' : 'repos'}</span>
						</div>
						<div class="flex h-2.5 gap-0.5 overflow-hidden rounded-full">
							{#each repoSegments as seg (seg.label)}
								<div class="h-full min-w-1 rounded-xs first:rounded-l-full last:rounded-r-full" style="flex: {seg.value} 1 0; background: {seg.color}" title="{seg.label}: {fmtVal(seg.value)} ({fmtPct(seg.value / total)})"></div>
							{/each}
						</div>
						<ul class="flex flex-wrap gap-x-4 gap-y-1 text-xs">
							{#each repoSegments as seg (seg.label)}
								<li class="inline-flex items-center gap-1.5">
									<span class="size-2 rounded-xs" style:background={seg.color}></span>
									<span class="font-mono text-[11.5px] text-muted-foreground">{seg.label}</span>
									<span class="tnum font-medium text-foreground">{fmtVal(seg.value)}</span>
									<span class="tnum text-[11px] text-faint">{fmtPct(seg.value / total)}</span>
								</li>
							{/each}
						</ul>
					</div>
				{/if}
			</section>
		{/if}

		<!-- Breakdown Table -->
		<section class="overflow-hidden rounded-xl border bg-card">
			<div class="flex flex-wrap items-center justify-between gap-3 border-b px-5 py-3.5">
				<div class="flex items-baseline gap-2.5">
					<h2 class="text-[14px] font-semibold">Breakdown</h2>
					{#if breakdown === 'model'}
						<span class="text-xs text-muted-foreground max-sm:hidden">Click any model to inspect token mix and daily trend</span>
					{/if}
				</div>
				<div class="inline-flex items-center gap-0.5 rounded-lg border bg-muted p-0.5" role="tablist" aria-label="Breakdown dimension">
					{#each [['model', 'Model'], ['time', hourly ? 'Hour' : 'Day'], ['repo', 'Repo'], ['machine', 'Machine']] as const as [id, label] (id)}
						<button
							type="button"
							role="tab"
							aria-selected={breakdown === id}
							onclick={() => (breakdown = id)}
							class="h-7 rounded-md px-2.5 text-[12px] font-medium transition-colors {breakdown === id ? 'bg-card text-foreground shadow-xs' : 'text-muted-foreground hover:text-foreground'}"
						>
							{label}
						</button>
					{/each}
				</div>
			</div>

			<div class="overflow-x-auto">
				{#if breakdown === 'model'}
					{@const peak = Math.max(...sortedModels.map((m) => (metric === 'tokens' ? m.tokens : m.cost_usd)), 1)}
					<table class="w-full text-[13px]">
						<thead>
							<tr class="border-b text-right text-xs text-muted-foreground">
								<th class="py-2.5 pr-3 pl-5 text-left font-medium">#</th>
								<th class="w-full py-2.5 text-left font-medium">Model</th>
								<th class="py-2.5 pl-4 font-medium">Runs</th>
								<th class="hidden py-2.5 pl-4 font-medium sm:table-cell">Cache hit</th>
								<th class="py-2.5 pl-4 font-medium">Cost</th>
								<th class="hidden py-2.5 pl-4 font-medium sm:table-cell">Share</th>
								<th class="py-2.5 pr-5 pl-4 font-medium">Tokens</th>
							</tr>
						</thead>
						<tbody class="tnum">
							{#each sortedModels as m, i (`${m.agent}:${m.model}`)}
								{@const val = metric === 'tokens' ? m.tokens : m.cost_usd}
								{@const hit = cacheHitRate(m.input_tokens, m.cache_read_tokens, m.cache_write_tokens)}
								{@const share = metric === 'tokens' ? m.token_share : m.unpriced ? null : m.cost_share}
								<tr
									class="cursor-pointer border-b border-border/60 text-right whitespace-nowrap text-muted-foreground transition-colors last:border-b-0 hover:bg-accent/50"
									onclick={() => (inspectModel = m)}
								>
									<td class="py-2.5 pr-3 pl-5 text-left text-xs text-faint">{i + 1}</td>
									<td class="py-2.5 text-left whitespace-normal">
										<div class="flex flex-wrap items-center gap-2">
											<AgentIcon agent={m.agent} />
											<span class="font-mono text-[12.5px] font-medium text-foreground">{m.model}</span>
											<span class="rounded bg-muted px-1.5 py-0.5 text-[10.5px] text-muted-foreground">{agentName(m.agent)}</span>
										</div>
										{#if val > 0}
											<div class="mt-1.5 h-[3px] max-w-48 overflow-hidden rounded-full bg-border/60">
												<div class="h-full rounded-full" style="width: {Math.max(3, (val / peak) * 100)}%; background: {agentColor(m.agent)}"></div>
											</div>
										{/if}
									</td>
									<td class="py-2.5 pl-4">{m.runs.toLocaleString()}</td>
									<td class="hidden py-2.5 pl-4 sm:table-cell">{hit === null ? '–' : fmtPct(hit)}</td>
									<td class="py-2.5 pl-4">
										{#if m.unpriced}
											<span class="inline-flex items-center gap-1.5">
												<span class="text-faint">Unpriced</span>
												<button
													type="button"
													onclick={(e) => { e.stopPropagation(); openPricesModal(m.model); }}
													class="rounded border bg-card px-1.5 py-0.5 text-[11px] font-medium text-foreground hover:bg-accent"
												>
													Set price
												</button>
											</span>
										{:else}
											<span class="font-medium text-foreground">{fmtUsd(m.cost_usd)}</span>
											{#if m.cost_source === 'openrouter_key'}<span class="ml-1 rounded bg-emerald-500/10 px-1 py-0.5 text-[10px] font-medium text-emerald-700 dark:text-emerald-400" title="Authoritative OpenRouter billed cost">Actual</span>{:else if m.cost_source === 'model_priced'}<span class="ml-1 text-[10.5px] text-faint" title="Estimated from API rate card">est.</span>{/if}
										{/if}
									</td>
									<td class="hidden py-2.5 pl-4 sm:table-cell">{share === null ? '–' : fmtPct(share)}</td>
									<td class="py-2.5 pr-5 pl-4">{fmtTokens(m.tokens)}</td>
								</tr>
							{:else}
								<tr><td colspan={7} class="py-8 text-center text-muted-foreground">No model activity in this window.</td></tr>
							{/each}
						</tbody>
					</table>
				{:else if breakdown === 'time'}
					{@const activeRows = [...data.series].reverse().filter((p) => p.tokens > 0 || p.cost_usd > 0)}
					<table class="w-full text-[13px] whitespace-nowrap">
						<thead>
							<tr class="border-b text-right text-xs text-muted-foreground">
								<th class="py-2.5 pl-5 text-left font-medium">{hourly ? 'Hour' : 'Day'}</th>
								{#each chartAgents as ag (ag)}
									<th class="py-2.5 pl-4 font-medium">{agentName(ag)}</th>
								{/each}
								<th class="py-2.5 pl-4 font-medium">Total cost</th>
								<th class="py-2.5 pr-5 pl-4 font-medium">Tokens</th>
							</tr>
						</thead>
						<tbody class="tnum">
							{#each activeRows as p (p.bucket)}
								<tr class="border-b border-border/60 text-right text-muted-foreground last:border-b-0 hover:bg-accent/40">
									<td class="py-2.5 pl-5 text-left font-medium text-foreground">{fmtBucketShort(p.bucket, hourly)}</td>
									{#each chartAgents as ag (ag)}
										{@const cell = p.by_agent[ag]}
										<td class="py-2.5 pl-4">{cell ? fmtVal(metric === 'tokens' ? cell.tokens : cell.cost_usd) : '–'}</td>
									{/each}
									<td class="py-2.5 pl-4 font-medium text-foreground">{fmtUsd(p.cost_usd)}</td>
									<td class="py-2.5 pr-5 pl-4">{fmtTokens(p.tokens)}</td>
								</tr>
							{:else}
								<tr><td colspan={chartAgents.length + 3} class="py-8 text-center text-muted-foreground">No activity in this window.</td></tr>
							{/each}
						</tbody>
					</table>
				{:else if breakdown === 'repo'}
					{@const peak = Math.max(...sortedRepos.map((r) => (metric === 'tokens' ? r.tokens : r.cost_usd)), 1)}
					<table class="w-full text-[13px]">
						<thead>
							<tr class="border-b text-right text-xs text-muted-foreground">
								<th class="py-2.5 pr-3 pl-5 text-left font-medium">#</th>
								<th class="w-full py-2.5 text-left font-medium">Repository</th>
								<th class="py-2.5 pl-4 font-medium">Models</th>
								<th class="py-2.5 pl-4 font-medium">Runs</th>
								<th class="py-2.5 pl-4 font-medium">Cost</th>
								<th class="hidden py-2.5 pl-4 font-medium sm:table-cell">Share</th>
								<th class="py-2.5 pr-5 pl-4 font-medium">Tokens</th>
							</tr>
						</thead>
						<tbody class="tnum">
							{#each sortedRepos as r, i (r.repo)}
								{@const val = metric === 'tokens' ? r.tokens : r.cost_usd}
								{@const base = metric === 'tokens' ? data.totals.tokens : data.totals.cost_usd}
								<tr class="border-b border-border/60 text-right whitespace-nowrap text-muted-foreground last:border-b-0 hover:bg-accent/40">
									<td class="py-2.5 pr-3 pl-5 text-left text-xs text-faint">{i + 1}</td>
									<td class="py-2.5 text-left">
										<div class="font-mono text-[12.5px] font-medium text-foreground">{repoLabel(r.repo)}</div>
										{#if val > 0}
											<div class="mt-1.5 h-[3px] max-w-48 overflow-hidden rounded-full bg-border/60">
												<div class="h-full rounded-full bg-foreground" style="width: {Math.max(3, (val / peak) * 100)}%"></div>
											</div>
										{/if}
									</td>
									<td class="py-2.5 pl-4">{r.models}</td>
									<td class="py-2.5 pl-4">{r.runs.toLocaleString()}</td>
									<td class="py-2.5 pl-4 font-medium text-foreground">{fmtUsd(r.cost_usd)}</td>
									<td class="hidden py-2.5 pl-4 sm:table-cell">{base > 0 ? fmtPct(val / base) : '0%'}</td>
									<td class="py-2.5 pr-5 pl-4">{fmtTokens(r.tokens)}</td>
								</tr>
							{:else}
								<tr><td colspan={7} class="py-8 text-center text-muted-foreground">No repository activity in this window.</td></tr>
							{/each}
						</tbody>
					</table>
				{:else}
					{@const peak = Math.max(...sortedMachines.map((m) => (metric === 'tokens' ? m.tokens : m.cost_usd)), 1)}
					<table class="w-full text-[13px]">
						<thead>
							<tr class="border-b text-right text-xs text-muted-foreground">
								<th class="py-2.5 pr-3 pl-5 text-left font-medium">#</th>
								<th class="w-full py-2.5 text-left font-medium">Machine</th>
								<th class="py-2.5 pl-4 font-medium">Agents</th>
								<th class="py-2.5 pl-4 font-medium">Runs</th>
								<th class="py-2.5 pl-4 font-medium">Cost</th>
								<th class="hidden py-2.5 pl-4 font-medium sm:table-cell">Share</th>
								<th class="py-2.5 pr-5 pl-4 font-medium">Tokens</th>
							</tr>
						</thead>
						<tbody class="tnum">
							{#each sortedMachines as m, i (m.worker_id)}
								{@const val = metric === 'tokens' ? m.tokens : m.cost_usd}
								{@const base = metric === 'tokens' ? data.totals.tokens : data.totals.cost_usd}
								<tr class="border-b border-border/60 text-right whitespace-nowrap text-muted-foreground last:border-b-0 hover:bg-accent/40">
									<td class="py-2.5 pr-3 pl-5 text-left text-xs text-faint">{i + 1}</td>
									<td class="py-2.5 text-left">
										<div class="flex items-center gap-2 font-medium text-foreground">
											<StatusDot status={m.online ? 'online' : 'offline'} />
											<span>{m.display_name}</span>
										</div>
										{#if val > 0}
											<div class="mt-1.5 h-[3px] max-w-48 overflow-hidden rounded-full bg-border/60">
												<div class="h-full rounded-full bg-foreground" style="width: {Math.max(3, (val / peak) * 100)}%"></div>
											</div>
										{/if}
									</td>
									<td class="py-2.5 pl-4">
										<span class="inline-flex items-center justify-end gap-1.5">
											{#each m.agents as ag (ag)}<AgentIcon agent={ag} />{/each}
										</span>
									</td>
									<td class="py-2.5 pl-4">{m.runs.toLocaleString()}</td>
									<td class="py-2.5 pl-4 font-medium text-foreground">{fmtUsd(m.cost_usd)}</td>
									<td class="hidden py-2.5 pl-4 sm:table-cell">{base > 0 ? fmtPct(val / base) : '0%'}</td>
									<td class="py-2.5 pr-5 pl-4">{fmtTokens(m.tokens)}</td>
								</tr>
							{:else}
								<tr><td colspan={7} class="py-8 text-center text-muted-foreground">No machine activity in this window.</td></tr>
							{/each}
						</tbody>
					</table>
				{/if}
			</div>
		</section>
	{/if}
</section>

<!-- Model Drill-Down Modal -->
{#if inspectModel && modalChart}
	{@const hit = cacheHitRate(inspectModel.input_tokens, inspectModel.cache_read_tokens, inspectModel.cache_write_tokens)}
	{@const perM = costPerMillion(inspectModel.cost_usd, inspectModel.tokens, inspectModel.unpriced)}
	{@const costSegs = inspectModel.unpriced
		? []
		: [
				{ label: 'Output', value: inspectModel.category_cost.output, color: ink(100) },
				{ label: 'Cache write', value: inspectModel.category_cost.cache_write, color: ink(74) },
				{ label: 'Input', value: inspectModel.category_cost.input, color: ink(58) },
				{ label: 'Cache read', value: inspectModel.category_cost.cache_read, color: ink(30) },
				{ label: 'Unsplit', value: inspectModel.category_cost.unsplit >= 0.005 ? inspectModel.category_cost.unsplit : 0, color: ink(44) }
			].filter((s) => s.value > 0)}
	{@const tokSegs = [
		{ label: 'Cache read', value: inspectModel.cache_read_tokens, color: ink(30) },
		{ label: 'Input', value: inspectModel.input_tokens, color: ink(58) },
		{ label: 'Cache write', value: inspectModel.cache_write_tokens, color: ink(74) },
		{ label: 'Output', value: inspectModel.output_tokens, color: ink(100) }
	].filter((s) => s.value > 0)}
	<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
	<div class="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4 backdrop-blur-[2px]" onclick={() => (inspectModel = null)}>
		<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
		<div class="flex max-h-[88dvh] w-full max-w-2xl flex-col overflow-hidden rounded-2xl border bg-card shadow-2xl" onclick={(e) => e.stopPropagation()} role="dialog" tabindex="-1" aria-modal="true" aria-label={inspectModel.model}>
			<div class="flex items-start justify-between gap-3 border-b px-5 py-4">
				<div>
					<div class="flex items-center gap-2 text-[15px] font-semibold">
						<AgentIcon agent={inspectModel.agent} class="size-4" />
						<span class="font-mono">{inspectModel.model}</span>
					</div>
					<p class="tnum mt-0.5 text-xs text-muted-foreground">
						{agentName(inspectModel.agent)} · {inspectModel.runs.toLocaleString()} {inspectModel.runs === 1 ? 'run' : 'runs'}
						{inspectModel.unpriced ? ' · Unpriced' : ` · ${fmtPct(inspectModel.cost_share)} of total cost`}
					</p>
				</div>
				<button type="button" onclick={() => (inspectModel = null)} class="grid size-7 place-items-center rounded-md text-muted-foreground hover:bg-accent hover:text-foreground" aria-label="Close">
					<X class="size-4" />
				</button>
			</div>

			<div class="flex flex-col gap-5 overflow-y-auto p-5">
				<dl class="tnum grid grid-cols-2 gap-3 sm:grid-cols-4">
					<div class="rounded-xl border bg-background px-3.5 py-2.5">
						<dt class="text-[11.5px] text-muted-foreground">Cost</dt>
						<dd class="mt-0.5 text-[20px] font-semibold">{inspectModel.unpriced ? 'Unpriced' : fmtUsd(inspectModel.cost_usd)}</dd>
					</div>
					<div class="rounded-xl border bg-background px-3.5 py-2.5">
						<dt class="text-[11.5px] text-muted-foreground">Tokens</dt>
						<dd class="mt-0.5 text-[20px] font-semibold">{fmtTokens(inspectModel.tokens)}</dd>
					</div>
					<div class="rounded-xl border bg-background px-3.5 py-2.5">
						<dt class="text-[11.5px] text-muted-foreground">Per 1M tokens</dt>
						<dd class="mt-0.5 text-[20px] font-semibold">{perM === null ? '–' : fmtUsd(perM)}</dd>
					</div>
					<div class="rounded-xl border bg-background px-3.5 py-2.5">
						<dt class="text-[11.5px] text-muted-foreground">Cache hit</dt>
						<dd class="mt-0.5 text-[20px] font-semibold">{hit === null ? '–' : fmtPct(hit)}</dd>
					</div>
				</dl>

				<div>
					<div class="mb-2 text-[13px] font-semibold">{hourly ? 'Hourly' : 'Daily'} {modalChart.useTokens ? 'tokens' : 'cost'}</div>
					<div class="flex gap-2">
						<div class="tnum relative h-[172px] w-12 shrink-0" aria-hidden="true">
							{#each modalChart.ticks as tick (tick)}
								<span class="absolute right-0 -translate-y-1/2 text-[11px] text-faint" style:top="{(modalChart.toY(tick) / MODAL_H) * 100}%">
									{tick === 0 ? '0' : modalChart.useTokens ? fmtTokens(tick) : fmtUsd(tick)}
								</span>
							{/each}
						</div>
						<!-- svelte-ignore a11y_no_static_element_interactions -->
						<div
							class="relative h-[172px] flex-1 cursor-crosshair select-none"
							onmousemove={(e) => onChartMove(e, modalChart.pts.length, (i) => (modalHoverIdx = i))}
							onmouseleave={() => (modalHoverIdx = null)}
						>
							<svg viewBox="0 0 {CHART_W} {MODAL_H}" preserveAspectRatio="none" class="block size-full overflow-visible">
								{#each modalChart.ticks as tick (tick)}
									<line x1="0" x2={CHART_W} y1={modalChart.toY(tick)} y2={modalChart.toY(tick)} stroke="var(--border)" stroke-width="1" vector-effect="non-scaling-stroke" />
								{/each}
								{#if modalChart.area}<path d={modalChart.area} fill={modalChart.color} fill-opacity="0.14" />{/if}
								{#if modalChart.line}<path d={modalChart.line} fill="none" stroke={modalChart.color} stroke-width="2" vector-effect="non-scaling-stroke" />{/if}
								{#if modalHoverIdx !== null && modalChart.pts[modalHoverIdx]}
									{@const hx = modalHoverIdx * modalChart.stepX}
									<line x1={hx} x2={hx} y1={CHART_TOP} y2={MODAL_BOT} stroke="var(--faint)" stroke-width="1" stroke-dasharray="3 3" vector-effect="non-scaling-stroke" />
								{/if}
							</svg>
							{#if modalHoverIdx !== null && modalChart.pts[modalHoverIdx]}
								{@const pt = modalChart.pts[modalHoverIdx]}
								{@const pctLeft = modalChart.pts.length > 1 ? (modalHoverIdx / (modalChart.pts.length - 1)) * 100 : 0}
								<div class="tnum pointer-events-none absolute top-1 z-20 rounded-lg border bg-popover px-2.5 py-1.5 text-xs shadow-md" style:left={pctLeft > 65 ? undefined : `calc(${pctLeft}% + 10px)`} style:right={pctLeft > 65 ? `calc(${100 - pctLeft}% + 10px)` : undefined}>
									<div class="font-semibold">{fmtBucketShort(pt.bucket, hourly)}</div>
									<div class="text-muted-foreground">{modalChart.useTokens ? fmtTokens(pt.tokens) : fmtUsd(pt.cost_usd)}</div>
								</div>
							{/if}
						</div>
					</div>
				</div>

				<div class="grid gap-4 sm:grid-cols-2">
					{#if costSegs.length > 0}
						{@const ct = costSegs.reduce((s, x) => s + x.value, 0)}
						<div class="flex flex-col gap-2">
							<div class="text-[13px] font-semibold">Cost by type</div>
							<div class="flex h-2 gap-0.5 overflow-hidden rounded-full">
								{#each costSegs as seg (seg.label)}<div class="h-full min-w-1" style="flex: {seg.value} 1 0; background: {seg.color}"></div>{/each}
							</div>
							<ul class="flex flex-wrap gap-x-3 gap-y-1 text-xs">
								{#each costSegs as seg (seg.label)}
									<li class="inline-flex items-center gap-1.5"><span class="size-2 rounded-xs" style:background={seg.color}></span><span class="text-muted-foreground">{seg.label}</span><span class="tnum font-medium">{fmtUsd(seg.value)}</span><span class="tnum text-[11px] text-faint">{fmtPct(seg.value / ct)}</span></li>
								{/each}
							</ul>
						</div>
					{/if}
					{#if tokSegs.length > 0}
						{@const tt = tokSegs.reduce((s, x) => s + x.value, 0)}
						<div class="flex flex-col gap-2">
							<div class="text-[13px] font-semibold">Tokens by type</div>
							<div class="flex h-2 gap-0.5 overflow-hidden rounded-full">
								{#each tokSegs as seg (seg.label)}<div class="h-full min-w-1" style="flex: {seg.value} 1 0; background: {seg.color}"></div>{/each}
							</div>
							<ul class="flex flex-wrap gap-x-3 gap-y-1 text-xs">
								{#each tokSegs as seg (seg.label)}
									<li class="inline-flex items-center gap-1.5"><span class="size-2 rounded-xs" style:background={seg.color}></span><span class="text-muted-foreground">{seg.label}</span><span class="tnum font-medium">{fmtTokens(seg.value)}</span><span class="tnum text-[11px] text-faint">{fmtPct(seg.value / tt)}</span></li>
								{/each}
							</ul>
						</div>
					{/if}
				</div>
			</div>

			<div class="flex items-center justify-between gap-3 border-t bg-background/60 px-5 py-3">
				<span class="text-xs text-muted-foreground">
					{#if inspectModel.unpriced}
						{fmtTokens(inspectModel.tokens)} tokens have no rate set yet.
					{:else if inspectModel.cache_savings_usd > 0}
						Saved {fmtUsd(inspectModel.cache_savings_usd)} via prompt caching in this window.
					{:else}
						Rate: {inspectModel.rate ? `${fmtUsd(inspectModel.rate.input_per_m)} in / ${fmtUsd(inspectModel.rate.output_per_m)} out per 1M` : 'provider reported'}
					{/if}
				</span>
				<div class="flex gap-2">
					<Button variant="outline" size="sm" onclick={() => openPricesModal(inspectModel!.model)}>{inspectModel.unpriced ? 'Set price' : 'Edit price'}</Button>
					<Button size="sm" onclick={() => (inspectModel = null)}>Done</Button>
				</div>
			</div>
		</div>
	</div>
{/if}

<!-- Custom Model Prices Modal -->
{#if pricesOpen}
	<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
	<div class="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4 backdrop-blur-[2px]" onclick={() => (pricesOpen = false)}>
		<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
		<div class="flex max-h-[88dvh] w-full max-w-xl flex-col overflow-hidden rounded-2xl border bg-card shadow-2xl" onclick={(e) => e.stopPropagation()} role="dialog" tabindex="-1" aria-modal="true" aria-label="Model prices">
			<div class="flex items-start justify-between gap-3 border-b px-5 py-4">
				<div>
					<h3 class="text-[15px] font-semibold">Model prices (USD per 1M tokens)</h3>
					<p class="mt-0.5 text-xs text-muted-foreground">Override API-equivalent rates or price local / custom models for this org.</p>
				</div>
				<button type="button" onclick={() => (pricesOpen = false)} class="grid size-7 place-items-center rounded-md text-muted-foreground hover:bg-accent hover:text-foreground" aria-label="Close">
					<X class="size-4" />
				</button>
			</div>

			<div class="flex flex-col gap-3 overflow-y-auto p-5">
				<div class="grid grid-cols-[1.5fr_1fr_1fr_1fr] gap-2 border-b pb-2 text-[11.5px] font-medium text-muted-foreground">
					<span>Model</span><span>Input $/1M</span><span>Cache read</span><span>Output $/1M</span>
				</div>
				{#each Object.keys(priceDrafts).sort() as model (model)}
					{@const draft = priceDrafts[model]}
					<div class="grid grid-cols-[1.5fr_1fr_1fr_1fr] items-center gap-2 rounded-lg {highlightPriceModel === model ? 'bg-run-soft px-2 py-1.5 -mx-2' : ''}">
						<span class="truncate font-mono text-[12px]" title={model}>{model}</span>
						<input type="number" step="0.01" min="0" placeholder="unpriced" bind:value={draft.input} class="tnum h-8 w-full rounded-md border border-input bg-background px-2 text-xs" />
						<input type="number" step="0.01" min="0" placeholder="auto" bind:value={draft.cacheRead} class="tnum h-8 w-full rounded-md border border-input bg-background px-2 text-xs" />
						<input type="number" step="0.01" min="0" placeholder="unpriced" bind:value={draft.output} class="tnum h-8 w-full rounded-md border border-input bg-background px-2 text-xs" />
					</div>
				{:else}
					<p class="py-4 text-center text-xs text-muted-foreground">No models recorded yet. Add one below.</p>
				{/each}

				<div class="mt-2 flex gap-2 border-t pt-3">
					<input
						type="text"
						bind:value={newPriceModel}
						placeholder="Add model id (e.g. ollama/qwen3-coder:32b)"
						class="h-8 flex-1 rounded-md border border-input bg-background px-2.5 font-mono text-xs"
						onkeydown={(e) => { if (e.key === 'Enter') { e.preventDefault(); addPriceRow(); } }}
					/>
					<Button variant="outline" size="sm" class="h-8 text-xs" onclick={addPriceRow}>Add</Button>
				</div>
			</div>

			<div class="flex items-center justify-between gap-2 border-t bg-background/60 px-5 py-3">
				<Button variant="outline" size="sm" onclick={resetAllPrices} disabled={savingPrices}>Reset defaults</Button>
				<div class="flex gap-2">
					<Button variant="outline" size="sm" onclick={() => (pricesOpen = false)}>Cancel</Button>
					<Button size="sm" onclick={savePrices} disabled={savingPrices}>{savingPrices ? 'Saving…' : 'Apply prices'}</Button>
				</div>
			</div>
		</div>
	</div>
{/if}
