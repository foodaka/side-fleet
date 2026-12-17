<script lang="ts">
	import { Message, MessageContent } from '#lib/components/ai-elements/message';
	import { Response } from '#lib/components/ai-elements/response';
	import { Shimmer } from '#lib/components/ai-elements/shimmer';
	import * as Collapsible from '#lib/components/ui/collapsible';
	import GitBranch from '@lucide/svelte/icons/git-branch';
	import ArrowRightLeft from '@lucide/svelte/icons/arrow-right-left';
	import RotateCcw from '@lucide/svelte/icons/rotate-ccw';
	import RefreshCw from '@lucide/svelte/icons/refresh-cw';
	import GitFork from '@lucide/svelte/icons/git-fork';
	import GitPullRequest from '@lucide/svelte/icons/git-pull-request';
	import GitMerge from '@lucide/svelte/icons/git-merge';
	import AlarmClock from '@lucide/svelte/icons/alarm-clock';
	import CircleX from '@lucide/svelte/icons/circle-x';
	import { fleet } from '../state.svelte';
	import { agentModel, agentName, clock, durationMs, effortName, modelName, permName, repoLabel, scheduled, startTime, until, plural } from '../format';
	import { MAX_AUTO_REVIEWS, focusNoteFromTask, stripVerdictBlock } from '../review';
	import { foldable } from '../topic';
	import ToolGroup from './ToolGroup.svelte';
	import ApprovalCard from './ApprovalCard.svelte';
	import PolicyNote from './PolicyNote.svelte';
	import VerdictCard from './VerdictCard.svelte';
	import SignedOutNotice from '../ui/SignedOutNotice.svelte';
	import SuspendedNotice from '../ui/SuspendedNotice.svelte';
	import AgentIcon from '../ui/AgentIcon.svelte';
	import ToolImages from './ToolImages.svelte';
	import AttachedFiles from './AttachedFiles.svelte';
	import ChangesCard from '../diff/ChangesCard.svelte';
	import ForkDialog from './ForkDialog.svelte';
	import type { Turn } from '../thread.svelte';
	import type { AgentId, BusyBlock, SuspendedBlock } from '../types';
	import BusyNotice from '../ui/BusyNotice.svelte';

	let {
		turn,
		first,
		prev,
		live,
		waiting = false,
		blocked = null,
		onsendnow,
		oncancel,
		onstartnow,
		onopendiff,
		onrestore,
		onretry,
		ondecide,
		reviewWorkAgent = null,
		isLatestReview = false,
		canAct = false,
		onfix
	}: {
		turn: Turn;
		first: boolean;
		/** The thread's previous non-restore turn, to tell what this one changed. */
		prev?: Turn;
		live: boolean;
		/** A message queued behind one that is still running. */
		waiting?: boolean;
		/** Why the thread's queued message can't start: its agent is suspended. */
		blocked?: SuspendedBlock | BusyBlock | null;
		onsendnow?: () => void;
		oncancel?: () => void;
		/** Start a task scheduled for later now; absent when it isn't yours. */
		onstartnow?: () => void;
		onopendiff?: (runId: string, path: string | null) => void;
		/** Put the files back to how they were before this turn; absent when that isn't possible now. */
		onrestore?: () => Promise<void>;
		/** Send this failed message again; absent when not retryable. */
		onretry?: () => void;
		/** Approve or deny a tool call the agent is waiting on. */
		ondecide?: (item: Extract<Turn['items'][number], { kind: 'approval' }>, approve: boolean) => Promise<void>;
		/** For a review turn: the work agent that did the work being reviewed. */
		reviewWorkAgent?: AgentId | null;
		/** For a review turn: it is the thread's latest review, with nothing run after it. */
		isLatestReview?: boolean;
		/** For a review turn: you can send its findings back now (your thread, nothing running or queued). */
		canAct?: boolean;
		/** Send the review's findings back to the work agent. */
		onfix?: () => Promise<void>;
	} = $props();
	const run = $derived(turn.run);
	const isReview = $derived(!!run.review_of);
	const isRestore = $derived(run.kind === 'restore');
	/** Opening, pushing to or merging the thread's pull request. */
	const isPr = $derived(run.kind === 'pr' || run.kind === 'merge');
	/** Sending this thread's files to a fork on another machine (`context` is the fork). */
	const isHandoff = $derived(run.kind === 'handoff');
	/** The fork's first message, from the handoff's task text ("Send the files to a fork: …"). */
	const handoffFork = $derived(run.task.replace(/^Send the files to a fork:\s*/, '') || 'Open the fork');
	/** Merging the thread's branch into its room's branch. */
	const isIntegrate = $derived(run.kind === 'integrate');
	const integrated = $derived(run.result?.integrated as { branch?: string; commit?: string; files?: string[] } | undefined);
	const conflicts = $derived((run.result?.conflicts as string[] | undefined) ?? []);
	const finished = $derived(run.status === 'succeeded' || run.status === 'failed' || run.status === 'stopped');
	let forking = $state(false);
	let restoring = $state(false);
	let confirming = $state(false);
	/** The thread's first message shows in full here (the header has its topic), folded when long. */
	const folds = $derived(first && foldable(run.task));
	let unfolded = $state(false);

	async function restore() {
		if (!onrestore) return;
		if (!confirming) {
			confirming = true;
			setTimeout(() => (confirming = false), 4000);
			return;
		}
		restoring = true;
		try { await onrestore(); } finally { restoring = false; confirming = false; }
	}
	// Consecutive tool calls fold into one line, and consecutive stderr lines into one log,
	// so neither breaks up the narration.
	type Tool = Extract<(typeof turn.items)[number], { kind: 'tool' }>;
	const groups = $derived.by(() => {
		const out: (
			| (typeof turn.items)[number]
			| { kind: 'stderr-group'; key: string; lines: string[] }
			| { kind: 'tool-group'; key: string; tools: Tool[] }
		)[] = [];
		for (const it of turn.items) {
			const last = out[out.length - 1];
			if (it.kind === 'stderr') {
				if (last && last.kind === 'stderr-group') last.lines.push(it.text);
				else out.push({ kind: 'stderr-group', key: it.key, lines: [it.text] });
			} else if (it.kind === 'tool') {
				if (last && last.kind === 'tool-group') last.tools.push(it);
				else out.push({ kind: 'tool-group', key: it.key, tools: [it] });
			} else out.push(it);
		}
		return out;
	});
	// A follow-up only says where it runs when that differs from the turn before; the header
	// already names the thread's machine and branch.
	const switched = $derived(!!prev && (run.agent !== prev.run.agent || run.model !== prev.run.model));
	const relocated = $derived(
		!prev || !run.parent_id || turn.machine !== prev.machine || (!!turn.branch && !!prev.branch && turn.branch !== prev.branch)
	);
	const meta = $derived(
		[run.parent_id ? null : clock(run.created_at), run.permission_mode ? permName(run.permission_mode) : null, run.effort ? `${effortName(run.agent, run.effort)} effort` : null, !run.parent_id && run.isolation === 'checkout' ? 'In place' : null].filter(Boolean)
	);
	const reviewFocus = $derived(isReview ? focusNoteFromTask(run.task) : null);
	const reviewError = $derived.by(() => {
		if (!isReview) return '';
		const note = turn.items.findLast((it) => it.kind === 'note' && it.tone === 'err');
		if (note && note.kind === 'note') return note.text;
		if (typeof run.result?.error === 'string' && run.result.error) return run.result.error;
		return '';
	});
	// Once a review run has a parsed verdict, hide its final fenced JSON block so VerdictCard doesn't repeat it.
	const resultText = $derived(
		isReview && turn.verdict && turn.result?.text ? stripVerdictBlock(turn.result.text) : (turn.result?.text ?? '')
	);
	const strippedInResult = $derived(
		isReview && !!turn.verdict && !!turn.result?.text && resultText !== turn.result.text
	);
	const strippedTextKey = $derived.by(() => {
		if (!isReview || !turn.verdict || strippedInResult) return null;
		for (let i = groups.length - 1; i >= 0; i--) {
			const it = groups[i];
			if (it.kind === 'text' && stripVerdictBlock(it.text) !== it.text) return it.key;
		}
		return null;
	});
	function skippedText(s: NonNullable<Turn['reviewSkipped']>): string {
		const machine = s.machine ?? turn.machine;
		if (s.reason === 'no_other_agent') {
			return machine
				? `Review skipped: ${machine} has no other agent to review with.`
				: 'Review skipped: this machine has no other agent to review with.';
		}
		if (s.reason === 'cap') return `Review skipped: reviewed ${MAX_AUTO_REVIEWS} times already.`;
		return s.reason ? `Review skipped: ${s.reason}.` : 'Review skipped.';
	}
