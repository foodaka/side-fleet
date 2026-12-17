import { api } from './api';
import { followRun } from './sse';
import { fleet } from './state.svelte';
import type { AgentId, ApprovalStatus, MergeMethod, PrOptions, ReviewSetting, Run, RunEvent, Verdict, VerdictKind } from './types';
import { agentName } from './format';
import { MAX_REVIEWS } from './review';
import { dropsSession, isTerminalStatus, mapLimit, nextRunStatus, reconcileLoadedRun } from './threadReplay';
import type { DiffSet } from './diff/parse';
import type { AttachedPayload } from './attach.svelte';
import type { PageRef } from './page';

/** The tool an agent shows an HTML page with (see `page.ts`). */
export const SHOW_HTML_TOOL = 'mcp__sidefleet__show_html';

/** A file the user attached, stored on the control plane (`GET /v1/files/:id`, always a download). */
export interface FileRef {
	id: string;
	name: string;
	media_type: string;
	bytes: number;
}

/** An image from a tool result, stored on the control plane (`GET /v1/images/:id`). */
export interface ImageRef {
	id: string;
	media_type: string;
	bytes: number;
}

export type Item =
	| { kind: 'text'; key: string; text: string; at: string }
	| {
			kind: 'tool';
			key: string;
			id: string;
			name: string;
			summary: string;
			output: string | null;
			isError: boolean;
			truncated: boolean;
			images: ImageRef[];
			/** The HTML page a `show_html` call showed. */
			page: PageRef | null;
			at: string;
	  }
	| {
			/** A tool call waiting for (or given) your decision: "Ask me", or held by a policy. */
			kind: 'approval';
			key: string;
			id: string;
			runId: string;
			name: string;
			summary: string;
			input: Record<string, any>;
			status: ApprovalStatus;
			message: string | null;
			decidedBy: string | null;
			expiresAt: string;
			at: string;
			/** `policy` when a policy held it; `ask` for the "Ask me" permission mode. */
			holdKind: 'ask' | 'policy';
			policy: { id: string; name: string } | null;
			/** What to do instead, in one sentence. */
			guidance: string | null;
			/** The command it wants to run, redacted. */
			command: string | null;
	  }
	| {
			/** A call a policy blocked (`denied`), or in watch mode one it would have held or blocked (`noted`). */
			kind: 'policy';
			key: string;
			outcome: 'denied' | 'noted';
			/** For `noted`: what enforcing would have done. */
			would: 'deny' | 'require_approval' | null;
			name: string;
			command: string;
			policy: { id: string; name: string } | null;
			reason: string | null;
			guidance: string | null;
			at: string;
	  }
	| {
			/** The run went back in the queue because its agent's sign-in expired on the machine. */
			kind: 'signed_out';
			key: string;
			agent: AgentId;
			machine: string;
			workerId: string | null;
			/** What happens to the task now, from the control plane. */
			note: string;
			/** A machine took the task again since. */
			resumed: boolean;
			at: string;
	  }
	| { kind: 'note'; key: string; tone: 'muted' | 'err' | 'ok'; text: string; at: string; href?: string }
	| { kind: 'stderr'; key: string; text: string; at: string };

/** A message you just sent that the server hasn't taken yet, or couldn't. It shows at once, in place of its turn. */
export interface Outgoing {
	key: string;
	text: string;
	status: 'sending' | 'failed';
	error: string | null;
}

export interface Turn {
	run: Run;
	items: Item[];
	/** Shown above the narration: where and how it ran. */
	machine: string | null;
	branch: string | null;
	workspaceNote: string | null;
	/** Where a new task branch started, e.g. origin/main at a commit. */
	startedFrom: { ref: string; commit: string } | null;
	/** Latest checkpoint pushed to origin (failover runs). */
	checkpoint: string | null;
	/** For a moved run: the machine that dropped it. */
	movedFrom: string | null;
	command: string | null;
	sessionModel: string | null;
	/** What the agent is doing right now, while it runs. */
	activity: string | null;
	result: {
		ok: boolean;
		text: string;
		subtype: string;
		durationMs: number | null;
		turns: number | null;
		cost: number | null;
		/** Tokens used, for agents that report no cost (Codex). */
		tokens: number | null;
		/** How full the agent's context window was at the end; null when the agent didn't say. */
		context: Context | null;
	} | null;
	lastText: string;
	/** The text the agent is writing right now, until its final message replaces it. Never stored. */
	liveText: string;
	reconnecting: boolean;
	/** What this turn changed, and everything the thread has changed so far (null: same as `turn`). */
	diff: { turn: DiffSet; total: DiffSet | null } | null;
	/** Snapshots (commits) of the files before and after this turn, to restore to or fork from. */
	snapshot: { before: string; after: string } | null;
	/** On a review run: fallback details when another reviewer stepped in (`review_started`). */
	reviewStarted: { agent: AgentId; wanted: AgentId | null; fellBack: boolean; machine: string | null } | null;
	/** On a review run: the parsed verdict (`run.verdict` or `review_verdict` event). */
	verdict: Verdict | null;
	/** On a work run: why an automatic review was skipped (`review_skipped` event). */
	reviewSkipped: { reason: string; wanted: AgentId | null; machine: string | null } | null;
}

