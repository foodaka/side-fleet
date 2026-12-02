<script lang="ts">
	// What you can do about a held tool call, the same in a task's thread and on Approvals:
	// Approve once, Always allow in this repo, Always allow for this agent, Deny (for a call a
	// policy held), or Approve and Deny (for "Ask me").
	import { toast } from 'svelte-sonner';
	import Check from '@lucide/svelte/icons/check';
	import X from '@lucide/svelte/icons/x';
	import { Button } from '#lib/components/ui/button';
	import { alwaysAllow } from '../control';
	import { fleet } from '../state.svelte';

	let {
		id,
		held,
		repo = true,
		agent = true,
		decide,
		onallowed
	}: {
		/** The approval. */
		id: string;
		/** A policy held it (rather than "Ask me"): "Always allow" is offered too. */
		held: boolean;
		/** Whether it was made in a repo / by a known agent, so a rule can be scoped to it. */
		repo?: boolean;
		agent?: boolean;
		/** Approve once (true) or deny (false). */
		decide: (approve: boolean) => Promise<void>;
		/** After an "Always allow": the approval as it is now. */
		onallowed?: (status: string, decidedBy: string | null) => void;
	} = $props();

	let busy = $state<'approve' | 'deny' | 'repo' | 'agent' | null>(null);

	async function choose(approve: boolean) {
		if (busy) return;
		busy = approve ? 'approve' : 'deny';
		try {
			await decide(approve);
		} catch (e) {
			toast.error(approve ? 'Could not approve' : 'Could not deny', { description: (e as Error).message });
		}
		busy = null;
	}

	/** Approve once and add a narrow rule so the same call isn't asked about again. */
	async function always(scope: 'repo' | 'agent') {
		if (busy) return;
		busy = scope;
		try {
			const r = await alwaysAllow(id, scope);
			onallowed?.(r.approval.status, r.approval.decided_by);
			toast.success(scope === 'repo' ? 'Allowed, and from now on in this repo' : 'Allowed, and from now on for this agent', {
				description: `Added the rule “${r.policy.name}”. It's in the audit log, and you can remove it under Control plane, Policies.`
			});
			void fleet.refresh();
		} catch (e) {
			toast.error('Could not allow it', { description: (e as Error).message });
		}
		busy = null;
	}
</script>

{#if held}
	<Button size="sm" class="h-9 rounded-full px-4 max-sm:flex-1" disabled={!!busy} onclick={() => choose(true)}>
		<Check class="size-4" />{busy === 'approve' ? 'Approving…' : 'Approve once'}
	</Button>
	<!-- Only org owners add a rule for a whole repo; the agent's owner can add one for their agent. -->
	{#if repo && fleet.isOwner}
		<Button size="sm" variant="outline" class="h-9 rounded-full px-3.5 max-sm:flex-1" disabled={!!busy} onclick={() => always('repo')}>
			{busy === 'repo' ? 'Allowing…' : 'Always allow in this repo'}
		</Button>
	{/if}
	{#if agent}
		<Button size="sm" variant="outline" class="h-9 rounded-full px-3.5 max-sm:flex-1" disabled={!!busy} onclick={() => always('agent')}>
			{busy === 'agent' ? 'Allowing…' : 'Always allow for this agent'}
		</Button>
	{/if}
	<Button size="sm" variant="ghost" class="h-9 rounded-full px-3.5 text-err-ink max-sm:flex-1" disabled={!!busy} onclick={() => choose(false)}>
		<X class="size-4" />{busy === 'deny' ? 'Denying…' : 'Deny'}
	</Button>
{:else}
	<Button size="sm" class="h-9 min-w-24 rounded-full px-4 max-sm:flex-1" disabled={!!busy} onclick={() => choose(true)}>
		<Check class="size-4" />{busy === 'approve' ? 'Approving…' : 'Approve'}
	</Button>
	<Button size="sm" variant="outline" class="h-9 min-w-24 rounded-full px-4 max-sm:flex-1" disabled={!!busy} onclick={() => choose(false)}>
		<X class="size-4" />{busy === 'deny' ? 'Denying…' : 'Deny'}
	</Button>
{/if}
