<script lang="ts">
	// Sign an agent in on one of your machines: the machine runs the agent's own sign-in and
	// relays it here. The link opens in a new tab; a code the sign-in page shows goes back to
	// the machine. Neither is logged or kept once the dialog closes.
	import * as Dialog from '#lib/components/ui/dialog';
	import { Button } from '#lib/components/ui/button';
	import { Input } from '#lib/components/ui/input';
	import ExternalLink from '@lucide/svelte/icons/external-link';
	import { api } from '../api';
	import { agentName } from '../format';
	import { fleet } from '../state.svelte';
	import { SIGN_IN_COMMAND, signInDialog } from '../signin.svelte';
	import type { SignInState, SignInTarget } from '../types';
	import CopyButton from './CopyButton.svelte';
	import StatusDot from './StatusDot.svelte';

	let current = $state<SignInState | null>(null);
	let error = $state('');
	let code = $state('');
	let sending = $state(false);
	let timer: ReturnType<typeof setInterval> | undefined;
	/** The target the running poll belongs to, so a closed dialog's poll stops writing. */
	let running: SignInTarget | null = null;

	const target = $derived(signInDialog.target);
	const open = $derived(!!target);
	const name = $derived(target ? agentName(target.agent) : '');
	const finished = $derived(current?.state === 'done' || current?.state === 'failed');

	$effect(() => {
		const t = target;
		if (t && t !== running) void start(t);
	});

	async function start(t: SignInTarget) {
		stop();
		running = t;
		current = null;
		error = '';
		code = '';
		try {
			const s = await api<SignInState>(`/v1/workers/${encodeURIComponent(t.worker_id)}/sign-in`, {
				method: 'POST',
				body: JSON.stringify({ agent: t.agent })
			});
			if (running !== t) return;
			current = s;
			timer = setInterval(() => void poll(t, s.id), 1000);
		} catch (e) {
			if (running !== t) return;
			error = (e as Error).message;
			signInDialog.dropTab(false);
		}
	}

	async function poll(t: SignInTarget, id: string) {
		try {
			const s = await api<SignInState>(`/v1/sign-ins/${id}`);
			if (running !== t) return;
			// The link goes to the tab opened on the click, once.
			if (s.link && !signInDialog.tabUsed && signInDialog.tab) {
				try {
					signInDialog.tab.location.href = s.link;
					signInDialog.tabUsed = true;
				} catch {
					signInDialog.tab = null;
				}
			}
			current = s;
			if (s.state === 'done' || s.state === 'failed') {
				clearInterval(timer);
				timer = undefined;
				if (s.state === 'done') void fleet.refresh();
				signInDialog.dropTab(true);
			}
		} catch (e) {
			if (running !== t) return;
			error = (e as Error).message;
		}
	}

	function stop() {
		clearInterval(timer);
		timer = undefined;
	}

	async function sendCode(e: SubmitEvent) {
		e.preventDefault();
		if (!current || !code.trim()) return;
		sending = true;
		try {
			current = await api<SignInState>(`/v1/sign-ins/${current.id}/code`, { method: 'POST', body: JSON.stringify({ code: code.trim() }) });
			code = '';
		} catch (err) {
			error = (err as Error).message;
		} finally {
			sending = false;
		}
	}

	function retry() {
		const t = target;
		if (!t) return;
		// A fresh tab, opened on this click so the browser allows it.
		signInDialog.dropTab(false);
		signInDialog.open({ ...t });
	}

	function close() {
		const s = current;
		stop();
		if (s && !(s.state === 'done' || s.state === 'failed')) void api(`/v1/sign-ins/${s.id}/cancel`, { method: 'POST' }).catch(() => {});
		signInDialog.dropTab(true);
		// Nothing about the sign-in is kept.
		running = null;
		current = null;
		code = '';
		error = '';
		signInDialog.target = null;
	}

	const resumed = $derived(current?.resumed ?? 0);
	const resumedText = $derived(resumed === 0 ? 'no tasks were waiting' : resumed === 1 ? '1 task resumed' : `${resumed} tasks resumed`);
