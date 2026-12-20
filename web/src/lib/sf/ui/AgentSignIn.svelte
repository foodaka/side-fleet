<script lang="ts">
	// Sign an agent in on one of your machines: the machine runs the agent's own sign-in and
	// relays it here. The link opens in a new tab; a code the sign-in page shows goes back to
	// the machine. Neither is logged or kept once the dialog closes.
	//
	// Claude Code also has a one-year sign-in: the machine runs `claude setup-token` the same way
	// and keeps the token it prints. That, and removing it, say what they do before starting.
	import * as Dialog from '#lib/components/ui/dialog';
	import { Button } from '#lib/components/ui/button';
	import { Input } from '#lib/components/ui/input';
	import ExternalLink from '@lucide/svelte/icons/external-link';
	import { api } from '../api';
	import { agentName } from '../format';
	import { fleet } from '../state.svelte';
	import { SETUP_TOKEN_COMMAND, SIGN_IN_COMMAND, claudeTokenOf, longDate, signInDialog, tokenEnds } from '../signin.svelte';
	import type { ClaudeToken, SignInMode, SignInState, SignInTarget } from '../types';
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
	const mode = $derived<SignInMode>(target?.mode ?? 'login');
	const name = $derived(target ? agentName(target.agent) : '');
	const machine = $derived(target?.machine ?? '');
	/** The one-year sign-in and removing it wait for the person to go ahead. */
	const asking = $derived(mode !== 'login' && !signInDialog.confirmed);
	const finished = $derived(current?.state === 'done' || current?.state === 'failed');
	const manual = $derived(mode === 'long_lived' ? SETUP_TOKEN_COMMAND : target ? SIGN_IN_COMMAND[target.agent] : '');

	/** The one-year token the machine had when the dialog opened (removing it doesn't change what's said about it). */
	let token = $state<ClaudeToken | null>(null);
	let tokenFor: SignInTarget | null = null;
	$effect(() => {
		const t = target;
		if (t === tokenFor) return;
		tokenFor = t;
		token = t?.agent === 'claude' ? claudeTokenOf(fleet.workers.find((w) => w.id === t.worker_id)) : null;
	});
	const tokenEnd = $derived(tokenEnds(token?.saved_at));
	const savedBy = $derived(token?.by ? ` by @${token.by}` : '');
	const savedOn = $derived(token?.saved_at ? ` on ${longDate(new Date(token.saved_at))}` : '');

	$effect(() => {
		const t = target;
		if (t && t !== running && ((t.mode ?? 'login') === 'login' || signInDialog.confirmed)) void start(t);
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
				body: JSON.stringify({ agent: t.agent, mode: t.mode ?? 'login' })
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

	/** Start over, or switch to another kind of sign-in, from a click (so a new tab is allowed). */
	function again(next: SignInMode = mode) {
		const t = target;
		if (!t) return;
		const retry = next === mode;
		signInDialog.dropTab(false);
		signInDialog.open({ ...t, mode: next });
		// Asked once already: trying again goes straight ahead.
		if (retry && next !== 'login') signInDialog.begin();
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
		signInDialog.confirmed = false;
	}

	const resumed = $derived(current?.resumed ?? 0);
	const resumedText = $derived(resumed === 0 ? 'no tasks were waiting' : resumed === 1 ? '1 task resumed' : `${resumed} tasks resumed`);
	const title = $derived(
		mode === 'long_lived' ? `Keep ${name} signed in on ${machine}` : mode === 'sign_out' ? `Remove the one-year sign-in from ${machine}?` : `Sign in to ${name} on ${machine}`
	);
	/** About a year from when it was made: shown once a one-year sign-in is done. */
	const madeUntil = $derived(current?.state === 'done' ? tokenEnds(new Date(fleet.now).toISOString()) : null);
</script>

<Dialog.Root {open} onOpenChange={(v) => { if (!v) close(); }}>
	<Dialog.Content class="sm:max-w-[30rem]">
		{#if target}
			<Dialog.Header>
				<Dialog.Title>{title}</Dialog.Title>
				<Dialog.Description>
					{#if mode === 'long_lived'}
						Sign in once, and {machine} gets a token that keeps {name} signed in for a year, with no sign-in to renew in between.
					{:else if mode === 'sign_out'}
						{name} on {machine} stops using the token saved{savedBy}{savedOn}.
					{:else}
						{machine} runs {name}'s own sign-in and passes it here. Sidefleet never sees or stores the credentials.
					{/if}
				</Dialog.Description>
			</Dialog.Header>

			<div class="flex flex-col gap-3 text-[13.5px]" role="status" aria-live="polite">
				{#if asking && mode === 'long_lived'}
					<ul class="flex list-disc flex-col gap-2 pl-5 marker:text-muted-foreground">
						<li>Tasks on {machine} run on the Claude account you sign in with, for a year.</li>
						<li>The token stays on {machine}, in its Sidefleet settings (<code class="rounded bg-code px-1 font-mono text-[12px]">worker.env</code>). Sidefleet's servers never see it.</li>
						<li>You can remove it from {machine} at any time. That doesn't cancel the token itself, which stays valid until it expires.</li>
						<li>{name}'s claude.ai connectors and Remote Control don't work with this kind of sign-in.</li>
					</ul>
					{#if token}
						<p class="text-muted-foreground">It replaces the one-year sign-in {machine} has now{savedOn ? `, saved${savedOn}` : ''}.</p>
					{/if}
				{:else if asking && mode === 'sign_out'}
					<ul class="flex list-disc flex-col gap-2 pl-5 marker:text-muted-foreground">
						<li>If {name} also has its own sign-in on {machine}, tasks carry on with that. If not, {machine} takes no {name} tasks until you sign in again.</li>
						<li>This only takes the token off {machine}. The token itself isn't cancelled and stays valid until {tokenEnd ? `about ${longDate(tokenEnd)}` : 'it expires'}.</li>
					</ul>
				{:else if error}
					<p class="rounded-lg bg-err-soft px-3 py-2 text-err-ink">{error}</p>
				{:else if mode === 'sign_out'}
					{#if !current || !finished}
						<p class="flex items-center gap-2 text-muted-foreground"><StatusDot status="running" class="pulse-run" />Removing it from {machine}…</p>
					{:else if current.state === 'done' && current.signed_in}
						<p class="rounded-lg bg-ok-soft px-3 py-2 text-ok-ink">Removed. {name} on {machine} uses its own sign-in now.</p>
					{:else if current.state === 'done'}
						<p class="rounded-lg bg-queue-soft px-3 py-2 text-queue-ink">Removed. {name} on {machine} is signed out now, so it takes no {name} tasks until you sign in again.</p>
					{:else}
						<p class="rounded-lg bg-err-soft px-3 py-2 text-err-ink">{current.message ?? 'The token wasn’t removed.'}</p>
					{/if}
				{:else if !current || current.state === 'waiting' || current.state === 'starting'}
					{#if mode === 'login' && token?.removable}
						<p class="text-muted-foreground">Once you're signed in, the one-year sign-in is taken off {machine}, and {name} uses this sign-in instead.</p>
					{/if}
					<p class="flex items-center gap-2 text-muted-foreground"><StatusDot status="queued" class="pulse-run" />Waiting for {machine} to start the sign-in…</p>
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
						<p class="flex items-center gap-2 text-muted-foreground"><StatusDot status="running" class="pulse-run" />Finishing the sign-in on {machine}…</p>
					{/if}
				{:else if current.state === 'done' && mode === 'long_lived'}
					<p class="rounded-lg bg-ok-soft px-3 py-2 text-ok-ink">{name} on {machine} stays signed in until about {madeUntil ? longDate(madeUntil) : 'a year from now'}{resumed ? ` · ${resumedText}` : ''}</p>
					<p class="text-[12.5px] text-muted-foreground">You can remove it from {machine}'s card on Machines.</p>
				{:else if current.state === 'done'}
					<p class="rounded-lg bg-ok-soft px-3 py-2 text-ok-ink">{name} on {machine} is signed in again · {resumedText}</p>
				{:else if current.state === 'failed'}
					<p class="rounded-lg bg-err-soft px-3 py-2 text-err-ink">{current.message ?? 'The sign-in didn’t finish.'}</p>
				{/if}

				{#if !asking && mode !== 'sign_out' && current?.state !== 'done'}
					<div class="flex flex-wrap items-center gap-2 border-t pt-3 text-[12.5px] text-muted-foreground">
						{#if mode === 'long_lived'}
							<span>Or run <code class="rounded bg-code px-1.5 py-0.5 font-mono text-[12px] text-foreground">{manual}</code> on {machine} and add the token to its <code class="font-mono">worker.env</code> as <code class="font-mono">CLAUDE_CODE_OAUTH_TOKEN</code></span>
						{:else}
							<span>Or run <code class="rounded bg-code px-1.5 py-0.5 font-mono text-[12px] text-foreground">{manual}</code> on {machine}</span>
						{/if}
						<CopyButton text={() => manual} class="bg-accent text-foreground hover:bg-accent/70" />
					</div>
				{/if}
			</div>

			<Dialog.Footer>
				{#if asking}
					<Button variant="ghost" class="rounded-full" onclick={close}>Cancel</Button>
					{#if mode === 'long_lived'}
						<Button class="rounded-full" onclick={() => signInDialog.begin()}>Continue to sign in</Button>
					{:else}
						<Button variant="destructive" class="rounded-full" onclick={() => signInDialog.begin()}>Remove from {machine}</Button>
					{/if}
				{:else}
					{#if current?.state === 'failed' || error}
						<Button variant="outline" class="rounded-full" onclick={() => again()}>Try again</Button>
					{:else if mode === 'sign_out' && current?.state === 'done' && current.signed_in === false}
						<Button variant="outline" class="rounded-full" onclick={() => again('login')}>Sign in to {name}</Button>
					{/if}
					<Button variant={finished ? 'default' : 'ghost'} class="rounded-full" onclick={close}>{finished ? 'Done' : 'Cancel'}</Button>
				{/if}
			</Dialog.Footer>
		{/if}
	</Dialog.Content>
</Dialog.Root>
