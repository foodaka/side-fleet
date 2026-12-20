<script lang="ts">
	import { page } from '$app/state';
	import { goto } from '$app/navigation';
	import { untrack } from 'svelte';
	import { toast } from 'svelte-sonner';
	import { Button } from '#lib/components/ui/button';
	import { Conversation, ConversationContent, ConversationScrollButton } from '#lib/components/ai-elements/conversation';
	import ArrowUp from '@lucide/svelte/icons/arrow-up';
	import GitBranch from '@lucide/svelte/icons/git-branch';
	import GitFork from '@lucide/svelte/icons/git-fork';
	import GitPullRequest from '@lucide/svelte/icons/git-pull-request';
	import Square from '@lucide/svelte/icons/square';
	import CircleStop from '@lucide/svelte/icons/circle-stop';
	import Paperclip from '@lucide/svelte/icons/paperclip';
	import { fleet } from '#lib/sf/state.svelte';
	import { api } from '#lib/sf/api';
	import type { AgentId, MergeMethod, PrOptions, ReviewSetting, Run } from '#lib/sf/types';
	import { AGENTS, agentName, defaultModel, duration, hasAgent, machineModels, modelValid, repoLabel, scheduled, startTime } from '#lib/sf/format';
	import { topic, writesTitles } from '#lib/sf/topic';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu';
	import Ellipsis from '@lucide/svelte/icons/ellipsis';
	import Pencil from '@lucide/svelte/icons/pencil';
	import RefreshCw from '@lucide/svelte/icons/refresh-cw';
	import { MAX_REVIEWS, isReviewEnabled, likelyReviewer, parseReviewCommand, reviewOffReason, reviewerBlocked, reviewerChoices, reviewerFor, toApiReview } from '#lib/sf/review';
	import { control } from '#lib/sf/control.svelte';
	import { projects } from '#lib/sf/projects.svelte';
	import { isSignedOut } from '#lib/sf/signin.svelte';
	import { Thread } from '#lib/sf/thread.svelte';
	import StatusPill from '#lib/sf/ui/StatusPill.svelte';
	import StatusDot from '#lib/sf/ui/StatusDot.svelte';
	import ReviewButton from '#lib/sf/ui/ReviewButton.svelte';
	import Switch from '#lib/sf/ui/Switch.svelte';
	import CopyButton from '#lib/sf/ui/CopyButton.svelte';
	import PrIcon from '#lib/sf/ui/PrIcon.svelte';
	import PrSection from '#lib/sf/thread/PrSection.svelte';
	import PrDialog from '#lib/sf/thread/PrDialog.svelte';
	import AttachedImages from '#lib/sf/ui/AttachedImages.svelte';
	import AgentModelPicker from '#lib/sf/ui/AgentModelPicker.svelte';
	import ComposerOptions from '#lib/sf/ui/ComposerOptions.svelte';
	import SlashMenu from '#lib/sf/ui/SlashMenu.svelte';
	import { Attachments } from '#lib/sf/attach.svelte';
	import TurnView from '#lib/sf/thread/TurnView.svelte';
	import PendingMessage from '#lib/sf/thread/PendingMessage.svelte';
	import ForkDialog from '#lib/sf/thread/ForkDialog.svelte';
	import CompareDialog from '#lib/sf/thread/CompareDialog.svelte';
	import StopDialog from '#lib/sf/thread/StopDialog.svelte';
	import ContextMeter from '#lib/sf/thread/ContextMeter.svelte';
	import { prefs } from '#lib/sf/prefs.svelte';
	import { prDismiss } from '#lib/sf/prDismiss.svelte';
	import DiffViewer, { type DiffScope } from '#lib/sf/diff/DiffViewer.svelte';
	import DiffStat from '#lib/sf/diff/DiffStat.svelte';
	import FileDiffIcon from '@lucide/svelte/icons/file-diff';
	import Scale from '@lucide/svelte/icons/scale';
	import Boxes from '@lucide/svelte/icons/boxes';
	import Avatar from '#lib/sf/ui/Avatar.svelte';
	import type { Room } from '#lib/sf/types';

	let thread = $state<Thread | null>(null);
	let loaded = $state(false);
	const id = $derived(page.params.id);

	$effect(() => {
		const runId = id;
		if (!runId) return;
		const t = new Thread();
		untrack(() => { thread = t; loaded = false; });
		t.load(runId).then(() => {
			// Links to a follow-up land on its thread; keep the URL on the root.
			if (t.root && t.root.id !== runId) void goto('#/runs/' + t.root.id, { replaceState: true });
			if (thread === t) loaded = true;
		});
		return () => t.dispose();
	});

	// Fork asked for from the sidebar: from the latest finished message, once the thread has loaded.
	let forkOpen = $state(false);
	let compareOpen = $state(false);
	/** Messages in the thread; a handoff (sending files to a fork) isn't one. */
	const messages = $derived(thread?.runs.filter((r) => r.kind !== 'handoff').length ?? 0);
	// The latest finished message (not a pull request, handoff or the like, which have no files of their own).
	const forkTurn = $derived(thread?.turns.findLast((t) => ['agent', 'restore'].includes(t.run.kind) && ['succeeded', 'failed', 'stopped'].includes(t.run.status)));
	$effect(() => {
		if (!loaded || !fleet.forkThread || fleet.forkThread !== thread?.root?.id) return;
		untrack(() => {
			fleet.forkThread = null;
			if (forkTurn) forkOpen = true;
			else toast('Nothing to fork yet', { description: 'Fork once the first message has finished.' });
		});
	});

	const root = $derived(thread?.root);
	/** What the thread is called, with a title given on this page since it loaded. */
	const title = $derived(root ? topic({ ...root, title: fleet.titles[root.id] ?? root.title }) : '');
	// The title of the thread this one was forked from.
	let forkSource = $state<string | null>(null);
	$effect(() => {
		const from = root?.forked_from;
		forkSource = null;
		if (from) api<Run[]>(`/v1/runs/${from}/thread`).then((t) => (forkSource = t[0] ? topic(t[0]) : null)).catch(() => {});
	});
	const latest = $derived(thread?.current);
	/** Someone else's task: it runs on their machine, so you watch it and can continue it on yours. */
	const theirs = $derived(!!root && fleet.othersRun(root));
	const ownerLogin = $derived(root ? fleet.login(root.created_by) : null);
	// The room this thread belongs to, by name.
	let room = $state<Room | null>(null);
	$effect(() => {
		const rid = root?.room_id;
		room = null;
		if (rid) api<{ room: Room }>(`/v1/rooms/${rid}`).then((d) => (room = d.room)).catch(() => {});
	});
	const live = $derived(!!thread?.live);
	const machineOnline = $derived(!!fleet.workers.find((w) => w.id === thread?.machine)?.online);
	// The thread's pull request: the list's copy is re-checked by the machine, the thread's is set the moment one opens.
	const pr = $derived(fleet.runs.find((r) => r.id === root?.id)?.pr ?? root?.pr ?? null);
	/** Why the queued message can't start, when its agent is suspended on every machine that could run it. */
	const blocked = $derived(fleet.runs.find((r) => r.id === root?.id)?.blocked ?? null);
	const prLabel = { open: 'Open', merged: 'Merged', closed: 'Closed' };

	// The review panel: everything the thread changed, or one message's changes.
	let diffOpen = $state(false);
	let diffScope = $state('all');
	let diffFocus = $state<string | null>(null);
	const diffScopes = $derived.by((): DiffScope[] => {
		if (!thread?.changes) return [];
		const changed = thread.turns.filter((t) => t.diff);
		const all: DiffScope = { id: 'all', label: 'All changes', set: thread.changes };
		if (changed.length < 2) return [all];
		return [
			all,
			...changed.map((t) => ({
				id: t.run.id,
				label: t.run.parent_id ? `Message ${thread!.turns.indexOf(t) + 1}` : 'First message',
				hint: t.run.task,
				set: t.diff!.turn
			}))
		];
	});
	function openDiff(runId: string | null, path: string | null) {
		diffScope = runId && diffScopes.some((s) => s.id === runId) ? runId : 'all';
		diffFocus = path;
		diffOpen = true;
	}

	let reply = $state('');
	let perm = $state('');
	let sending = $state(false);
	let stopping = $state(false);
	let box: HTMLTextAreaElement | undefined = $state();
	let slash: SlashMenu | undefined = $state();
	let picker: HTMLInputElement | undefined = $state();
	const attachments = new Attachments();

	// The agent and settings for the next message: the thread's latest work run (not a review), or another to switch to.
	let agent = $state<AgentId>('claude');
	let model = $state('');
	let effort = $state('');
	const replyBase = $derived(thread?.latestWork ?? thread?.latest ?? null);
	const threadAgent = $derived(replyBase?.agent ?? null);
	$effect(() => {
		const base = replyBase;
		if (!base) return;
		untrack(() => { agent = base.agent; model = base.model; effort = base.effort ?? ''; });
	});
	const switching = $derived(!!threadAgent && agent !== threadAgent);
	// Only Claude Code can ask you about tool calls; the others fall back to editing files.
	const replyPerm = $derived(perm === 'ask' && agent !== 'claude' ? 'acceptEdits' : perm);
	const host = $derived(fleet.workers.filter((w) => w.id === thread?.machine));
	/** Cross-model review controls hide when connected to a control plane without this feature. */
	const reviewSupported = $derived(projects.reviewAvailable || (!!root && ('review' in root || 'review_of' in root)));
	const reviewEnabled = $derived(isReviewEnabled(root?.review));
	// Remember the last enabled setting (such as a specific reviewer) so toggling off and back on restores it.
	let savedReview = $state<ReviewSetting | null>(null);
	$effect(() => {
		void id;
		savedReview = null;
	});
	$effect(() => {
		const cur = root?.review;
		if (isReviewEnabled(cur) && cur) savedReview = toApiReview(cur);
	});
	const reviewWorkAgent = $derived(thread?.latestWork?.agent ?? root?.agent ?? 'claude');
	const reviewPairing = $derived(root ? projects.reviewPairing(root.repo) : null);
	const toggleReviewer = $derived(
		reviewerFor(reviewWorkAgent, reviewEnabled ? root?.review : (savedReview ?? 'auto'), reviewPairing)
	);
	const reviewToggleTitle = $derived(
		toggleReviewer
			? `When a work turn finishes, ${agentName(toggleReviewer)} reviews it before notifying you`
			: 'Review with another agent when a work turn finishes'
	);
	/** The review that offers "Fix this": the latest one of the latest work, until anything runs after it (the server refuses it then). */
	const latestReviewId = $derived.by(() => {
		const review = thread?.latestReview;
		return review && review.id === thread?.latest?.id ? review.id : null;
	});
	/** Why an agent can't review on the thread's machine now; empty when it can. */
	function whyNotReview(a: AgentId): string {
		const w = host[0];
		if (!w) return '';
		const info = w.capabilities.agents?.[a];
		return reviewerBlocked(
			{
				installed: hasAgent(w, a),
				signedOut: isSignedOut(w, a) || (!!info && 'signed_in' in info && info.signed_in === false),
				limitedUntil: w.limited_until?.[a],
				suspended: !!control.suspendedOn(w.id, a)
			},
			thread?.machine ?? 'its machine',
			fleet.now
		);
	}
	const choices = $derived(reviewerChoices(AGENTS, reviewWorkAgent, whyNotReview));
	/** Who reviews when you don't pick: the pairing, or the agent the server falls back to. */
	const reviewer = $derived(likelyReviewer(reviewerFor(reviewWorkAgent, 'auto', reviewPairing), choices));
	/** Something is queued or running (a run can still be going when the latest, queued behind it, was cancelled). */
	const working = $derived(live || latest?.status === 'running');
	const unsent = $derived(!!thread?.outbox.length);
	const REVIEW_SLASH_COMMAND = [
		{ name: 'review', description: 'Review the latest work with another agent', usage: '/review [agent] [focus note]' }
	];
	const canReviewNow = $derived(!theirs && reviewSupported && !!thread?.canReviewNow && !working && !unsent);
	const reviewCommand = $derived(canReviewNow ? parseReviewCommand(reply.trim(), AGENTS) : null);
	/** The Review button shows on your own threads; while it has to wait it stays, disabled with the reason. */
	const reviewable = $derived(
		!theirs && reviewSupported && !!thread && (thread.canReviewNow || ((working || unsent) && thread.reviewCount < MAX_REVIEWS))
	);
	const reviewWhy = $derived(reviewOffReason({ inReview: working && !!latest?.review_of, working, unsent, noReviewer: !reviewer }));
	let startingReview = $state(false);
	let togglingReview = $state(false);
	/** Start a review; the button that asked says why when it can't. */
	async function startReview(chosen?: AgentId) {
		if (!thread || startingReview) return;
		startingReview = true;
		try {
			await thread.startReview(chosen ? { agent: chosen } : undefined);
		} finally {
			startingReview = false;
		}
	}
	async function toggleReview(on: boolean) {
		if (!thread || togglingReview) return;
		togglingReview = true;
		try {
			await thread.setReview(on ? (savedReview ?? 'auto') : 'off');
		} catch (err) {
			toast.error('Could not update review setting', { description: (err as Error).message });
		}
		togglingReview = false;
	}
	/** The model this agent last used for work in the thread, else its default. */
	const lastModel = (a: AgentId) => thread?.runs.findLast((r) => r.agent === a && !r.review_of)?.model ?? defaultModel(a);
	const lastEffort = (a: AgentId) => thread?.runs.findLast((r) => r.agent === a && !r.review_of)?.effort ?? '';
	const canReply = $derived(!!thread?.latest);
	// No session to continue (the agent was signed out, or its machine restarted, before it got going):
	// a reply starts a new one with the conversation so far, as switching agents does.
	const fresh = $derived(canReply && !thread?.hasSession && !live);

	async function send(e?: Event) {
		e?.preventDefault();
		const text = reply.trim();
		if (!thread || !text || sending) return;
		const cmd = canReviewNow ? parseReviewCommand(text, AGENTS) : null;
		if (cmd) {
			if (attachments.items.length) {
				toast.error('Attachments are not sent with /review');
				return;
			}
			if (cmd.agent) {
				if (cmd.agent === reviewWorkAgent) {
					toast.error('Pick another agent to review', {
						description: `${agentName(reviewWorkAgent)} did the latest work and cannot review its own changes.`
					});
					return;
				}
				const picked = choices.find((c) => c.id === cmd.agent);
				if (picked?.why) {
					toast.error(`${agentName(cmd.agent)} cannot review right now`, { description: picked.why });
					return;
				}
			} else if (!reviewer) {
				toast.error('Could not start review', { description: reviewOffReason({ noReviewer: true }) });
				return;
			}
			if (startingReview) return;
			sending = true;
			startingReview = true;
			try {
				await thread.startReview({
					...(cmd.agent ? { agent: cmd.agent } : {}),
					...(cmd.focus ? { focus: cmd.focus } : {})
				});
				if (reply.trim() === text) reply = '';
			} catch (err) {
				toast.error('Could not start review', { description: (err as Error).message });
			} finally {
				startingReview = false;
				sending = false;
			}
			return;
		}
		if (!modelValid(agent, model)) return;
		sending = true;
		try {
			const afterReview = !!thread.latest?.review_of;
			const pick = switching || model !== replyBase?.model || afterReview ? { agent, model } : undefined;
			const mode = replyPerm || (afterReview ? (replyBase?.permission_mode ?? undefined) : undefined);
			const payload = await attachments.payload();
			// It shows in the thread at once; if the server can't take it, it says so there, with a Retry.
			thread.reply(text, mode, payload, pick, effort);
			reply = '';
			attachments.clear();
		} catch (err) {
			// Only reading the attachments can fail here: the text stays in the box.
			toast.error('Could not send', { description: (err as Error).message });
		}
		sending = false;
	}
	/** A message that couldn't go: its text goes back to the box, unless you have started another. */
	function discard(key: string, text: string) {
		if (!reply.trim()) reply = text;
		thread?.discard(key);
	}
	async function sendNow() {
		try { await thread?.interrupt(); } catch (err) { toast.error('Could not interrupt', { description: (err as Error).message }); }
	}
	async function startNow(id: string) {
		try {
			await thread?.startNow(id);
			void fleet.refresh();
		} catch (err) {
			toast.error('Could not start it', { description: (err as Error).message });
		}
	}
	async function cancel(id: string) {
		try { await thread?.cancel(id); } catch (err) { toast.error('Could not cancel', { description: (err as Error).message }); }
	}
	async function restore(runId: string) {
		try {
			await thread?.restore(runId);
			void fleet.refresh();
		} catch (err) {
			toast.error('Could not restore', { description: (err as Error).message });
		}
	}
	let opening = $state(false);
	// A pull request run is pushing the branch right now.
	const pushing = $derived(live && latest?.kind === 'pr');
	const merging = $derived(live && latest?.kind === 'merge');
	let prDialog = $state(false);
	/** The thread's machine runs a Sidefleet that leaves files out, writes the pull request and merges. */
	const canManagePrs = $derived(!!fleet.workers.find((w) => w.id === thread?.machine)?.capabilities.can_manage_prs);
	/** A message since the last push (or opening) changed files: push before merging. */
	const unpushed = $derived.by(() => {
		// `runs` gets status updates as they stream in; `turns` lines up with it.
		const runs = thread?.runs ?? [];
		const turns = thread?.turns ?? [];
		const last = runs.findLastIndex((r) => r.kind === 'pr' && r.status === 'succeeded');
		return turns.slice(last + 1).some((t) => (t.run.kind === 'agent' || t.run.kind === 'restore') && !!t.diff?.turn?.file_count);
	});
	async function openPr(opts?: PrOptions) {
		opening = true;
		if (root) prDismiss.restore(root.id);
		try {
			await thread?.openPr(opts);
			void fleet.refresh();
		} catch (err) {
			toast.error(pr?.state === 'open' ? 'Could not push the changes' : 'Could not open a pull request', { description: (err as Error).message });
			opening = false;
			throw err;
		}
		opening = false;
	}
	const prCardAvailable = $derived(
		!!thread && !!thread.turns.length && !!thread.branch && !!(thread.changes?.file_count || pr) && (!live || !!pr || pushing)
	);
	const prDismissed = $derived(!!root && prDismiss.isDismissed(root.id));
	function dismissPrCard() {
		const rid = root?.id;
		if (!rid) return;
		prDismiss.dismiss(rid);
		toast('Pull request card hidden', {
			description: 'Show it again from the header.',
			action: { label: 'Undo', onClick: () => prDismiss.restore(rid) }
		});
	}
	function restorePrCard() {
		if (root) prDismiss.restore(root.id);
	}
	async function mergePr(method: MergeMethod) {
		try {
			await thread?.mergePr(method);
			void fleet.refresh();
		} catch (err) {
			toast.error('Could not merge', { description: (err as Error).message });
		}
	}
	async function checkPr() {
		try {
			await thread?.checkPr();
			toast('Checking the pull request again', { description: `${thread?.machine ?? 'Its machine'} looks at it on GitHub; what it finds shows here within a minute.` });
		} catch (err) {
			toast.error('Could not check it', { description: (err as Error).message });
		}
	}
	// Opening your thread looks at its open pull request again (at most every half minute), so checks are fresh.
	let checkedFor = '';
	$effect(() => {
		const rid = root?.id;
		if (!loaded || !rid || theirs || pr?.state !== 'open' || checkedFor === rid) return;
		checkedFor = rid;
		void thread?.checkPr().catch(() => {});
	});
	// "Ask to fix": a request to the agent, left in the reply box to send or edit.
	function askAgent(text: string) {
		reply = text;
		box?.focus();
	}
	// Stopping asks first, unless you said not to.
	let stopAsk = $state(false);
	const queued = $derived(Math.max(0, (thread?.runs.filter((r) => r.status === 'queued' || r.status === 'running').length ?? 0) - 1));
	function askStop() {
		if (prefs.confirmStop) stopAsk = true;
		else void stop();
	}
	async function stop() {
		stopping = true;
		try { await thread?.stop(); } catch (err) { toast.error('Could not stop', { description: (err as Error).message }); }
		stopping = false;
	}
	function grow() {
		if (!box) return;
		box.style.height = 'auto';
		box.style.height = Math.min(220, Math.max(44, box.scrollHeight)) + 'px';
	}
	$effect(() => { void reply; grow(); });
	const hint = $derived(
		switching ? `Switches to ${agentName(agent)}: a new session with the conversation so far, same files.`
		: live ? 'Your message waits until this one finishes; Send now interrupts it.'
		: fresh ? 'Starts a new session with the conversation so far.'
		: `Continues the same session on ${thread?.machine ?? 'that machine'}${thread?.branch ? `, on ${thread.branch}` : ''}.`
	);
