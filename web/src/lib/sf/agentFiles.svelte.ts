// Watches agent-files setup runs and asks Sidefleet to open a pull request once
// each run succeeds (at most once per run, only when the repo has a remote).

import { toast } from 'svelte-sonner';
import { api, ApiError } from './api';
import { canOpenPr } from './agentFiles';
import { defaultModel, hasAgent, MODELS, modelValid } from './format';
import { isSignedOut } from './signin.svelte';
import { fleet } from './state.svelte';
import type { AgentId, PrOptions, Run, RunStatus, RunSummary, Worker } from './types';

const STORAGE_KEY = 'sidefleet_agent_files_pr';
const POLL_MS = 10_000;
const AGENT_ORDER: AgentId[] = ['claude', 'codex', 'antigravity', 'opencode'];

export interface WatchedPr {
	runId: string;
	rootId: string;
	repo: string;
	body?: string;
}

function loadStorage(key: string): string {
	try {
		return localStorage.getItem(key) ?? '';
	} catch {
		return '';
	}
}

export function modelKey(agent: AgentId): string {
	return agent === 'claude' ? 'sidefleet_model' : `sidefleet_model_${agent}`;
}

export function savedModelFor(agent: AgentId): string {
	const m = loadStorage(modelKey(agent));
	if (agent === 'claude') {
		const alias = MODELS.find((x) => m === x.id || m.startsWith(`claude-${x.id}-`));
		return alias?.id ?? defaultModel(agent);
	}
	return m && modelValid(agent, m) ? m : defaultModel(agent);
}

/** Pick the saved agent if this machine has it signed in, else the first of claude, codex, antigravity, opencode. */
export function pickAgentFor(w: Worker): { agent: AgentId; model: string } | null {
	const usable = (a: AgentId) => hasAgent(w, a) && !isSignedOut(w, a);
	const saved = loadStorage('sidefleet_agent') as AgentId;
	const agent =
		(AGENT_ORDER.includes(saved) && usable(saved) ? saved : null) ??
		AGENT_ORDER.find(usable) ??
		null;
	if (!agent) return null;
	return { agent, model: savedModelFor(agent) };
}

function readWatched(): WatchedPr[] {
	try {
		const raw = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? '[]');
		if (!Array.isArray(raw)) return [];
		return raw.filter(
			(item): item is WatchedPr =>
				!!item &&
				typeof item === 'object' &&
				typeof item.runId === 'string' &&
				typeof item.rootId === 'string' &&
				typeof item.repo === 'string' &&
				(item.body === undefined || typeof item.body === 'string')
		);
	} catch {
		return [];
	}
}

function writeWatched(items: WatchedPr[]) {
	try {
		if (items.length) localStorage.setItem(STORAGE_KEY, JSON.stringify(items));
		else localStorage.removeItem(STORAGE_KEY);
	} catch {
		/* storage blocked: lasts for this tab only */
	}
}

class AgentFilesPr {
	items = $state<WatchedPr[]>([]);
	#lastFetch = new Map<string, number>();
	#inFlight = new Set<string>();

	constructor() {
		this.items = readWatched();
	}

	/** Remember a run so a pull request opens once it finishes successfully. */
	watch(runId: string, rootId: string, repo: string, body?: string) {
		if (!canOpenPr(repo)) return;
		if (this.items.some((x) => x.runId === runId)) return;
		this.items = [...this.items, { runId, rootId, repo, body }];
		writeWatched(this.items);
	}

	/** Check watched runs against the latest run list, polling unlisted runs at most every 10s. */
	check(runs: RunSummary[]) {
		if (!this.items.length) return;
		const byId = new Map(runs.map((r) => [r.id, r]));
		const now = Date.now();

		for (const item of [...this.items]) {
			if (!canOpenPr(item.repo)) {
				this.#drop(item.runId);
				continue;
			}
			const found = byId.get(item.runId);
			if (found) {
				this.#handleStatus(item, found.status);
				continue;
			}
			if (this.#inFlight.has(item.runId)) continue;
			if (now - (this.#lastFetch.get(item.runId) ?? 0) < POLL_MS) continue;

			this.#lastFetch.set(item.runId, now);
			this.#inFlight.add(item.runId);
			void api<Run>(`/v1/runs/${encodeURIComponent(item.runId)}`)
				.then((run) => {
					if (!this.items.some((x) => x.runId === item.runId)) return;
					this.#handleStatus(item, run.status);
				})
				.catch((err) => {
					if (err instanceof ApiError && err.status === 404) this.#drop(item.runId);
				})
				.finally(() => {
					this.#inFlight.delete(item.runId);
				});
		}
	}

	#drop(runId: string) {
		this.items = this.items.filter((x) => x.runId !== runId);
		this.#lastFetch.delete(runId);
		writeWatched(this.items);
	}

	#handleStatus(item: WatchedPr, status: RunStatus) {
		if (status === 'failed' || status === 'stopped') {
			this.#drop(item.runId);
			return;
		}
		if (status !== 'succeeded') return;

		// Remove first so a second poll or tab tick can never request the PR twice.
		this.#drop(item.runId);
		if (!canOpenPr(item.repo)) return;

		const opts: PrOptions = {
			title: 'Add agent files',
			body: item.body ?? 'Adds agent files for this repo without overwriting existing files.'
		};
		void api(`/v1/runs/${encodeURIComponent(item.rootId)}/pr`, {
			method: 'POST',
			body: JSON.stringify(opts)
		})
			.then(() => void fleet.refresh())
			.catch((err) => {
				toast.error('Could not open the pull request', {
					description: (err as Error).message
				});
			});
	}
}

export const agentFilesPr = new AgentFilesPr();