/** Tokens in the agent's context window, and the window's size when known. */
export interface Context {
	used: number;
	limit: number | null;
}

function newTurn(run: Run): Turn {
	return {
		run,
		items: [],
		machine: run.worker_id,
		branch: null,
		workspaceNote: null,
		startedFrom: null,
		checkpoint: null,
		movedFrom: null,
		command: null,
		sessionModel: null,
		activity: run.status === 'queued' ? 'queued' : null,
		result: null,
		lastText: '',
		liveText: '',
		reconnecting: false,
		diff: null,
		snapshot: null,
		reviewStarted: null,
		verdict: run.verdict ?? null,
		reviewSkipped: null
	};
}

/** A conversation: the root run plus its follow-ups, each streamed into a Turn. */
export class Thread {
	runs = $state<Run[]>([]);
	turns = $state<Turn[]>([]);
	error = $state<string | null>(null);
	/** Messages on their way: shown straight away, then replaced by their turn once the server has them. */
	outbox = $state<Outgoing[]>([]);
	#abort = new AbortController();
	#bodies = new Map<string, Record<string, unknown>>();
	/** The id the server gave a message that went through, if loading its run failed (a retry must not send it twice). */
	#sent = new Map<string, string>();
	/** Messages go out one at a time, so they queue in the order they were sent. */
	#sending: Promise<void> = Promise.resolve();

	root = $derived(this.runs[0] ?? null);
	latest = $derived(this.runs[this.runs.length - 1] ?? null);
	live = $derived(!!this.latest && (this.latest.status === 'queued' || this.latest.status === 'running'));
	/** The message being worked on: the running one, else the latest (messages can wait behind it). */
	current = $derived(this.runs.findLast((r) => r.status === 'running') ?? this.latest);
	/** How many tool calls wait for someone's OK right now (on the running message). */
	held = $derived(this.live ? this.turns.reduce((n, t) => n + t.items.filter((i) => i.kind === 'approval' && i.status === 'pending').length, 0) : 0);
	branch = $derived(this.turns.findLast((t) => t.branch)?.branch ?? null);
	machine = $derived(this.turns.findLast((t) => t.machine)?.machine ?? this.runs.findLast((r) => r.worker_id)?.worker_id ?? null);
	hasSession = $derived(this.runs.some((r) => !!r.session_id));
	/** How many review runs have already run or been queued in this thread. */
	reviewCount = $derived(this.runs.filter((r) => !!r.review_of).length);
	/** The latest non-review agent run in the thread. */
	latestWork = $derived(this.runs.findLast((r) => r.kind === 'agent' && !r.review_of) ?? null);
	/** The latest review of the latest work run; null when that run has none. */
	latestReview = $derived.by((): Run | null => {
		const work = this.latestWork;
		return work ? (this.runs.findLast((r) => r.review_of === work.id) ?? null) : null;
	});
	/** Whether the Review button is offered: latest run finished, latest work run succeeded, under cap. */
	canReviewNow = $derived(
		!this.live &&
			!!this.latest &&
			isTerminal(this.latest) &&
			this.latestWork?.status === 'succeeded' &&
			this.reviewCount < MAX_REVIEWS
	);
	/** Everything the thread has changed: the latest turn that changed anything knows the total. */
	changes = $derived.by(() => {
		const d = this.turns.findLast((t) => t.diff)?.diff;
		return d ? (d.total ?? d.turn) : null;
	});
	/**
	 * How full the session's context is, after the latest message its agent finished
	 * (one still running only adds to it). Null before any; `unknown` when it didn't say.
	 */
	context = $derived.by((): { agent: AgentId; context: Context | null } | null => {
		const t = this.turns.findLast((t) => t.run.kind === 'agent' && !t.run.review_of && t.result);
		return t ? { agent: t.run.agent, context: t.result!.context } : null;
	});