</script>

<svelte:head><title>{root ? title.slice(0, 60) : 'Run'} · Sidefleet</title></svelte:head>
<svelte:window
	ondragenter={(e) => canReply && attachments.dragenter(e)}
	ondragleave={(e) => canReply && attachments.dragleave(e)}
	ondragover={(e) => canReply ? attachments.dragover(e) : e.preventDefault()}
	ondrop={(e) => canReply ? attachments.drop(e) : e.preventDefault()}
/>

<div class="flex h-dvh flex-col max-md:h-[calc(100dvh-var(--sf-top))]">
	<header class="border-b bg-background/80 backdrop-blur">
		<div class="mx-auto flex w-full max-w-3xl flex-col gap-2.5 px-4 pt-5 pb-4 max-md:gap-2 max-md:pt-3 max-md:pb-3 short:gap-1.5 short:pt-2 short:pb-2">
			{#if thread?.error}
				<h1 class="text-xl font-medium">This run doesn't exist</h1>
				<p class="text-[13px] text-muted-foreground">{thread.error}</p>
			{:else if thread && root && latest}
				<div class="flex items-start justify-between gap-4">
					<div class="flex min-w-0 items-start gap-1">
						<h1 class="line-clamp-2 text-[19px] leading-snug font-medium tracking-tight max-md:text-[16px] short:line-clamp-1 short:text-[16px] {fleet.retitling[root.id] ? 'animate-pulse' : ''}">{title}</h1>
						{#if !theirs || fleet.isOwner}
							<DropdownMenu.Root>
								<DropdownMenu.Trigger
									class="mt-0.5 grid size-7 shrink-0 place-items-center rounded-md text-faint hover:bg-accent hover:text-foreground data-[state=open]:bg-accent data-[state=open]:text-foreground max-md:mt-0 max-md:size-6"
									aria-label="Rename or regenerate the title"
									title="Rename or regenerate the title"
								>
									<Ellipsis class="size-4" />
								</DropdownMenu.Trigger>
								<DropdownMenu.Content align="start" class="w-48">
									<DropdownMenu.Item onclick={() => (fleet.renamingThread = { id: root.id, title })}><Pencil class="size-3.5" />Rename…</DropdownMenu.Item>
									{#if !theirs && writesTitles({ agent: root.agent, latest_agent: latest.agent })}
										<DropdownMenu.Item class={fleet.retitling[root.id] ? 'text-muted-foreground' : ''} onclick={() => void fleet.regenerateTitle(root.id)}>
											<RefreshCw class="size-3.5 {fleet.retitling[root.id] ? 'animate-spin' : ''}" />{fleet.retitling[root.id] ? 'Regenerating…' : 'Regenerate title'}
										</DropdownMenu.Item>
									{/if}
								</DropdownMenu.Content>
							</DropdownMenu.Root>
						{/if}
					</div>
					{#if live && theirs && fleet.isOwner}
						<!-- Your own tasks stop from the composer; an owner watching a teammate's has none. -->
						<Button variant="outline" size="sm" class="h-8 shrink-0 rounded-full border-err/40 text-err-ink hover:bg-err-soft" onclick={askStop} disabled={stopping || latest.stop_requested}>
							<Square class="size-3 fill-current" />{stopping || latest.stop_requested ? 'Stopping…' : 'Stop'}
						</Button>
					{/if}
				</div>
				<div class="flex flex-wrap items-center gap-x-3 gap-y-2 text-xs text-muted-foreground max-md:-mx-4 max-md:flex-nowrap max-md:overflow-x-auto max-md:px-4 max-md:[scrollbar-width:none] max-md:[&>*]:shrink-0">
					{#if latest.start_at && scheduled(latest, fleet.now)}
						<StatusPill status="queued" label="Scheduled" extra={startTime(latest.start_at, fleet.now)} />
					{:else}
						{#if thread?.held}
							<!-- A command waits for someone's OK: say so, not "Running". -->
							<StatusPill status="queued" label="Waiting for approval" extra={thread.held > 1 ? `${thread.held} commands` : ''} />
						{:else if latest.review_of && (latest.status === 'running' || latest.status === 'queued')}
							<StatusPill status={latest.status} label="In review" extra={latest.status === 'running' ? duration(latest.started_at, null, fleet.now) : ''} />
						{:else}
							<StatusPill status={latest.status} extra={latest.status === 'running' ? duration(latest.started_at, null, fleet.now) : ''} />
						{/if}
					{/if}
					{#if fleet.multi && root.created_by}
						<span class="inline-flex items-center gap-1.5" title={theirs ? `Started by @${ownerLogin ?? 'a teammate'}; it runs on their machine` : 'Your task'}>
							<Avatar login={ownerLogin} size={16} class="ring-0" /><span class="text-foreground/80">{theirs ? `@${ownerLogin ?? 'teammate'}` : 'You'}</span>
						</span>
					{/if}
					{#if root.room_id}
						<a href="#/rooms/{root.room_id}" class="inline-flex items-center gap-1 rounded-md bg-muted px-1.5 py-0.5 hover:text-foreground" title="Open the room">
							<Boxes class="size-3" /><span class="max-w-[12rem] truncate text-foreground/80">{room?.name ?? 'Room'}</span>
						</a>
					{/if}
					{#if thread.machine}
						<span class="inline-flex items-center gap-1.5"><StatusDot status={machineOnline ? 'online' : 'offline'} /><span class="text-foreground/80">{thread.machine}</span></span>
					{/if}
					<span class="font-mono text-[11.5px] max-md:hidden">{repoLabel(root.repo)}</span>
					{#if thread.branch}
						<span class="inline-flex min-w-0 max-w-full items-center gap-1 rounded-md bg-muted py-0.5 pr-0.5 pl-1.5">
							<GitBranch class="size-3 shrink-0" /><span class="truncate font-mono text-[11.5px] text-foreground/80">{thread.branch}</span>
							<CopyButton text={() => thread?.branch ?? ''} label="" class="h-5 bg-transparent px-1 text-muted-foreground hover:bg-accent hover:text-foreground" />
						</span>
					{/if}
					{#if pr}
						<a href={pr.url} target="_blank" rel="noopener noreferrer" class="inline-flex items-center gap-1 rounded-md bg-muted px-1.5 py-0.5 hover:text-foreground" title="Open pull request #{pr.number} on GitHub">
							<PrIcon state={pr.state} draft={pr.draft} /><span class="tnum text-foreground/80">#{pr.number}</span>{pr.state === 'open' && pr.draft ? 'Draft' : prLabel[pr.state]}
						</a>
					{/if}
					{#if prCardAvailable && prDismissed}
						<button
							type="button"
							class="inline-flex items-center gap-1 rounded-md border bg-card px-2 py-0.5 transition-colors hover:bg-muted hover:text-foreground"
							onclick={restorePrCard}
							title="Show the pull request card at the bottom of the thread"
						>
							<GitPullRequest class="size-3" /><span>{pr ? 'Show PR' : 'Pull request'}</span>
						</button>
					{/if}
					{#if messages > 1}<span class="tnum max-md:hidden">{messages} messages</span>{/if}
					<!-- On phones the composer has no room for it. -->
					{#if thread.context && !theirs}
						<ContextMeter context={thread.context.context} agent={thread.context.agent} class="-my-2 sm:hidden" />
					{/if}
					{#if root.forked_from}
						<a href="#/runs/{root.forked_from}" class="inline-flex items-center gap-1 hover:text-foreground"><GitFork class="size-3" />Forked from <span class="max-w-[16rem] truncate text-foreground/80">{forkSource ?? 'another thread'}</span></a>
					{/if}
					{#if thread.changes}
						<button
							type="button"
							class="inline-flex items-center gap-2 rounded-md border bg-card py-0.5 pr-2 pl-1.5 transition-colors hover:bg-muted"
							onclick={() => openDiff(null, null)}
							title="Review changes"
						>
							<FileDiffIcon class="size-3.5" />
							<span class="tnum text-foreground/80">{thread.changes.file_count} file{thread.changes.file_count === 1 ? '' : 's'}</span>
							<DiffStat add={thread.changes.additions} del={thread.changes.deletions} blocks={false} class="text-[11px]" />
						</button>
					{/if}
					{#if reviewable}
						<ReviewButton again={!!thread.latestReview} {reviewer} {choices} busy={startingReview} why={reviewWhy} onstart={startReview} />
					{/if}
					{#if !theirs && root.kind === 'agent' && !root.review_of && (root.status === 'succeeded' || root.status === 'failed' || root.status === 'stopped')}
						<button
							type="button"
							class="inline-flex items-center gap-1.5 rounded-md border bg-card px-2 py-0.5 text-muted-foreground transition-colors hover:bg-muted hover:text-foreground"
							onclick={() => (compareOpen = true)}
							title="Replay this task across other models"
						>
							<Scale class="size-3.5" />
							<span>Compare models</span>
						</button>
					{/if}
					{#if !theirs && reviewSupported}
						<label for="thread-review-toggle" class="inline-flex cursor-pointer items-center gap-1.5 text-muted-foreground hover:text-foreground" title={reviewToggleTitle}>
							<Switch id="thread-review-toggle" checked={reviewEnabled} onchange={toggleReview} aria-label="Review when it finishes" />
							<span>Review when it finishes</span>
						</label>
					{/if}
				</div>
			{:else}
				<div class="h-6 w-2/3 animate-pulse rounded bg-muted"></div>
				<div class="h-4 w-1/3 animate-pulse rounded bg-muted"></div>
			{/if}
		</div>
	</header>

	<StopDialog bind:open={stopAsk} agent={agentName(threadAgent ?? agent)} {queued} onstop={stop} />
	{#if thread?.branch && !theirs}
		<PrDialog
			bind:open={prDialog}
			mode={pr?.state === 'open' ? 'push' : 'open'}
			number={pr?.number}
			files={thread.changes?.files ?? []}
			fileCount={thread.changes?.file_count ?? 0}
			branch={thread.branch}
			machine={thread.machine ?? 'its machine'}
			agent={agentName(threadAgent ?? agent)}
			canManage={canManagePrs}
			onsubmit={openPr}
		/>
	{/if}
	{#if forkTurn}<ForkDialog bind:open={forkOpen} run={forkTurn.run} hasFiles={!!forkTurn.snapshot} />{/if}
	{#if root}<CompareDialog bind:open={compareOpen} run={root} />{/if}

	{#key id}
		<Conversation class="min-h-0 flex-1">
			<div class="min-h-0 flex-1 overflow-y-auto overscroll-y-contain" data-scroller>
				<ConversationContent class="mx-auto w-full max-w-3xl gap-10 px-4 py-6">
					{#if thread && !loaded && !thread.error && !thread.turns.length}
						<div class="sf-delayed-fade flex flex-col gap-6 pt-2" aria-busy="true" aria-label="Loading conversation">
							<div class="flex flex-col gap-2.5">
								<div class="h-3.5 w-3/4 animate-pulse rounded bg-muted"></div>
								<div class="h-3.5 w-5/6 animate-pulse rounded bg-muted"></div>
								<div class="h-3.5 w-1/2 animate-pulse rounded bg-muted"></div>
							</div>
							<div class="ml-auto h-10 w-2/5 animate-pulse rounded-2xl bg-muted"></div>
							<div class="flex flex-col gap-2.5">
								<div class="h-3.5 w-4/5 animate-pulse rounded bg-muted"></div>
								<div class="h-3.5 w-2/3 animate-pulse rounded bg-muted"></div>
							</div>
						</div>
					{:else if thread}
						{#each thread.turns as turn, i (turn.run.id)}
							{@const reviewedWork = turn.run.review_of ? thread.runs.find((r) => r.id === turn.run.review_of) ?? thread.latestWork : null}
							<TurnView
								{turn}
								first={i === 0}
								prev={thread.turns.slice(0, i).findLast((t) => t.run.kind === 'agent')}
								live={turn.run.id === thread.current?.id && live}
								waiting={thread.waiting(turn.run.id)}
								{blocked}
								onsendnow={sendNow}
								oncancel={() => cancel(turn.run.id)}
								onstartnow={theirs ? undefined : () => startNow(turn.run.id)}
								onopendiff={openDiff}
								onrestore={!live && !theirs && !turn.run.review_of && turn.run.isolation === 'worktree' ? () => restore(turn.run.id) : undefined}
								onretry={!theirs && thread.canRetry(turn)
									? () => thread!.reply(turn.run.task, turn.run.permission_mode ?? undefined, undefined, { agent: turn.run.agent, model: turn.run.model }, turn.run.effort ?? undefined)
									: undefined}
								ondecide={theirs ? undefined : (item, approve) => thread!.decide(item, approve).then(() => void fleet.refresh())}
								reviewWorkAgent={reviewedWork?.agent ?? null}
								isLatestReview={turn.run.id === latestReviewId}
								canAct={!theirs && !live && !thread.outbox.length && !startingReview}
								onfix={() => thread!.fix()}
							/>
						{/each}
						{#each thread.outbox as m (m.key)}
							<PendingMessage msg={m} onretry={() => thread!.retry(m.key)} ondiscard={() => discard(m.key, m.text)} />
						{/each}
						{#if prCardAvailable && !prDismissed}
							<PrSection
								{pr}
								branch={thread.branch!}
								repo={repoLabel(root?.repo)}
								machine={thread.machine ?? 'its machine'}
								{machineOnline}
								{theirs}
								busy={(live && !pushing && !merging) || !!thread.outbox.length}
								pushing={pushing || opening}
								{merging}
								{unpushed}
								canMerge={canManagePrs}
								changes={thread.changes}
								onpush={() => (prDialog = true)}
								oncheck={checkPr}
								onreview={() => openDiff(null, null)}
								onask={askAgent}
								onmerge={mergePr}
								{reviewable}
								{reviewer}
								reviewing={startingReview}
								reviewAgain={!!thread.latestReview}
								{reviewWhy}
								onreviewwith={() => startReview()}
								ondismiss={dismissPrCard}
							/>
						{/if}
					{/if}
				</ConversationContent>
			</div>
			<ConversationScrollButton class="size-10" aria-label="Scroll to the latest message" />
		</Conversation>
	{/key}

	{#if diffScopes.length}
		<DiffViewer bind:open={diffOpen} scopes={diffScopes} bind:scope={diffScope} focus={diffFocus} />
	{/if}

	{#if root && theirs}
		<div class="border-t bg-background">
			<div class="mx-auto flex w-full max-w-3xl items-center gap-3 px-4 pt-3 pb-4 short:pt-2 short:pb-2 max-md:flex-col max-md:items-stretch max-md:px-3 max-md:pb-[max(0.75rem,env(safe-area-inset-bottom))]">
				<p class="flex min-w-0 flex-1 items-center gap-2 text-[13px] text-muted-foreground">
					<Avatar login={ownerLogin} size={22} />
					<span>This is {ownerLogin ? `@${ownerLogin}'s` : "a teammate's"} task. It runs on their machine, so only they can reply to it.</span>
				</p>
				<Button
					size="sm"
					class="h-9 shrink-0 rounded-full"
					disabled={!forkTurn}
					title={forkTurn ? 'A new thread of yours that knows this conversation, on one of your machines' : 'Once its first message finishes'}
					onclick={() => (forkOpen = true)}
				><GitFork class="size-3.5" />Continue on my machine</Button>
			</div>
		</div>
	{:else if root}
		<div class="border-t bg-background">
			<form class="mx-auto flex w-full max-w-3xl flex-col gap-1.5 px-4 pt-3 pb-4 short:pt-2 short:pb-2 max-md:px-3 max-md:pt-2 max-md:pb-[max(0.75rem,env(safe-area-inset-bottom))]" onsubmit={send}>
				<div class="relative rounded-2xl border border-input bg-card focus-within:shadow-[0_0_0_4px_color-mix(in_oklab,var(--ring)_8%,transparent)]">
					{#if attachments.dragging}
						<div class="pointer-events-none absolute inset-0 z-10 grid place-items-center rounded-2xl border-2 border-dashed border-primary/40 bg-card/90 text-[13px] text-muted-foreground">Drop images or files to attach them</div>
					{/if}
					<label for="reply" class="sr-only">Reply</label>
					<textarea
						id="reply"
						bind:this={box}
						bind:value={reply}
						rows="1"
						disabled={!canReply}
						onpaste={attachments.paste}
						placeholder={switching || fresh ? `Message ${agentName(agent)}…` : live ? 'Queue your next message…' : 'Reply to continue on the same machine…'}
						onkeydown={(e) => { if (slash?.keydown(e)) return; if (prefs.sends(e, 'reply')) send(e); }}
						aria-controls="reply-slash"
						class="block max-h-[220px] min-h-11 w-full resize-none bg-transparent px-4 pt-3 pb-1 text-[14px] leading-relaxed outline-none placeholder:text-faint"
					></textarea>
					<SlashMenu bind:this={slash} bind:value={reply} {box} worker={host[0]?.id} repo={root?.repo ?? ''} enabled={agent === 'claude'} extra={canReviewNow ? REVIEW_SLASH_COMMAND : []} placement="above" id="reply-slash" />
					<AttachedImages {attachments} class="px-4 pt-1 pb-2" />
					<div class="flex flex-wrap items-center gap-0.5 px-2 pb-2 min-[22rem]:max-sm:flex-nowrap">
						<AgentModelPicker
							bind:agent
							bind:model
							bind:effort
							models={machineModels(host, agent)}
							id="reply-model"
							size="sm"
							unavailable={(a) => (!host.length || host.some((w) => hasAgent(w, a)) ? '' : `Not on ${thread?.machine}`)}
							onagent={(a) => { model = lastModel(a); effort = lastEffort(a); }}
						/>
						<ComposerOptions {agent} perm={replyPerm} onperm={(v) => (perm = v)} defaultPerm="" sameAs={replyBase?.permission_mode ?? null} size="sm" />
						<span class="hidden min-w-0 flex-1 basis-0 truncate px-1 text-xs text-faint sm:inline" title={hint}>{hint}</span>
						{#if thread?.context && thread.context.agent === agent}
							<ContextMeter context={thread.context.context} agent={agent} class="ml-auto max-sm:hidden" />
						{/if}
						<button type="button" aria-label="Attach files" title="Attach images or files: markdown, text, code, PDFs (or drop or paste them)" disabled={!canReply} onclick={() => picker?.click()} class="ml-auto grid size-8 shrink-0 place-items-center rounded-full text-muted-foreground hover:bg-accent hover:text-foreground disabled:opacity-40">
							<Paperclip class="size-4" />
						</button>
						<input bind:this={picker} type="file" multiple hidden onchange={(e) => { attachments.add(e.currentTarget.files ?? []); e.currentTarget.value = ''; }} />
						<!-- While it runs and the box is empty, Stop stands in for Send; a draft only gets Queue. -->
						{#if live && !reply.trim()}
							<button type="button" aria-label={stopping || latest?.stop_requested ? 'Stopping' : 'Stop'} title={stopping || latest?.stop_requested ? 'Stopping…' : 'Stop this message and any queued after it'} disabled={stopping || !!latest?.stop_requested} onclick={askStop} class="grid size-8 shrink-0 place-items-center rounded-full bg-err-soft text-err-ink hover:bg-err/20 disabled:animate-pulse disabled:opacity-50">
								<CircleStop class="size-[18px]" />
							</button>
						{:else}
							<button type="submit" aria-label={live ? 'Queue' : 'Send'} title={live ? 'Queue: sends when the current message finishes' : 'Send'} disabled={!reply.trim() || sending || (reviewCommand ? startingReview : !modelValid(agent, model))} class="grid size-8 shrink-0 place-items-center rounded-full bg-primary text-primary-foreground transition-opacity disabled:opacity-25">
								<ArrowUp class="size-4" strokeWidth={2.2} />
							</button>
						{/if}
					</div>
				</div>
			</form>
		</div>
	{/if}
</div>