</script>

<Dialog.Root {open} onOpenChange={(v) => { if (!v) close(); }}>
	<Dialog.Content class="sm:max-w-[30rem]">
		{#if target}
			<Dialog.Header>
				<Dialog.Title>Sign in to {name} on {target.machine}</Dialog.Title>
				<Dialog.Description>{target.machine} runs {name}'s own sign-in and passes it here. Sidefleet never sees or stores the credentials.</Dialog.Description>
			</Dialog.Header>

			<div class="flex flex-col gap-3 text-[13.5px]" role="status" aria-live="polite">
				{#if error}
					<p class="rounded-lg bg-err-soft px-3 py-2 text-err-ink">{error}</p>
				{:else if !current || current.state === 'waiting' || current.state === 'starting'}
					<p class="flex items-center gap-2 text-muted-foreground"><StatusDot status="queued" class="pulse-run" />Waiting for {target.machine} to start the sign-in…</p>
				{:else if current.state === 'link' || current.state === 'needs_code' || current.state === 'working'}
					{#if current.link}
						<p>
							{#if signInDialog.tabUsed}The sign-in page opened in a new tab. Sign in there.{:else}Open the sign-in page and sign in there.{/if}
						</p>
						<Button variant="outline" class="h-9 self-start rounded-full" href={current.link} target="_blank" rel="noopener noreferrer">
							<ExternalLink class="size-4" />Open the sign-in page
						</Button>
					{/if}
					{#if current.user_code}
						<div class="rounded-xl border bg-card px-4 py-3">
							<p class="text-[12.5px] text-muted-foreground">Enter this code on the sign-in page</p>
							<p class="mt-1 font-mono text-[22px] font-semibold tracking-[0.12em]">{current.user_code}</p>
						</div>
					{/if}
					{#if current.state === 'needs_code'}
						<form class="flex flex-col gap-2" onsubmit={sendCode}>
							<label for="sign-in-code" class="text-[12.5px] text-muted-foreground">Paste the code the sign-in page shows</label>
							<div class="flex gap-2">
								<Input id="sign-in-code" bind:value={code} autocomplete="off" spellcheck={false} class="h-9 flex-1 font-mono" />
								<Button type="submit" class="h-9 rounded-full" disabled={sending || !code.trim()}>{sending ? 'Sending…' : 'Send'}</Button>
							</div>
						</form>
					{:else if current.state === 'working'}
						<p class="flex items-center gap-2 text-muted-foreground"><StatusDot status="running" class="pulse-run" />Finishing the sign-in on {target.machine}…</p>
					{/if}
				{:else if current.state === 'done'}
					<p class="rounded-lg bg-ok-soft px-3 py-2 text-ok-ink">{name} on {target.machine} is signed in again · {resumedText}</p>
				{:else if current.state === 'failed'}
					<p class="rounded-lg bg-err-soft px-3 py-2 text-err-ink">{current.message ?? 'The sign-in didn’t finish.'}</p>
				{/if}

				<div class="flex flex-wrap items-center gap-2 border-t pt-3 text-[12.5px] text-muted-foreground">
					<span>Or run <code class="rounded bg-code px-1.5 py-0.5 font-mono text-[12px] text-foreground">{SIGN_IN_COMMAND[target.agent]}</code> on {target.machine}</span>
					<CopyButton text={() => SIGN_IN_COMMAND[target.agent]} class="bg-accent text-foreground hover:bg-accent/70" />
				</div>
			</div>

			<Dialog.Footer>
				{#if current?.state === 'failed' || error}
					<Button variant="outline" class="rounded-full" onclick={retry}>Try again</Button>
				{/if}
				<Button variant={finished ? 'default' : 'ghost'} class="rounded-full" onclick={close}>{finished ? 'Done' : 'Cancel'}</Button>
			</Dialog.Footer>
		{/if}
	</Dialog.Content>
</Dialog.Root>