	async load(id: string) {
		const signal = this.#abort.signal;
		// Fetch runs and stored events together: runs paint the header at once, while events
		// build every turn off-screen so statuses never flash and the scroll stays steady.
		const eventsReq = api<RunEvent[]>(`/v1/runs/${id}/thread/events`, { signal }).catch(() => null);
		let runs: Run[];
		try {
			runs = await api<Run[]>(`/v1/runs/${id}/thread`, { signal });
		} catch (e) {
			if (signal.aborted) return;
			this.error = (e as Error).message;
			return;
		}
		if (signal.aborted) return;
		this.runs = runs;

		const builtRuns = runs.map((r) => ({ ...r }));
		const builtTurns = builtRuns.map(newTurn);
		const byRun = new Map<string, number>();
		builtRuns.forEach((r, i) => byRun.set(r.id, i));
		const lastSeqs = new Array<number>(builtRuns.length).fill(-1);
		const sawTerminal = new Array<boolean>(builtRuns.length).fill(false);
		const movedTo: string[] = [];

		const applyOffline = (i: number, ev: RunEvent) => {
			apply(builtTurns[i], builtRuns[i], ev);
			if (ev.seq > lastSeqs[i]) lastSeqs[i] = ev.seq;
			if (ev.kind === 'status' && ev.payload?.status && isTerminalStatus(ev.payload.status)) sawTerminal[i] = true;
			if (ev.kind === 'status' && ev.payload?.moved_to && !byRun.has(ev.payload.moved_to)) movedTo.push(ev.payload.moved_to);
			if ((ev.kind === 'pull_request' || ev.kind === 'merged') && builtRuns[0] && !builtRuns[0].pr && ev.payload?.url) {
				const { url, number, state } = ev.payload;
				builtRuns[0].pr = { url, number, state: state ?? (ev.kind === 'merged' ? 'merged' : 'open') };
			}
		};

		const batch = await eventsReq;
		if (signal.aborted) return;

		if (batch) {
			for (const ev of batch) {
				const i = byRun.get(ev.run_id);
				if (i !== undefined) applyOffline(i, ev);
			}
			// If a run finished between /thread/events and /thread, finish its tail off-screen.
			const incompleteTerminal = builtRuns
				.map((_, i) => (isTerminal(runs[i]) && !sawTerminal[i] ? i : -1))
				.filter((i) => i >= 0);
			if (incompleteTerminal.length) {
				await mapLimit(incompleteTerminal, 6, (i) =>
					followRun(builtRuns[i].id, (ev) => applyOffline(i, ev), signal, undefined, lastSeqs[i])
				);
			}
		} else {
			// Older control plane without /thread/events: replay finished turns in parallel off-screen.
			const terminal = builtRuns.map((r, i) => (isTerminal(r) ? i : -1)).filter((i) => i >= 0);
			await mapLimit(terminal, 6, (i) =>
				followRun(builtRuns[i].id, (ev) => applyOffline(i, ev), signal)
			);
		}
		if (signal.aborted) return;

		for (let i = 0; i < builtRuns.length; i++) {
			const { terminal } = reconcileLoadedRun(runs[i], builtRuns[i]);
			if (terminal) {
				builtTurns[i].activity = null;
				builtTurns[i].liveText = '';
			} else if (builtRuns[i].worker_id && !builtTurns[i].machine) {
				builtTurns[i].machine = builtRuns[i].worker_id;
			}
		}

		// Commit the full history in one update, keeping anything sent while it loaded.
		const extraRuns = this.runs.filter((r) => !byRun.has(r.id));
		const extraTurns = this.turns.filter((t) => !byRun.has(t.run.id));
		this.runs = [...builtRuns, ...extraRuns];
		for (let i = 0; i < builtTurns.length; i++) builtTurns[i].run = this.runs[i];
		this.turns = [...builtTurns, ...extraTurns];

		// Follow only runs that are still live, picking up right after what we already loaded.
		let justFinishedWork = false;
		for (let i = 0; i < builtRuns.length; i++) {
			if (!isTerminal(this.runs[i])) {
				void this.#follow(i, lastSeqs[i]);
			} else if (!isTerminal(runs[i]) && this.runs[i].kind === 'agent' && !this.runs[i].review_of) {
				justFinishedWork = true;
			}
		}
		for (const moved of movedTo) void this.#adopt(moved);
		if (justFinishedWork) {
			void fleet.refresh();
			void this.sync();
		}
	}

	/**
	 * Send a follow-up on the same session. While a message runs, it waits behind it.
	 * With another agent the thread switches to it: it starts its own session with the conversation so far.
	 * Returns at once: the message sits in `outbox` until the server has it, or says why it couldn't.
	 */
	reply(text: string, permission?: string, attached: AttachedPayload = { images: [], files: [] }, agent?: { agent: AgentId; model: string }, effort?: string) {
		const body: Record<string, unknown> = { task: text };
		if (permission) body.permission_mode = permission;
		// '' goes back to the agent's default; absent keeps the thread's.
		if (effort !== undefined) body.effort = effort;
		if (agent) Object.assign(body, agent);
		if (attached.images.length) body.images = attached.images;
		if (attached.files.length) body.files = attached.files;
		const key = crypto.randomUUID();
		this.#bodies.set(key, body);
		this.outbox.push({ key, text, status: 'sending', error: null });
		this.#deliver(key);
	}

