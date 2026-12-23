import { api, authHeaders } from './api';
import { caveatFor } from './benchmarkCaveat';
import { agentModel, agentName } from './format';
import type { AgentId, Budget, RunStatus } from './types';

export interface VerdictCheck {
	name: string;
	ok: boolean;
	note?: string;
}

export interface ReviewVerdict {
	verdict: 'ship' | 'fix' | 'start_over' | string;
	summary?: string;
	reasons?: string[];
	checks?: VerdictCheck[];
}

export interface BenchmarkEntry {
	run_id: string;
	is_baseline: boolean;
	position: number;
	agent: AgentId;
	model: string;
	effort?: string;
	status: RunStatus;
	created_at: string;
	started_at?: string;
	finished_at?: string;
	duration_ms?: number;
	review_run_id?: string;
	review_status?: RunStatus;
	review_agent?: AgentId;
	review_model?: string;
	verdict?: ReviewVerdict;
	input_tokens: number;
	output_tokens: number;
	cache_read_tokens: number;
	cache_write_tokens: number;
	reasoning_tokens: number;
	cost_usd?: number;
	cost_source?: 'openrouter_key' | 'provider_reported' | 'model_priced' | 'override' | string;
	diff_files: number;
	diff_added: number;
	diff_removed: number;
	used_snapshot: boolean;
	/** Whether the review came from the benchmark's judge; absent without a fixed judge or a review. */
	judge_matches?: boolean;
	/** The reviewer was the same agent and model that did the work. */
	self_judged?: boolean;
	/** Whether the entry started from the baseline's files; absent when unknown. */
	same_start?: boolean;
}

/** The one reviewer that judges every entry in a benchmark. */
export interface BenchmarkJudge {
	agent: AgentId;
	/** Empty means the agent's default model. */
	model: string;
	effort?: string;
}

export interface BenchmarkDetail {
	id: string;
	source_run_id: string;
	repo: string;
	task: string;
	title?: string;
	reviewer?: unknown;
	judge?: BenchmarkJudge;
	/** The finished reviews came from more than one agent or model. */
	judges_differ?: boolean;
	created_at: string;
	budget?: Budget;
	judge_note?: string;
	entries: BenchmarkEntry[];
}

export interface ReplayTarget {
	agent: AgentId;
	model: string;
	effort?: string;
}

export function createBenchmark(opts: {
	repo: string;
	task: string;
	targets: ReplayTarget[];
	reviewer?: unknown;
	permissionMode?: string;
	workerId?: string;
	budget?: { cap_usd: number };
}): Promise<BenchmarkDetail> {
	return api<BenchmarkDetail>('/v1/benchmarks', {
		method: 'POST',
		body: JSON.stringify({
			repo: opts.repo,
			task: opts.task,
			targets: opts.targets.map((t) => ({
				agent: t.agent,
				model: t.model,
				effort: t.effort || undefined
			})),
			reviewer: opts.reviewer ?? 'auto',
			permission_mode: opts.permissionMode || undefined,
			worker_id: opts.workerId || undefined,
			budget: opts.budget || undefined
		})
	});
}

export function confirmBudget(id: string): Promise<Budget> {
	return api<Budget>('/v1/budgets/' + encodeURIComponent(id) + '/confirm', { method: 'POST' });
}

export function cancelBudget(id: string): Promise<Budget> {
	return api<Budget>('/v1/budgets/' + encodeURIComponent(id) + '/cancel', { method: 'POST' });
}

export function recheckBudget(id: string): Promise<Budget> {
	return api<Budget>('/v1/budgets/' + encodeURIComponent(id) + '/recheck', { method: 'POST' });
}

export function fmtMicros(micros: number): string {
	const usd = micros / 1_000_000;
	if (usd === 0 || usd >= 0.01) return '$' + usd.toFixed(2);
	return '$' + usd.toFixed(4);
}

