// Agent files onboarding, the parts that outlive a dialog: the pull request to open once the
// files are written, and surveys whose questions haven't been answered yet. Both are kept in
// this browser, so a reload doesn't lose them.

import { toast } from 'svelte-sonner';
import { goto } from '$app/navigation';
import { api, ApiError } from './api';
import { canOpenPr, prStep } from './agentFiles';
import { defaultModel, hasAgent, MODELS, modelValid } from './format';
import { isSignedOut } from './signin.svelte';
import { fleet } from './state.svelte';
import type { AgentId, PrOptions, Run, RunSummary, Worker } from './types';

const POLL_MS = 10_000;
/** Nothing is kept longer than this. */
const KEEP_MS = 7 * 86_400_000;
const AGENT_ORDER: AgentId[] = ['claude', 'codex', 'antigravity', 'opencode'];

function loadStorage(key: string): string {
	try {
		return localStorage.getItem(key) ?? '';
	} catch {
		return '';
	}
}

/** The model last picked for an agent in the composer. */
function savedModel(agent: AgentId): string {
	const m = loadStorage(agent === 'claude' ? 'sidefleet_model' : `sidefleet_model_${agent}`);
	if (agent === 'claude') {
		const alias = MODELS.find((x) => m === x.id || m.startsWith(`claude-${x.id}-`));
		return alias?.id ?? defaultModel(agent);
	}
	return m && modelValid(agent, m) ? m : defaultModel(agent);
}

/** Pick the saved agent if this machine has it signed in, else the first of claude, codex, antigravity, opencode. */
export function pickAgentFor(w: Worker): { agent: AgentId; model: string } | null {
	const usable = (a: AgentId) => hasAgent(w, a) && !isSignedOut(w, a);
	const saved = loadStorage('sidefleet_agent');
	const agent = AGENT_ORDER.find((a) => a === saved && usable(a)) ?? AGENT_ORDER.find(usable);
	return agent ? { agent, model: savedModel(agent) } : null;
}

/** A list kept in this browser. Read afresh every time, so one tab never writes over another's changes. */
class Kept<T extends { at: number }> {
	#key: string;
	#memory: T[] = [];

	constructor(key: string) {
		this.#key = key;
	}

	read(): T[] {
		try {
			const raw = JSON.parse(localStorage.getItem(this.#key) ?? '[]');
			this.#memory = Array.isArray(raw) ? raw : [];
		} catch {
			/* storage blocked: lasts for this tab only */
		}
		return this.#memory.filter((x) => Date.now() - x?.at < KEEP_MS);
	}

	write(items: T[]) {
		this.#memory = items;
		try {
			localStorage.setItem(this.#key, JSON.stringify(items));
		} catch {
			/* storage blocked: lasts for this tab only */
		}
	}
}

/** The org a run was started in, to ask for it again after switching; '' with the developer key. */
const orgNow = () => (fleet.me?.user ? (fleet.org?.id ?? '') : '');

/** A read-only survey whose questions are still to be answered. */
interface Survey {
	repo: string;
	org: string;
	runId: string;
	/** The machine's name. */
	machine: string;
	at: number;
}

class Surveys {
	#kept = new Kept<Survey>('sidefleet_agent_files_surveys');

	find(repo: string): Survey | undefined {
		return this.#kept.read().find((s) => s.repo === repo && s.org === orgNow());
	}

	keep(repo: string, runId: string, machine: string) {
		this.drop(repo);
		this.#kept.write([...this.#kept.read(), { repo, org: orgNow(), runId, machine, at: Date.now() }]);
	}

	drop(repo: string) {
		this.#kept.write(this.#kept.read().filter((s) => s.repo !== repo || s.org !== orgNow()));
	}
}

export const surveys = new Surveys();

interface WatchedPr {
	runId: string;
	rootId: string;
	org: string;
	body: string;
	at: number;
}

/** Worth asking again: the connection dropped, or something that passes (signed out, plan limit, busy thread, server trouble). */
const passing = (e: unknown) => !(e instanceof ApiError) || [402, 409, 429].includes(e.status) || e.status >= 500;

class AgentFilesPr {
	#kept = new Kept<WatchedPr>('sidefleet_agent_files_pr');
	#lookedAt = new Map<string, number>();
	#looking = new Set<string>();

	/** Open a pull request once run `runId` of thread `rootId` succeeds, if the repo has somewhere to open one. */
	watch(runId: string, rootId: string, repo: string, body: string) {
		if (!canOpenPr(repo)) return;
		this.#kept.write([...this.#kept.read(), { runId, rootId, org: orgNow(), body, at: Date.now() }]);
	}

	/** Look at the watched runs, each at most every 10 seconds and not while the list says its thread is going. */
	check(runs: RunSummary[]) {
		const now = Date.now();
		for (const item of this.#kept.read()) {
			const status = runs.find((r) => r.id === item.rootId)?.thread_status;
			if (status === 'queued' || status === 'running') continue;
			if (this.#looking.has(item.runId) || now - (this.#lookedAt.get(item.runId) ?? 0) < POLL_MS) continue;
			this.#lookedAt.set(item.runId, now);
			this.#looking.add(item.runId);
			void this.#settle(item).finally(() => this.#looking.delete(item.runId));
		}
	}

	// The thread itself says whether a pull request was already asked for, so it is asked for once
	// even with several tabs open, or when the answer to an earlier request got lost. The run
	// stays watched until then.
	async #settle(item: WatchedPr) {
		const headers: Record<string, string> = item.org ? { 'X-Sidefleet-Org': item.org } : {};
		try {
			const step = prStep(await api<Run[]>(`/v1/runs/${item.rootId}/thread`, { headers }), item.runId);
			if (step === 'wait') return;
			if (step === 'open') {
				const opts: PrOptions = { title: 'Add agent files', body: item.body };
				await api(`/v1/runs/${item.rootId}/pr`, { method: 'POST', headers, body: JSON.stringify(opts) });
				void fleet.refresh();
			}
			this.#drop(item.runId);
		} catch (e) {
			if (passing(e)) return;
			this.#drop(item.runId);
			// The task was deleted: nothing to open one from.
			if ((e as ApiError).status === 404) return;
			toast.error('Could not open the agent files pull request', {
				description: (e as Error).message,
				action: { label: 'Open task', onClick: () => void goto('#/runs/' + item.rootId) }
			});
		}
	}

	#drop(runId: string) {
		this.#lookedAt.delete(runId);
		this.#kept.write(this.#kept.read().filter((x) => x.runId !== runId));
	}
}

export const agentFilesPr = new AgentFilesPr();
