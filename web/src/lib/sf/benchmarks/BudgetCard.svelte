<script lang="ts">
	import { toast } from 'svelte-sonner';
	import Wallet from '@lucide/svelte/icons/wallet';
	import CheckCircle2 from '@lucide/svelte/icons/check-circle-2';
	import AlertTriangle from '@lucide/svelte/icons/alert-triangle';
	import RefreshCw from '@lucide/svelte/icons/refresh-cw';
	import ExternalLink from '@lucide/svelte/icons/external-link';
	import Loader2 from '@lucide/svelte/icons/loader-2';
	import XCircle from '@lucide/svelte/icons/x-circle';
	import { Button } from '#lib/components/ui/button';
	import { cancelBudget, confirmBudget, fmtMicros, recheckBudget } from '../benchmarks';
	import type { Budget } from '../types';

	let {
		budget,
		onupdated
	}: {
		budget: Budget;
		onupdated: (b: Budget) => void;
	} = $props();

	let busy = $state<'confirm' | 'cancel' | 'recheck' | null>(null);

	const pct = $derived(
		budget.cap_micros > 0 ? Math.min(100, Math.round((budget.spent_micros / budget.cap_micros) * 100)) : 0
	);

	const statusMeta = $derived.by(() => {
		switch (budget.status) {
			case 'preparing':
				return { label: 'Checking balance', tone: 'bg-muted text-muted-foreground' };
			case 'insufficient_balance':
				return { label: 'Low OpenRouter balance', tone: 'bg-amber-500/15 text-amber-700 dark:text-amber-300' };
			case 'awaiting_confirmation':
				return { label: 'Confirm to start', tone: 'bg-blue-500/15 text-blue-700 dark:text-blue-300' };
			case 'ready':
				return { label: 'Active', tone: 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300' };
			case 'completed':
				return { label: 'Completed', tone: 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300' };
			case 'exhausted':
				return { label: 'Cap exhausted', tone: 'bg-amber-500/15 text-amber-700 dark:text-amber-300' };
			case 'cancelled':
				return { label: 'Cancelled', tone: 'bg-muted text-muted-foreground' };
			case 'expired':
				return { label: 'Expired', tone: 'bg-muted text-muted-foreground' };
			default:
				return { label: 'Failed', tone: 'bg-destructive/15 text-destructive' };
		}
	});

	const canCancel = $derived(
		budget.status === 'preparing' ||
			budget.status === 'insufficient_balance' ||
			budget.status === 'awaiting_confirmation' ||
			budget.status === 'ready'
	);

	async function onConfirm() {
		busy = 'confirm';
		try {
			const updated = await confirmBudget(budget.id);
			onupdated(updated);
			toast.success('Budget confirmed — benchmark runs are starting');
		} catch (e) {
			toast.error('Could not confirm budget', { description: (e as Error).message });
		} finally {
			busy = null;
		}
	}

	async function onRecheck() {
		busy = 'recheck';
		try {
			const updated = await recheckBudget(budget.id);
			onupdated(updated);
			toast.info('Rechecking OpenRouter balance on worker…');
		} catch (e) {
			toast.error('Could not recheck balance', { description: (e as Error).message });
		} finally {
			busy = null;
		}
	}

	async function onCancel() {
		busy = 'cancel';
		try {
			const updated = await cancelBudget(budget.id);
			onupdated(updated);
			toast.info('Budget cancelled');
		} catch (e) {
			toast.error('Could not cancel budget', { description: (e as Error).message });
		} finally {
			busy = null;
		}
	}
</script>

<section class="flex flex-col gap-3 rounded-xl border bg-card p-4" data-testid="budget-card">
	<div class="flex flex-wrap items-center justify-between gap-2">
		<div class="flex items-center gap-2">
			<Wallet class="size-4 text-muted-foreground" />
			<span class="text-sm font-medium">OpenRouter budget</span>
			<span class="rounded-full px-2 py-0.5 text-[11px] font-medium {statusMeta.tone}">
				{statusMeta.label}
			</span>
		</div>
		<div class="tnum text-xs text-muted-foreground">
			Machine: <span class="font-medium text-foreground">{budget.worker_id}</span>
		</div>
	</div>

	<div class="grid grid-cols-2 gap-3 text-xs sm:grid-cols-4">
		<div>
			<div class="text-muted-foreground">Hard cap</div>
			<div class="tnum mt-0.5 text-sm font-semibold">{fmtMicros(budget.cap_micros)}</div>
		</div>
		<div>
			<div class="text-muted-foreground">Per-model cap</div>
			<div class="tnum mt-0.5 text-sm font-semibold">
				{fmtMicros(budget.entry_cap_micros)} × {budget.entry_slots_total}
			</div>
		</div>
		<div>
			<div class="text-muted-foreground">Billed spend</div>
			<div class="tnum mt-0.5 text-sm font-semibold">{fmtMicros(budget.spent_micros)}</div>
		</div>
		<div>
			<div class="text-muted-foreground">OpenRouter balance</div>
			<div class="tnum mt-0.5 text-sm font-semibold">
				{budget.openrouter_balance_micros != null ? fmtMicros(budget.openrouter_balance_micros) : 'Checking…'}
			</div>
		</div>
	</div>

	<div class="h-1.5 w-full overflow-hidden rounded-full bg-muted">
		<div
			class="h-full rounded-full transition-all {budget.status === 'exhausted' ? 'bg-amber-500' : 'bg-emerald-500'}"
			style="width: {pct}%"
		></div>
	</div>

	{#if budget.status === 'preparing'}
		<div class="flex items-center gap-2 text-xs text-muted-foreground">
			<Loader2 class="size-3.5 animate-spin" />
			<span>Checking OpenRouter credit balance and reserving local ceiling on {budget.worker_id}…</span>
		</div>
	{:else if budget.status === 'awaiting_confirmation'}
		<div class="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-blue-500/20 bg-blue-500/5 px-3 py-2 text-xs">
			<span>
				Each of the {budget.entry_slots_total} models gets its own scoped OpenRouter key capped at
				<strong>{fmtMicros(budget.entry_cap_micros)}</strong>. Confirm to start.
			</span>
			<div class="flex items-center gap-2">
				<Button size="sm" class="h-7 gap-1.5 text-xs" disabled={busy !== null} onclick={onConfirm}>
					{#if busy === 'confirm'}<Loader2 class="size-3.5 animate-spin" />{:else}<CheckCircle2 class="size-3.5" />{/if}
					Confirm & start
				</Button>
				<Button size="sm" variant="outline" class="h-7 text-xs" disabled={busy !== null} onclick={onCancel}>
					Cancel
				</Button>
			</div>
		</div>
	{:else if budget.status === 'insufficient_balance'}
		<div class="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-xs text-amber-800 dark:text-amber-300">
			<div class="flex items-start gap-2">
				<AlertTriangle class="mt-0.5 size-3.5 shrink-0" />
				<span>
					OpenRouter balance ({budget.openrouter_balance_micros != null ? fmtMicros(budget.openrouter_balance_micros) : '$0.00'}) is below the
					<strong>{fmtMicros(budget.cap_micros)}</strong> cap. Top up on OpenRouter, then recheck balance.
				</span>
			</div>
			<div class="flex items-center gap-2">
				<a
					href="https://openrouter.ai/settings/credits"
					target="_blank"
					rel="noopener noreferrer"
					class="inline-flex h-7 items-center gap-1 rounded-md border border-amber-500/40 bg-background px-2.5 text-xs font-medium text-foreground hover:bg-muted"
				>
					Top up on OpenRouter <ExternalLink class="size-3" />
				</a>
				<Button size="sm" variant="outline" class="h-7 gap-1 text-xs" disabled={busy !== null} onclick={onRecheck}>
					<RefreshCw class="size-3 {busy === 'recheck' ? 'animate-spin' : ''}" />
					Recheck balance
				</Button>
			</div>
		</div>
	{:else if budget.error}
		<div class="flex items-center gap-2 text-xs text-destructive">
			<XCircle class="size-3.5 shrink-0" />
			<span>{budget.error}</span>
		</div>
	{/if}

	{#if canCancel && budget.status !== 'awaiting_confirmation'}
		<div class="flex justify-end">
			<Button size="sm" variant="ghost" class="h-7 text-xs text-muted-foreground hover:text-destructive" disabled={busy !== null} onclick={onCancel}>
				Cancel budget
			</Button>
		</div>
	{/if}
</section>