	/** Try a message that failed again. */
	retry(key: string) {
		const m = this.outbox.find((x) => x.key === key);
		if (!m || m.status !== 'failed') return;
		m.status = 'sending';
		m.error = null;
		this.#deliver(key);
	}

	/** Drop a message that failed. */
	discard(key: string) {
		this.outbox = this.outbox.filter((x) => x.key !== key);
		this.#bodies.delete(key);
		this.#sent.delete(key);
	}

	#deliver(key: string) {
		this.#sending = this.#sending.then(async () => {
			try {
				let id = this.#sent.get(key);
				if (!id) {
					const root = this.root!;
					const r = await api<{ id: string }>(`/v1/runs/${root.id}/messages`, { method: 'POST', body: JSON.stringify(this.#bodies.get(key)) });
					id = r.id;
					this.#sent.set(key, id);
				}
				const run = await api<Run>(`/v1/runs/${id}`);
				if (this.#abort.signal.aborted) return;
				// Swap in one go, so the bubble never blinks out or shows twice (and skip if sync() already adopted it).
				if (!this.runs.some((x) => x.id === run.id)) {
					this.runs.push(run);
					this.turns.push(newTurn(run));
					void this.#follow(this.runs.length - 1);
				}
				this.outbox = this.outbox.filter((x) => x.key !== key);
				this.#bodies.delete(key);
				this.#sent.delete(key);
				void fleet.refresh();
			} catch (e) {
				const m = this.outbox.find((x) => x.key === key);
				if (m) {
					m.status = 'failed';
					m.error = (e as Error).message;
				}
			}
		});
	}

	/** Put the files back to how they were before `runId` started; the session carries on. */
	async restore(runId: string) {
		await this.#action(`/v1/runs/${runId}/restore`);
	}

	/** Merge the thread's branch into its room's branch. */
	async integrate() {
		await this.#action(`/v1/runs/${this.root!.id}/integrate`);
	}

	/** Push the branch and open a pull request for it (or update the open one). */
	async openPr(opts?: PrOptions) {
		await this.#action(`/v1/runs/${this.root!.id}/pr`, opts);
	}

	/** Merge the open pull request on GitHub, from the thread's machine. */
	async mergePr(method: MergeMethod) {
		await this.#action(`/v1/runs/${this.root!.id}/pr/merge`, { method });
	}

	/** Have the machine look at the pull request again now rather than in a few minutes. */
	async checkPr() {
		await api(`/v1/runs/${this.root!.id}/pr/check`, { method: 'POST' });
	}

	/** Start a cross-model review now on this finished thread. */
	async startReview(opts?: { agent?: AgentId; model?: string; effort?: string | null; focus?: string }) {
		const body: Record<string, unknown> = {};
		if (opts?.agent) body.agent = opts.agent;
		if (opts?.model !== undefined) body.model = opts.model;
		if (opts?.effort !== undefined) body.effort = opts.effort;
		if (opts?.focus?.trim()) body.focus = opts.focus.trim();
		const r = await api<{ id: string }>(`/v1/runs/${this.root!.id}/review`, {
			method: 'POST',
			body: JSON.stringify(body)
		});
		// It is started now: not being able to show its run yet isn't a failure to start.
		try {
			await this.#adopt(r.id);
		} catch {
			void this.sync();
		}
		void fleet.refresh();
	}

	/** Send the latest review's findings to the agent that did the work; the server writes the message. */
	async fix() {
		const review = this.latestReview;
		if (!review) throw new Error('There is no review of the latest work.');
		const r = await api<{ id: string }>(`/v1/runs/${review.id}/fix`, { method: 'POST' });
		// It is sent now: not being able to show its run yet isn't a failure to send.
		try {
			await this.#adopt(r.id);
		} catch {
			void this.sync();
		}
		void fleet.refresh();
	}

	/** Change whether this thread is reviewed when future work runs finish. */
	async setReview(setting: ReviewSetting) {
		if (!this.root) return;
		const updated = await api<Run>(`/v1/runs/${this.root.id}/review`, {
			method: 'PUT',
			body: JSON.stringify({ review: setting })
		});
		if (this.runs[0]) {
			const nextReview = updated && typeof updated === 'object' && 'review' in updated ? updated.review : setting;
			this.runs[0] = { ...this.runs[0], review: nextReview };
			if (this.turns[0]) this.turns[0].run = this.runs[0];
		}
		void fleet.refresh();
	}

	/** Pick up follow-up runs queued on the server (such as an automatic review after a work run finishes). */
	async sync() {
		const root = this.root;
		if (!root || this.#abort.signal.aborted) return;
		try {
			const latest = await api<Run[]>(`/v1/runs/${root.id}/thread`);
			if (this.#abort.signal.aborted) return;
			const known = new Set(this.runs.map((r) => r.id));
			for (const r of latest) {
				if (known.has(r.id)) continue;
				this.runs.push(r);
				this.turns.push(newTurn(r));
				void this.#follow(this.runs.length - 1);
			}
		} catch {
			/* keep what we have */
		}
	}

	async #action(path: string, body?: object) {
		const r = await api<{ id: string }>(path, { method: 'POST', body: body ? JSON.stringify(body) : undefined });
		const run = await api<Run>(`/v1/runs/${r.id}`);
		if (this.#abort.signal.aborted || this.runs.some((x) => x.id === run.id)) return;
		this.runs.push(run);
		this.turns.push(newTurn(run));
		void this.#follow(this.runs.length - 1);
	}

	/** Stop everything: drop the waiting messages first so none starts once the running one ends. */
	async stop() {
		const pending = this.runs.filter((r) => !isTerminal(r)).reverse();
		for (const r of pending) await api(`/v1/runs/${r.id}/stop`, { method: 'POST' });
	}

	/** Send now: stop the running message so the waiting ones go next, in the same session. */
	async interrupt() {
		for (const r of this.runs.filter((r) => r.status === 'running'))
			await api(`/v1/runs/${r.id}/stop`, { method: 'POST' });
	}

	/** Start a task scheduled for later right away. */
	async startNow(id: string) {
		const r = await api<Run>(`/v1/runs/${id}/start-now`, { method: 'POST' });
		const run = this.runs.find((x) => x.id === id);
		if (run) run.start_at = r.start_at ?? null;
	}

	/** Drop one waiting message. */
	async cancel(id: string) {
		await api(`/v1/runs/${id}/stop`, { method: 'POST' });
	}

	/** Approve or deny a tool call the agent is waiting on. The event stream confirms it. */
	async decide(item: Extract<Item, { kind: 'approval' }>, approve: boolean) {
		const a = await api<{ status: ApprovalStatus; decided_by: string | null; message: string | null }>(
			`/v1/runs/${item.runId}/approvals/${item.id}/${approve ? 'approve' : 'deny'}`,
			{ method: 'POST' }
		);
		item.status = a.status;
		item.decidedBy = a.decided_by;
		item.message = a.message;
	}

	/** Whether this run is a message waiting for an earlier one to finish. */
	waiting(id: string) {
		const i = this.runs.findIndex((r) => r.id === id);
		return i > 0 && this.runs[i].status === 'queued' && this.runs.slice(0, i).some((r) => !isTerminal(r));
	}

	/** Whether this failed turn can be sent again with one click. */
	canRetry(turn: Turn) {
		const r = turn.run;
		return (
			!this.live &&
			this.latest?.id === r.id &&
			r.kind === 'agent' &&
			!r.review_of &&
			r.status === 'failed' &&
			r.task.trim().length > 0 &&
			!r.images?.length &&
			!r.files?.length
		);
	}

	dispose() {
		this.#abort.abort();
	}

	async #adopt(id: string) {
		if (this.runs.some((r) => r.id === id)) return;
		const run = await api<Run>(`/v1/runs/${id}`);
		if (this.#abort.signal.aborted || this.runs.some((r) => r.id === id)) return;
		this.runs.push(run);
		this.turns.push(newTurn(run));
		void this.#follow(this.runs.length - 1);
	}

	#follow(i: number, fromSeq = -1) {
		const live = !isTerminal(this.runs[i]);
		return followRun(
			this.runs[i].id,
			(ev) => {
				const turn = this.turns[i];
				const run = this.runs[i];
				if (!turn || !run) return;
				turn.reconnecting = false;
				apply(turn, run, ev);
				// The machine dropped and the run was queued again elsewhere: follow the new run too.
				if (ev.kind === 'status' && ev.payload?.moved_to) void this.#adopt(ev.payload.moved_to);
				if ((ev.kind === 'pull_request' || ev.kind === 'merged') && this.root && ev.payload?.url) {
					const { url, number, state } = ev.payload;
					this.root.pr = { url, number, state: state ?? (ev.kind === 'merged' ? 'merged' : 'open') };
				}
			},
			this.#abort.signal,
			() => {
				if (this.turns[i]) this.turns[i].reconnecting = true;
			},
			fromSeq
		).then(() => {
			// A run that just finished changes the lists and machine slots: refresh now, and check for an automatic review.
			if (live && !this.#abort.signal.aborted) {
				void fleet.refresh();
				if (this.runs[i]?.kind === 'agent' && !this.runs[i]?.review_of) void this.sync();
			}
		});
	}
}

const isTerminal = (r: Run) => isTerminalStatus(r.status);

const verbs: Record<string, string> = {
	Bash: 'Ran', Read: 'Read', Grep: 'Searched', Glob: 'Listed', Edit: 'Edited', Write: 'Wrote',
	MultiEdit: 'Edited', NotebookEdit: 'Edited', WebFetch: 'Fetched', WebSearch: 'Searched the web for',
	Agent: 'Delegated', Task: 'Delegated', TodoWrite: 'Updated the plan', [SHOW_HTML_TOOL]: 'Showed'
};
export const toolVerb = (name: string) => verbs[name] ?? 'Used ' + name;

function apply(t: Turn, run: Run, ev: RunEvent) {
	const p = ev.payload ?? {};
	const key = run.id + ':' + ev.seq;
	switch (ev.kind) {
		case 'status': {
			const wasTerminal = isTerminal(run);
			run.status = nextRunStatus(run.status, p.status, p.reason);
			if (dropsSession(p.status, p.reason)) run.session_id = null;
			if (p.moved_to) {
				run.finished_at ??= ev.at;
				t.activity = null;
				t.items.push({ kind: 'note', key, at: ev.at, tone: 'muted', text: `${p.lost_worker ?? t.machine ?? 'The machine'} stopped responding. Moving the task to another machine.` });
				break;
			}
			if (p.status === 'queued' && p.reason === 'signed out') {
				if (!wasTerminal) {
					t.activity = 'queued';
					run.worker_id = null;
					run.started_at = null;
				}
				t.items.push({
					kind: 'signed_out', key, at: ev.at, agent: (p.agent ?? run.agent) as AgentId, machine: p.machine ?? p.worker_id ?? 'its machine',
					workerId: p.worker_id ?? null, note: p.note ?? '', resumed: false
				});
				break;
			}
			if (p.status === 'queued') {
				if (run.status === 'queued') t.activity = 'queued';
				if (p.started_early) run.start_at = null;
				if (p.moved_from) t.movedFrom = p.lost_worker ?? null;
			}
			else if (p.status === 'running') {
				for (const it of t.items) if (it.kind === 'signed_out') it.resumed = true;
				run.started_at ??= ev.at;
				run.worker_id = p.worker_id ?? run.worker_id;
				t.machine = run.worker_id;
				if (!wasTerminal) {
					t.activity = run.kind === 'restore' ? 'Restoring the files' : run.kind === 'pr' ? 'Pushing the branch and opening a pull request' : run.kind === 'merge' ? 'Merging the pull request' : run.kind === 'integrate' ? 'Adding the changes to the room' : run.kind === 'handoff' ? 'Checking the files for secrets and sending them to the fork' : 'Starting ' + agentName(run.agent);
				}
			} else {
				run.finished_at ??= ev.at;
				t.activity = null;
				// What an integration did (commit, files or conflicts) is in its result, not its events.
				if (run.kind === 'integrate' && !run.result)
					void api<Run>(`/v1/runs/${run.id}`).then((r) => { run.result = r.result; }).catch(() => {});
				t.liveText = '';
				// Nobody can answer the agent any more.
				for (const it of t.items) if (it.kind === 'approval' && it.status === 'pending') it.status = 'cancelled';
				if (p.status !== 'succeeded' || p.reason)
					t.items.push({
						kind: 'note', key, at: ev.at,
						tone: p.status === 'succeeded' ? 'ok' : 'err',
						text: endedNote(p.status, p.reason, t.machine ?? run.worker_id)
					});
			}
			break;
		}
		case 'checkpoint':
			if (p.sha) t.checkpoint = p.sha;
			else if (p.error) t.items.push({ kind: 'note', key, tone: 'err', text: `Could not push a checkpoint: ${p.error}`, at: ev.at });
			break;
		case 'workspace':
			if (p.mode === 'worktree') {
				t.branch = p.branch;
				if (p.from) t.startedFrom = p.from;
			}
			else t.workspaceNote = p.note ?? 'in the checkout';
			break;
		case 'worktree_setup': {
			if (p.state === 'running') {
				t.activity = 'Setting up the worktree';
				break;
			}
			const did = [p.copied?.length ? `copied ${p.copied.join(', ')}` : '', p.ran ? `ran ${p.ran}` : ''].filter(Boolean).join(' and ');
			if (did) t.items.push({ kind: 'note', key, tone: 'muted', text: `Set up the worktree: ${did}`, at: ev.at });
			(p.problems ?? []).forEach((text: string, i: number) => t.items.push({ kind: 'note', key: `${key}-${i}`, tone: 'err', text: `Worktree setup: ${text}`, at: ev.at }));
			break;
		}
		case 'started':
			t.command = p.command;
			t.activity = 'Waiting for the first message';
			break;
		case 'agent_init':
			t.sessionModel = p.model;
			run.session_id = p.session_id ?? run.session_id;
			t.activity = 'Thinking';
			break;
		case 'assistant_thinking':
			t.activity = 'Thinking';
			break;
		case 'assistant_live':
			t.liveText = p.text ?? '';
			break;
		case 'assistant_text':
			t.liveText = '';
			t.lastText = p.text ?? '';
			t.items.push({ kind: 'text', key, text: p.text ?? '', at: ev.at });
			t.activity = 'Working';
			break;
		case 'tool_use':
			t.liveText = '';
			t.items.push({
				kind: 'tool', key, id: p.id, name: p.name, summary: p.summary ?? '',
				output: null, isError: false, truncated: false, images: [], page: null, at: ev.at
			});
			t.activity = p.name === SHOW_HTML_TOOL ? 'Showing a page…' : (verbs[p.name] ?? 'Using ' + p.name).replace(/ for$/, '') + '…';
			break;
		case 'tool_result': {
			const tool = t.items.findLast((x) => x.kind === 'tool' && x.id === p.tool_use_id);
			if (tool && tool.kind === 'tool') {
				tool.output = p.content ?? '';
				tool.isError = !!p.is_error;
				tool.truncated = !!p.truncated;
				tool.images = p.images ?? [];
				tool.page = p.page ?? null;
			}
			t.activity = 'Thinking';
			break;
		}
		case 'approval_requested':
			t.items.push({
				kind: 'approval', key, id: p.id, runId: run.id, name: p.tool_name, summary: p.summary ?? '',
				input: p.input ?? {}, status: p.status ?? 'pending', message: null, decidedBy: null, expiresAt: p.expires_at, at: ev.at,
				holdKind: p.kind === 'policy' ? 'policy' : 'ask', policy: p.policy ?? null, guidance: p.guidance ?? null, command: p.command ?? null
			});
			t.activity = 'Waiting for you to approve';
			break;
		case 'policy_denied':
		case 'policy_noted':
			t.items.push({
				kind: 'policy', key, outcome: ev.kind === 'policy_denied' ? 'denied' : 'noted',
				would: p.would === 'deny' || p.would === 'require_approval' ? p.would : null,
				name: p.tool_name ?? '', command: p.command ?? p.tool_name ?? '', policy: p.policy ?? null,
				reason: p.reason ?? null, guidance: p.guidance ?? null, at: ev.at
			});
			break;
		case 'approval_decided': {
			const a = t.items.find((x) => x.kind === 'approval' && x.id === p.id);
			if (a && a.kind === 'approval') {
				a.status = p.status;
				a.message = p.message ?? null;
				a.decidedBy = p.decided_by ?? null;
			}
			if (!t.items.some((x) => x.kind === 'approval' && x.status === 'pending')) t.activity = 'Thinking';
			break;
		}
		case 'result':
			t.liveText = '';
			run.session_id = p.session_id ?? run.session_id;
			t.result = {
				ok: !p.is_error,
				text: p.result && p.result !== t.lastText ? p.result : '',
				subtype: p.subtype ?? '',
				durationMs: p.duration_ms ?? null,
				turns: p.num_turns ?? null,
				cost: p.total_cost_usd ?? null,
				tokens: tokenCount(p.usage),
				context: contextOf(p.context)
			};
			t.activity = null;
			break;
		case 'snapshot':
			if (p.before && p.after) t.snapshot = { before: p.before, after: p.after };
			break;
		case 'restored':
			t.items.push({ kind: 'note', key, tone: 'ok', text: 'Restored the files', at: ev.at });
			t.activity = null;
			break;
		case 'pull_request': {
			if (typeof p.branch === 'string' && p.branch) t.branch = p.branch;
			const extra = [
				p.written ? 'the agent wrote its title and description' : '',
				p.kept_out?.length ? `left out ${listFiles(p.kept_out)}` : '',
				p.already_pushed?.length ? `${listFiles(p.already_pushed)} ${p.already_pushed.length === 1 ? 'was' : 'were'} already on the branch, so ${p.already_pushed.length === 1 ? "it's" : "they're"} in it` : ''
			].filter(Boolean).join('; ');
			const what = p.opened ? `Opened ${p.draft ? 'draft ' : ''}pull request #${p.number}` : `Pushed to pull request #${p.number}`;
			t.items.push({ kind: 'note', key, tone: 'ok', text: extra ? `${what}: ${extra}` : what, href: p.url, at: ev.at });
			t.activity = null;
			break;
		}
		case 'merged': {
			const how = p.method === 'squash' ? 'Squashed and merged' : p.method === 'rebase' ? 'Rebased and merged' : 'Merged';
			const left = p.left_behind ? `. ${p.left_behind === 1 ? "1 changed file wasn't in it and stays" : `${p.left_behind} changed files weren't in it and stay`} on the branch` : '';
			t.items.push({ kind: 'note', key, tone: 'ok', text: `${how} pull request #${p.number}${left}`, href: p.url, at: ev.at });
			t.activity = null;
			break;
		}
		case 'title':
			if (typeof p.title === 'string') run.title = p.title;
			break;
		case 'activity':
			if (typeof p.text === 'string') t.activity = p.text;
			break;
		case 'diff':
			if (p.turn) t.diff = { turn: p.turn, total: p.total ?? null };
			break;
		case 'stop_requested':
			t.activity = 'Stopping';
			break;
		case 'stopped':
			break;
		case 'stderr':
			t.items.push({ kind: 'stderr', key, text: p.text ?? '', at: ev.at });
			break;
		case 'error':
			t.items.push({ kind: 'note', key, tone: 'err', text: p.message ?? 'Error', at: ev.at });
			t.activity = null;
			break;
		case 'omitted':
			// The server refused part of the output (a firewall in front of it, most likely); the turn goes on.
			t.items.push({
				kind: 'note', key, tone: 'muted', at: ev.at,
				text: `Some of the agent's output isn't shown here: the server refused it${p.status ? ` (${p.status})` : ''}. A firewall in front of the server can mistake code or logs for an attack.`
			});
			break;
		case 'review_started':
			t.reviewStarted = {
				agent: (p.agent ?? run.agent) as AgentId,
				wanted: typeof p.wanted === 'string' ? (p.wanted as AgentId) : null,
				fellBack: !!p.fell_back,
				machine: typeof p.machine === 'string' ? p.machine : null
			};
			break;
		case 'review_verdict': {
			const kind: VerdictKind =
				p.verdict === 'ship' || p.verdict === 'fix' || p.verdict === 'start_over' || p.verdict === 'unknown'
					? p.verdict
					: 'unknown';
			const v: Verdict = {
				verdict: kind,
				summary: typeof p.summary === 'string' ? p.summary : '',
				reasons: Array.isArray(p.reasons) ? p.reasons.filter((x: unknown): x is string => typeof x === 'string') : [],
				checks: Array.isArray(p.checks)
					? p.checks
							.filter((c: unknown): c is Record<string, any> => !!c && typeof c === 'object' && typeof (c as any).name === 'string')
							.map((c) => ({ name: String(c.name), ok: !!c.ok, ...(typeof c.note === 'string' && c.note ? { note: c.note } : {}) }))
					: []
			};
			t.verdict = v;
			run.verdict = v;
			break;
		}
		case 'review_skipped':
			t.reviewSkipped = {
				reason: typeof p.reason === 'string' ? p.reason : '',
				wanted: typeof p.wanted === 'string' ? (p.wanted as AgentId) : null,
				machine: typeof p.machine === 'string' ? p.machine : null
			};
			break;
	}
}

/** What the thread says when a turn ends on its own terms or the machine's. */
function endedNote(status: string, reason: string | undefined, machine: string | null | undefined): string {
	const it = machine ?? 'The machine';
	switch (reason) {
		case 'worker unresponsive':
			return `Stopped. ${it} didn't act on Stop within a minute, so Sidefleet stopped the task here; the machine frees it the next time it checks in.`;
		case 'worker offline':
			return `Stopped. ${it} was offline, so the task was stopped here.`;
		case 'worker lost':
			return `Failed: ${it} stopped responding while the task ran.`;
		case 'worker restarted':
			return status === 'stopped' ? `Stopped. ${it} restarted while the task was stopping.` : `Failed: ${it} restarted while the task ran.`;
	}
	const head = status === 'stopped' ? 'Stopped' : status === 'failed' ? 'Failed' : 'Done';
	return reason ? `${head}: ${reason}` : head;
}

function contextOf(c: Record<string, any> | null | undefined): Context | null {
	const used = Number(c?.used);
	if (!c || !Number.isFinite(used) || used <= 0) return null;
	const limit = Number(c.limit);
	return { used, limit: Number.isFinite(limit) && limit > 0 ? limit : null };
}

/** Input plus output tokens from Codex, opencode or Antigravity usage. */
function tokenCount(u: Record<string, any> | null | undefined): number | null {
	if (!u) return null;
	const n = (Number(u.input) || 0) + (Number(u.output) || 0);
	return n || null;
}

/** A few file names, then how many more. */
function listFiles(paths: string[]): string {
	const names = paths.slice(0, 3).join(', ');
	return paths.length > 3 ? `${names} and ${paths.length - 3} more` : names;
}