</script>

<div class="flex flex-col gap-4">
	{#if run.room_id && run.kind === 'agent' && !run.forked_from && run.context}
		<details class="self-end text-[11.5px] text-muted-foreground max-w-[85%]">
			<summary class="cursor-pointer text-right select-none hover:text-foreground">Room brief sent with this message</summary>
			<pre class="mt-1 max-h-72 overflow-auto rounded-lg border bg-muted/50 p-2.5 font-mono text-[11px] leading-relaxed whitespace-pre-wrap">{run.context}</pre>
		</details>
	{/if}
	{#if run.moved_from}
		<p class="flex items-center gap-1.5 text-[13px] text-muted-foreground">
			<ArrowRightLeft class="size-3.5 shrink-0" />
			<span>
				Moved{turn.movedFrom ? ` from ${turn.movedFrom}` : ''} to {turn.machine ?? 'another machine'}{#if run.resume_from_branch}, continuing from <span class="font-mono text-[12px]">{run.resume_from_branch}</span>{:else}, starting over (no work had been pushed){/if}
			</span>
		</p>
	{:else if isIntegrate}
		<div class="flex flex-col items-center gap-1 text-xs text-muted-foreground">
			<p class="flex items-center gap-1.5">
				<GitMerge class="size-3" />
				{#if integrated}
					Added to the room on <span class="font-mono text-foreground/80">{integrated.branch ?? run.context}</span>{#if integrated.commit}&nbsp;at <span class="font-mono">{integrated.commit.slice(0, 7)}</span>{/if}{#if integrated.files?.length}, {integrated.files.length} file{integrated.files.length === 1 ? '' : 's'}{/if}
				{:else if run.status === 'failed'}
					<span class="text-err-ink">Couldn't add this to the room{conflicts.length ? ': it conflicts with work already there' : ''}</span>
				{:else}
					{run.task || 'Adding to the room'}
				{/if}
			</p>
			{#if conflicts.length}
				<ul class="flex flex-wrap justify-center gap-1">
					{#each conflicts as f (f)}<li class="rounded bg-err-soft px-1.5 py-0.5 font-mono text-[11px] text-err-ink">{f}</li>{/each}
				</ul>
				<p class="text-center">Ask the agent to merge <span class="font-mono">origin/{run.context ?? 'the room branch'}</span> into this branch and resolve them, then add it to the room again.</p>
			{/if}
		</div>
	{:else if isHandoff}
		<p class="flex flex-wrap items-center justify-center gap-x-1.5 text-xs {run.status === 'failed' ? 'text-err-ink' : 'text-muted-foreground'}">
			<GitFork class="size-3" />
			<span>{run.status === 'succeeded' ? 'Sent the files to a fork' : run.status === 'failed' || run.status === 'stopped' ? "Didn't send the files to a fork" : 'Sending the files to a fork'}{run.worker_id ? ` from ${fleet.workerName(run.worker_id)}` : ''}</span>
			{#if run.context}<a href="#/runs/{run.context}" class="max-w-[18rem] truncate text-foreground/80 underline decoration-dotted underline-offset-2 hover:text-foreground">{handoffFork}</a>{/if}
		</p>
	{:else if isRestore || isPr}
		<p class="flex items-center justify-center gap-1.5 text-xs text-muted-foreground">{#if run.kind === 'merge'}<GitMerge class="size-3" />{:else if isPr}<GitPullRequest class="size-3" />{:else}<RotateCcw class="size-3" />{/if}{run.task}</p>
	{:else if isReview}
		<div class="flex flex-col gap-1 border-t pt-4">
			<div class="flex flex-wrap items-center gap-x-1.5 gap-y-0.5 text-xs text-muted-foreground">
				<AgentIcon agent={run.agent} class="size-3.5" />
				<span class="font-medium text-foreground">Review by {agentName(run.agent)}</span>
				{#if turn.sessionModel || run.model}
					<span>· {modelName(turn.sessionModel || run.model, run.agent)}</span>
				{/if}
				{#if run.effort}
					<span>· {effortName(run.agent, run.effort)} effort</span>
				{/if}
				<span class="tnum text-faint">· {clock(run.created_at)}</span>
			</div>
			{#if reviewFocus}
				<p class="text-xs whitespace-pre-wrap text-muted-foreground">Focus: {reviewFocus}</p>
			{/if}
			{#if turn.reviewStarted?.fellBack && turn.reviewStarted.wanted}
				<p class="text-xs text-muted-foreground">
					{#if turn.reviewStarted.machine || turn.machine}
						{agentName(turn.reviewStarted.wanted)} isn’t on {turn.reviewStarted.machine ?? turn.machine}, so {agentName(turn.reviewStarted.agent)} reviewed.
					{:else}
						{agentName(turn.reviewStarted.wanted)} wasn’t available, so {agentName(turn.reviewStarted.agent)} reviewed.
					{/if}
				</p>
			{/if}
		</div>
	{:else}
		<Message from="user">
			<MessageContent class="max-w-[85%] rounded-2xl rounded-br-md bg-primary px-4 py-2.5 text-[14px] leading-relaxed whitespace-pre-wrap text-primary-foreground group-[.is-user]:bg-primary group-[.is-user]:text-primary-foreground"><span class={folds && !unfolded ? 'line-clamp-8' : ''}>{run.task}</span></MessageContent>
			{#if folds}
				<button type="button" class="self-end text-xs text-muted-foreground hover:text-foreground" aria-expanded={unfolded} onclick={() => (unfolded = !unfolded)}>{unfolded ? 'Show less' : 'Show the whole message'}</button>
			{/if}
			{#if run.images?.length}<div class="self-end"><ToolImages images={run.images} inset={false} alt="Attached to the message" /></div>{/if}
			{#if run.files?.length}<AttachedFiles files={run.files} class="self-end justify-end" />{/if}
			{#if waiting}
				<span class="flex items-center gap-2 self-end text-[11px] text-muted-foreground">
					<span>Queued, sends when the current message finishes</span>
					<button type="button" class="rounded-full bg-primary px-2.5 whitespace-nowrap py-1 font-medium text-primary-foreground hover:opacity-90" onclick={onsendnow}>Send now</button>
					<button type="button" class="rounded-full px-2 py-1 whitespace-nowrap hover:bg-accent hover:text-foreground" onclick={oncancel}>Cancel</button>
				</span>
			{:else}
				<span class="self-end text-[11px] text-faint">{meta.join(', ')}</span>
			{/if}
		</Message>
	{/if}

	<div class="flex flex-col gap-1.5">
		{#if run.start_at && scheduled(run, fleet.now)}
			<p class="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-muted-foreground">
				<AlarmClock class="size-3.5 shrink-0" />
				<span>Scheduled to start <span class="text-foreground/80">{startTime(run.start_at, fleet.now)}</span> ({until(run.start_at, fleet.now)}) on {run.pinned_worker_id ?? `a machine with ${agentName(run.agent)} and ${repoLabel(run.repo)}`}</span>
				{#if onstartnow}
					<button type="button" class="rounded-full bg-primary px-2.5 py-1 font-medium whitespace-nowrap text-primary-foreground hover:opacity-90" onclick={onstartnow}>Start now</button>
					<button type="button" class="rounded-full px-2 py-1 whitespace-nowrap hover:bg-accent hover:text-foreground" onclick={oncancel}>Cancel</button>
				{/if}
			</p>
		{:else if blocked?.reason === 'busy' && !waiting && turn.activity === 'queued' && !turn.machine}
			<BusyNotice block={blocked} />
		{:else if blocked?.reason === 'agent_suspended' && !waiting && turn.activity === 'queued' && !turn.machine}
			<SuspendedNotice agent={blocked.agent} machine={blocked.machine} agent_id={blocked.agent_id} name={blocked.agent_name} by={blocked.by} why={blocked.why} at={blocked.at} />
		{:else if !waiting && !isRestore && !isPr && !isIntegrate && !isHandoff && ((turn.activity === 'queued' && !turn.machine) || (!isReview && turn.machine && (relocated || switched)))}
			<Collapsible.Root class="group/setup">
				<Collapsible.Trigger class="flex flex-wrap items-center gap-x-1.5 gap-y-0.5 text-left text-xs text-muted-foreground hover:text-foreground">
					{#if turn.activity === 'queued' && !turn.machine}
						Waiting for {run.pinned_worker_id ?? `${run.moved_from ? 'another' : 'a'} machine with ${agentName(run.agent)} and ${repoLabel(run.repo)}`}…
					{:else if !relocated}
						<span>Switched to {agentModel(run.agent, run.model)}</span>
					{:else}
						{run.parent_id ? 'Continued' : 'Started'} on <span class="text-foreground/80">{turn.machine}</span>
						{#if turn.branch}<span class="inline-flex items-center gap-1"><GitBranch class="size-3" /><span class="font-mono">{turn.branch}</span></span>{#if turn.startedFrom}<span>from <span class="font-mono">{turn.startedFrom.ref} @ {turn.startedFrom.commit.slice(0, 7)}</span></span>{/if}{:else if turn.workspaceNote}<span>{turn.workspaceNote}</span>{/if}
						{#if turn.checkpoint}<span title="Last checkpoint pushed to origin">pushed <span class="font-mono">{turn.checkpoint.slice(0, 7)}</span></span>{/if}
						<span>with {agentModel(run.agent, turn.sessionModel || run.model)}</span>
					{/if}
				</Collapsible.Trigger>
				{#if turn.command}
					<Collapsible.Content>
						<code class="mt-1.5 block rounded-md bg-code px-2.5 py-1.5 font-mono text-[11.5px] break-all text-muted-foreground">{turn.command}</code>
					</Collapsible.Content>
				{/if}
			</Collapsible.Root>
		{/if}

		<div class="flex flex-col gap-1">
			{#each groups as it (it.key)}
				{#if it.kind === 'text'}
					{@const text = it.key === strippedTextKey ? stripVerdictBlock(it.text) : it.text}
					{#if text}<div class="sf-md py-1.5 text-[14.5px] leading-[1.7]"><Response content={text} /></div>{/if}
				{:else if it.kind === 'tool-group'}
					<ToolGroup tools={it.tools} {live} />
				{:else if it.kind === 'approval'}
					<ApprovalCard item={it} agent={run.agent} {live} {ondecide} />
				{:else if it.kind === 'policy'}
					<PolicyNote item={it} />
				{:else if it.kind === 'signed_out'}
					{#if it.resumed}
						<p class="py-1 text-[13px] text-muted-foreground">{agentName(it.agent)} on {it.machine} was signed out; the task went back in the queue and started again.</p>
					{:else}
						<SignedOutNotice class="my-1.5" worker_id={it.workerId} machine={it.machine} agent={it.agent} text={it.note || undefined} />
					{/if}
				{:else if it.kind === 'note'}
					<p class="py-1 text-[13px] {it.tone === 'err' ? 'text-err-ink' : it.tone === 'ok' ? 'text-ok-ink' : 'text-muted-foreground'}">{#if it.href}<a href={it.href} target="_blank" rel="noopener noreferrer" class="underline underline-offset-2 hover:opacity-80">{it.text}</a>{:else}{it.text}{/if}</p>
				{:else if it.kind === 'stderr-group'}
					<details class="py-0.5 text-xs text-muted-foreground">
						<summary class="cursor-pointer select-none hover:text-foreground">{it.lines.length} line{it.lines.length === 1 ? '' : 's'} of agent log</summary>
						<pre class="mt-1 max-h-48 overflow-auto rounded-md bg-code px-2.5 py-2 font-mono text-[11.5px] whitespace-pre-wrap">{it.lines.join('\n')}</pre>
					</details>
				{/if}
			{/each}
			{#if live && turn.liveText}
				<!-- Takes the place of the final message, which lands here when it is complete. -->
				<div class="sf-md py-1.5 text-[14.5px] leading-[1.7]"><Response content={turn.liveText} isAnimating /></div>
			{/if}
		</div>

		<!-- A fixed-height slot: while the agent is writing, the indicator hides but keeps its room, so nothing pops in and out (and moves) with every paragraph. -->
		{#if live && turn.activity && turn.activity !== 'queued'}
			{@const writing = !!turn.liveText}
			<div class="flex h-8 items-center gap-2 {writing ? 'invisible' : ''}" role="status" aria-hidden={writing}>
				<span class="size-1.5 rounded-full bg-run pulse-run"></span>
				<Shimmer as="span" class="text-[13px]" content_length={turn.activity.length}>{turn.activity}</Shimmer>
				{#if turn.reconnecting}<span class="text-xs text-queue-ink">reconnecting…</span>{/if}
			</div>
		{/if}

		{#if resultText}
			<div class="sf-md py-1.5 text-[14.5px] leading-[1.7]"><Response content={resultText} /></div>
		{/if}

		{#if turn.diff && onopendiff}
			<ChangesCard set={turn.diff.turn} onopen={(path) => onopendiff(run.id, path)} />
		{/if}

		{#if turn.result}
			<p class="tnum flex flex-wrap gap-x-3 pt-1 text-xs text-muted-foreground">
				{#if !turn.result.ok}<span class="text-err-ink">{agentName(run.agent)} reported an error{turn.result.subtype && turn.result.subtype !== 'error' ? ` (${turn.result.subtype})` : ''}</span>{/if}
				{#if turn.result.durationMs != null}<span>{durationMs(turn.result.durationMs)}</span>{/if}
				{#if turn.result.turns != null}<span>{turn.result.turns} turn{turn.result.turns === 1 ? '' : 's'}</span>{/if}
				{#if turn.result.cost != null}<span>${turn.result.cost.toFixed(2)}</span>{:else if turn.result.tokens}<span>{plural(turn.result.tokens, 'token')}</span>{/if}
			</p>
		{/if}

		{#if isReview && turn.verdict}
			<VerdictCard
				verdict={turn.verdict}
				reviewer={run.agent}
				workAgent={reviewWorkAgent}
				{isLatestReview}
				{canAct}
				{onfix}
			/>
		{:else if isReview && (run.status === 'failed' || run.status === 'stopped')}
			<div class="mt-2 flex items-start gap-2 rounded-xl border border-err/30 bg-err-soft/40 px-3.5 py-2.5 text-xs text-err-ink" role="status">
				<CircleX class="mt-0.5 size-3.5 shrink-0" />
				<div class="min-w-0 flex-1">
					<p class="font-medium">The review didn’t finish</p>
					{#if reviewError}<p class="mt-0.5 text-muted-foreground">{reviewError}</p>{/if}
				</div>
			</div>
		{/if}

		{#if !isReview && turn.reviewSkipped}
			<p class="pt-1 text-xs text-muted-foreground">{skippedText(turn.reviewSkipped)}</p>
		{/if}

		{#if finished && !live && !isPr && !isIntegrate && !isHandoff}
			<div class="flex justify-end gap-1">
				{#if onretry}
					<button
						type="button"
						onclick={onretry}
						title="Send this message again"
						class="inline-flex items-center gap-1 rounded-full bg-secondary px-2.5 py-0.5 text-xs font-medium text-foreground transition-colors hover:bg-secondary/80"
					><RefreshCw class="size-3" />Try again</button>
				{/if}
				{#if onrestore && turn.snapshot}
					<button
						type="button"
						onclick={restore}
						disabled={restoring}
						title="Put the files back to how they were before this message. The conversation carries on."
						class="inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-xs transition-colors disabled:opacity-50 {confirming ? 'bg-err-soft text-err-ink' : 'text-muted-foreground hover:bg-muted hover:text-foreground'}"
					><RotateCcw class="size-3" />{restoring ? 'Restoring…' : confirming ? 'Click again to restore' : 'Restore to before'}</button>
				{/if}
				<button
					type="button"
					onclick={() => (forking = true)}
					title="Start a new thread from here, with any agent and model"
					class="inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-xs text-muted-foreground transition-colors hover:bg-muted hover:text-foreground"
				><GitFork class="size-3" />Fork from here</button>
			</div>
			<ForkDialog bind:open={forking} {run} hasFiles={!!turn.snapshot} />
		{/if}
	</div>
</div>
