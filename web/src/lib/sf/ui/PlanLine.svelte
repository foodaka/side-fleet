<script lang="ts">
	// The Machines page's plan sentence and, for an owner on a control plane with Stripe set up,
	// Upgrade to Pro or Manage billing. Without Stripe it is the sentence alone.
	import { onMount } from 'svelte';
	import { toast } from 'svelte-sonner';
	import { Button } from '#lib/components/ui/button';
	import { plural } from '#lib/sf/format';
	import { fleet } from '#lib/sf/state.svelte';
	import { billingActions, getBilling, openPortal, returnedFromCheckout, startCheckout, THANKS, type Billing } from '#lib/sf/billing';

	const limits = $derived(fleet.org?.limits);
	/** Look again when the org or its plan changes (the webhook landed). Members never ask. */
	const key = $derived(fleet.org?.limits && fleet.isOwner ? `${fleet.org.id}:${fleet.org.plan}` : '');
	let billing = $state<{ key: string; b: Billing | null } | null>(null);
	const actions = $derived(billingActions(billing?.key === key ? billing.b : null, fleet.isOwner));
	let going = $state(false);

	$effect(() => {
		const k = key;
		if (!k) return;
		getBilling()
			.then((b) => (billing = { key: k, b }))
			.catch(() => (billing = { key: k, b: null }));
	});

	async function go(make: () => Promise<{ url: string }>, what: string) {
		going = true;
		try {
			const { url } = await make();
			// The browser goes there: only ever an https page.
			if (!url.startsWith('https://')) throw new Error('The control plane returned an unexpected address.');
			location.href = url;
		} catch (e) {
			going = false;
			toast.error(`Could not open ${what}`, { description: (e as Error).message });
		}
	}

	onMount(() => {
		if (!returnedFromCheckout(location.hash)) return;
		history.replaceState(history.state, '', '#/machines');
		toast(THANKS);
		// The webhook usually lands within seconds: look every two, for up to twenty.
		let tries = 0;
		const timer = setInterval(() => {
			if (++tries > 10 || (fleet.org && fleet.org.plan !== 'free')) return clearInterval(timer);
			void fleet.refresh();
		}, 2000);
		return () => clearInterval(timer);
	});
</script>

{#if limits && fleet.org}
	<p class="mt-0.5 text-xs text-muted-foreground">
		{fleet.org.name} is on the {fleet.org.plan} plan: {fleet.workers.filter((w) => !w.guest).length} of {plural(limits.machines, 'machine')}, up to {plural(limits.parallel_runs, 'task')} queued or running at once.
	</p>
	{#if actions.upgrade || actions.manage}
		<div class="mt-2 flex flex-wrap gap-2">
			{#if actions.upgrade}
				<Button size="sm" class="h-7 rounded-full text-xs" disabled={going} onclick={() => go(startCheckout, 'checkout')}>Upgrade to Pro</Button>
			{/if}
			{#if actions.manage}
				<Button size="sm" variant="outline" class="h-7 rounded-full text-xs" disabled={going} onclick={() => go(openPortal, 'billing')}>Manage billing</Button>
			{/if}
		</div>
	{/if}
{/if}
