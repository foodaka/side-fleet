<script lang="ts">
	import { goto } from '$app/navigation';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu';
	import Bell from '@lucide/svelte/icons/bell';
	import { fleet } from '../state.svelte';
	import { inbox, inboxDetail, reasonTone } from '../inbox.svelte';
	import { ago, agentName, repoLabel } from '../format';
	import { canSignIn, codeSpans, signInDialog } from '../signin.svelte';
	import NotifyItem from './NotifyItem.svelte';
	import type { InboxItem } from '../types';

	// The bell, where the sidebar's "Needs you" isn't on show: the collapsed rail and phones.
	let { side = 'bottom', align = 'start', class: className = '' }: {
		side?: 'bottom' | 'right';
		align?: 'start' | 'end';
		class?: string;
	} = $props();

	let open = $state(false);
	const count = $derived(inbox.items.length + (fleet.updateNotice ? 1 : 0));

	function openTask(id: string, kind?: string) {
		open = false;
		inbox.open(id);
		// A machine's item opens Machines, where its banner is.
		void goto(kind === 'machine' ? '#/machines' : kind === 'budget' ? '#/benchmarks/' + id : '#/runs/' + id);
	}

	function openMachines() {
		open = false;
		fleet.clearUpdateNotice();
		void goto('#/machines');
	}

	function clearAll() {
		fleet.clearUpdateNotice();
		void inbox.clearAll();
	}

	function signIn(i: InboxItem) {
		const s = i.sign_in;
		if (!s?.worker_id) return;
		open = false;
		signInDialog.open({ worker_id: s.worker_id, machine: s.machine ?? s.worker_id, agent: s.agent });
	}
</script>

<DropdownMenu.Root bind:open>
	<DropdownMenu.Trigger
		class="mi-hover relative grid size-7 place-items-center rounded-md text-muted-foreground transition-colors hover:bg-sidebar-accent hover:text-foreground data-[state=open]:bg-sidebar-accent data-[state=open]:text-foreground {className}"
		aria-label={count ? `Needs you: ${count}` : 'Needs you: nothing'}
		title="Needs you"
	>
		<Bell size={14} />
		{#if count}
			<span class="tnum absolute -top-0.5 -right-0.5 grid h-3.5 min-w-3.5 place-items-center rounded-full {inbox.items.length ? 'bg-err' : 'bg-queue'} px-[3px] text-[9.5px] leading-none font-semibold text-white">
				{count > 99 ? '99+' : count}
			</span>
		{/if}
	</DropdownMenu.Trigger>
	<DropdownMenu.Content {side} {align} class="w-80 p-0">
		<div class="flex items-center justify-between gap-2 border-b px-3 py-2">
			<span class="text-[13px] font-medium">Needs you</span>
			{#if count}
				<button type="button" class="rounded px-1.5 py-0.5 text-xs text-muted-foreground hover:bg-accent hover:text-foreground" onclick={clearAll}>
					Clear all
				</button>
			{/if}
		</div>
		<div class="max-h-[min(60vh,420px)] overflow-y-auto p-1 [scrollbar-width:thin]">
			{#if fleet.updateNotice}
				<DropdownMenu.Item class="flex items-start gap-2.5 px-2 py-2" onclick={openMachines}>
					<span class="mt-[5px] size-2 shrink-0 rounded-full bg-queue" aria-hidden="true"></span>
					<span class="flex min-w-0 flex-1 flex-col gap-0.5">
						<span class="truncate text-[13px] text-foreground">{fleet.updateLabel}</span>
						<span class="truncate text-[11.5px] text-muted-foreground">Open Machines to update</span>
					</span>
				</DropdownMenu.Item>
			{/if}
			{#each inbox.items as i (i.id)}
				<DropdownMenu.Item class="flex items-start gap-2.5 px-2 py-2" onclick={() => openTask(i.id, i.kind)}>
					<span class="mt-[5px] size-2 shrink-0 rounded-full {reasonTone(i.reason)}" aria-hidden="true"></span>
					<span class="flex min-w-0 flex-1 flex-col gap-0.5">
						<span class="truncate text-[13px] text-foreground">{i.title}</span>
						{#if i.reason === 'signed_out' && i.detail}
							<!-- What to run, in full: it's the point. -->
							<span class="text-[11.5px] leading-snug text-muted-foreground">{#each codeSpans(i.detail) as piece, n (n)}{#if n % 2}<code class="font-mono text-foreground">{piece}</code>{:else}{piece}{/if}{/each}</span>
						{:else}
							<span class="truncate text-[11.5px] text-muted-foreground">
								{i.label}{#if i.detail}&nbsp;· {inboxDetail(i.detail)}{/if}
							</span>
						{/if}
						<span class="truncate font-mono text-[10.5px] text-faint">{repoLabel(i.repo)}</span>
					</span>
					<span class="tnum shrink-0 text-[11px] text-faint" title="Waiting since {new Date(i.since).toLocaleString()}">{ago(i.since, fleet.now)}</span>
				</DropdownMenu.Item>
				{#if i.reason === 'signed_out' && i.sign_in?.worker_id && canSignIn(i.sign_in.worker_id, i.sign_in.agent)}
					<DropdownMenu.Item class="ml-[18px] px-2 py-1.5 text-[12.5px] font-medium text-foreground" onclick={() => signIn(i)}>
						Sign in to {agentName(i.sign_in.agent)} on {i.sign_in.machine ?? i.sign_in.worker_id}
					</DropdownMenu.Item>
				{/if}
			{:else}
				{#if !fleet.updateNotice}
					<p class="px-3 py-6 text-center text-xs text-muted-foreground">
						{inbox.loaded ? 'Nothing needs you right now.' : 'Loading…'}
					</p>
				{/if}
			{/each}
		</div>
		<div class="border-t p-1">
			<NotifyItem />
		</div>
	</DropdownMenu.Content>
</DropdownMenu.Root>