export function replayRun(
	runId: string,
	targets: ReplayTarget[],
	reviewer: unknown = 'auto',
	workerId?: string,
	opts?: { budget?: { cap_usd: number }; allowWithoutSnapshot?: boolean }
): Promise<BenchmarkDetail> {
	return api<BenchmarkDetail>(`/v1/runs/${runId}/replay`, {
		method: 'POST',
		body: JSON.stringify({
			targets: targets.map((t) => ({
				agent: t.agent,
				model: t.model,
				effort: t.effort || undefined
			})),
			reviewer,
			worker_id: workerId || undefined,
			budget: opts?.budget || undefined,
			allow_without_snapshot: opts?.allowWithoutSnapshot || undefined
		})
	});
}

export function listBenchmarks(opts?: { repo?: string; limit?: number }): Promise<BenchmarkDetail[]> {
	const q = new URLSearchParams();
	if (opts?.repo) q.set('repo', opts.repo);
	if (opts?.limit) q.set('limit', String(opts.limit));
	const qs = q.toString();
	return api<BenchmarkDetail[]>(`/v1/benchmarks${qs ? `?${qs}` : ''}`);
}

export function getBenchmark(id: string): Promise<BenchmarkDetail> {
	return api<BenchmarkDetail>(`/v1/benchmarks/${id}`);
}

export function deleteBenchmark(id: string): Promise<null> {
	return api<null>(`/v1/benchmarks/${id}`, { method: 'DELETE' });
}

export async function downloadTrajectories(opts: {
	format: 'trajectories' | 'preferences';
	benchmarkId?: string;
	repo?: string;
	runId?: string;
}): Promise<number> {
	const q = new URLSearchParams({ format: opts.format });
	if (opts.benchmarkId) q.set('benchmark_id', opts.benchmarkId);
	if (opts.repo) q.set('repo', opts.repo);
	if (opts.runId) q.set('run_id', opts.runId);
	const res = await fetch(`/v1/export/trajectories?${q.toString()}`, {
		headers: authHeaders()
	});
	if (!res.ok) throw new Error((await res.text()) || `HTTP ${res.status}`);
	const text = await res.text();
	const count = text.trim() ? text.trim().split('\n').length : 0;
	const blob = new Blob([text], { type: 'application/x-ndjson' });
	const url = URL.createObjectURL(blob);
	const a = document.createElement('a');
	a.href = url;
	a.download = opts.format === 'preferences' ? 'sidefleet-preferences.jsonl' : 'sidefleet-trajectories.jsonl';
	document.body.appendChild(a);
	a.click();
	a.remove();
	URL.revokeObjectURL(url);
	return count;
}

export function entryIsActive(e: BenchmarkEntry): boolean {
	if (e.status === 'queued' || e.status === 'running') return true;
	if (e.review_status === 'queued' || e.review_status === 'running') return true;
	return false;
}

export function benchmarkIsActive(b: BenchmarkDetail): boolean {
	return b.entries.some(entryIsActive);
}

export function fmtDurationMs(ms?: number): string {
	if (ms == null || !Number.isFinite(ms)) return '—';
	const s = Math.round(ms / 1000);
	if (s < 60) return `${s}s`;
	const m = Math.floor(s / 60);
	const rem = s % 60;
	return rem ? `${m}m ${rem}s` : `${m}m`;
}

export function checksSummary(v?: ReviewVerdict): { pass: number; total: number } | null {
	const checks = v?.checks;
	if (!checks || !checks.length) return null;
	const pass = checks.filter((c) => c.ok === true).length;
	return { pass, total: checks.length };
}

export function verdictLabel(v?: string): string {
	if (v === 'ship') return 'Ship';
	if (v === 'fix') return 'Needs fixes';
	if (v === 'start_over') return 'Start over';
	return v ? v : '—';
}

/** `Codex · default model`, `Claude Code · Sonnet 5.5`: who reviewed, as the benchmark page names it. */
export function reviewerLabel(agent: AgentId | undefined, model?: string): string {
	return model ? agentModel(agent, model) : `${agentName(agent)} · default model`;
}

/** Why an entry's verdict might not compare with the others; see {@link caveatFor}. */
export const entryCaveat = (e: BenchmarkEntry, judge?: BenchmarkJudge) => caveatFor(e, judge, reviewerLabel);
