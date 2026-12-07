// Pure helpers for cross-model review. Kept free of imports so `node --test` can load it directly.

export type ReviewAgent = 'claude' | 'codex' | 'opencode' | 'antigravity';

export type ReviewSettingValue =
	| 'off'
	| 'auto'
	| { agent: ReviewAgent | null; model?: string; effort?: string | null };

export type Pairing = Partial<Record<ReviewAgent, ReviewAgent>>;

export type VerdictValue = 'ship' | 'fix' | 'start_over' | 'unknown';

export type VerdictTone = 'ok' | 'warn' | 'err' | 'muted';

export interface ReviewVerdict {
	verdict: VerdictValue;
	summary: string;
	reasons?: string[];
	checks?: { name: string; ok: boolean; note?: string }[];
}

export type ReviewRunState = 'running' | 'queued' | 'done' | 'failed' | 'skipped';

export interface ReviewSummaryState {
	setting?: ReviewSettingValue | null;
	state?: ReviewRunState | null;
	agent?: ReviewAgent | null;
	verdict?: ReviewVerdict | VerdictValue | null;
	review_of?: string | null;
	stale?: boolean;
}

export interface ParsedReviewState {
	state: ReviewRunState | null;
	inReview: boolean;
	agent: ReviewAgent | null;
	verdict: VerdictValue | null;
	summary: string;
	setting: ReviewSettingValue | null;
}

/** Maximum automatic reviews per thread before skipping. */
export const MAX_AUTO_REVIEWS = 3;

/** Maximum total reviews per thread (automatic plus manual "Review now"). */
export const MAX_REVIEWS = 6;

/** Fallback order when the chosen reviewer is missing or signed out on a machine. */
export const FALLBACK_ORDER: readonly ReviewAgent[] = ['codex', 'claude', 'antigravity', 'opencode'];

const KNOWN_AGENTS = new Set<string>(['claude', 'codex', 'opencode', 'antigravity']);
const KNOWN_VERDICTS = new Set<string>(['ship', 'fix', 'start_over', 'unknown']);
const KNOWN_STATES = new Set<string>(['running', 'queued', 'done', 'failed', 'skipped']);

function isAgent(v: unknown): v is ReviewAgent {
	return typeof v === 'string' && KNOWN_AGENTS.has(v);
}

/** Default reviewer for each work agent when a project hasn’t overridden it. */
export const DEFAULT_PAIRING: Record<ReviewAgent, ReviewAgent> = {
	claude: 'codex',
	antigravity: 'codex',
	codex: 'claude',
	opencode: 'claude'
};

/** The default reviewer for a work agent. */
export function defaultPairing(workAgent: ReviewAgent): ReviewAgent {
	return DEFAULT_PAIRING[workAgent] ?? (workAgent === 'codex' ? 'claude' : 'codex');
}

/** Reduce a stored or API review setting to `'off'`, `'auto'`, or a specific agent id. */
export function settingChoice(setting: ReviewSettingValue | null | undefined): 'off' | 'auto' | ReviewAgent {
	if (!setting || setting === 'off') return 'off';
	if (setting === 'auto') return 'auto';
	if (typeof setting === 'object') {
		if (isAgent(setting.agent)) return setting.agent;
		return 'auto';
	}
	return 'off';
}

/** Whether a review setting enables automatic review when a work run finishes. */
export function isReviewEnabled(setting: ReviewSettingValue | null | undefined): boolean {
	return settingChoice(setting) !== 'off';
}

/** Convert a review setting into the API request shape (`"off"`, `"auto"`, or `{ agent, model, effort }`). */
export function toApiReview(setting: ReviewSettingValue | null | undefined): 'off' | 'auto' | { agent: ReviewAgent; model: string; effort: string | null } {
	if (!setting || setting === 'off') return 'off';
	if (setting === 'auto') return 'auto';
	if (typeof setting === 'object' && isAgent(setting.agent)) {
		return {
			agent: setting.agent,
			model: setting.model ?? '',
			effort: setting.effort ?? null
		};
	}
	return 'auto';
}

/**
 * Which agent reviews `workAgent` under `setting` and an optional project `pairing`.
 * Returns `null` when review is off. A setting or pairing that names `workAgent` itself
 * falls back to the pairing (or default pairing), so an agent never reviews its own work.
 */
export function reviewerFor(
	workAgent: ReviewAgent,
	setting: ReviewSettingValue | null | undefined,
	pairing?: Pairing | null
): ReviewAgent | null {
	const choice = settingChoice(setting);
	if (choice === 'off') return null;
	if (choice !== 'auto' && choice !== workAgent) return choice;
	const paired = pairing?.[workAgent];
	if (isAgent(paired) && paired !== workAgent) return paired;
	return defaultPairing(workAgent);
}

function verdictValueOf(verdict: VerdictValue | ReviewVerdict | string | null | undefined): VerdictValue {
	const raw = typeof verdict === 'object' && verdict !== null ? verdict.verdict : verdict;
	return typeof raw === 'string' && KNOWN_VERDICTS.has(raw) ? (raw as VerdictValue) : 'unknown';
}

/** Short human label for a review verdict. */
export function verdictLabel(verdict: VerdictValue | ReviewVerdict | string | null | undefined): string {
	switch (verdictValueOf(verdict)) {
		case 'ship':
			return 'Ready to ship';
		case 'fix':
			return 'Needs fixes';
		case 'start_over':
			return 'Start over';
		default:
			return 'Unknown';
	}
}

/** Colour tone for a review verdict (`ok` green, `warn` amber, `err` red, `muted` grey). */
export function verdictTone(verdict: VerdictValue | ReviewVerdict | string | null | undefined): VerdictTone {
	switch (verdictValueOf(verdict)) {
		case 'ship':
			return 'ok';
		case 'fix':
			return 'warn';
		case 'start_over':
			return 'err';
		default:
			return 'muted';
	}
}

/**
 * Follow-up prompt sent back to the work agent when the person clicks "Send to <agent>"
 * on a `fix` or `start_over` verdict.
 */
export function fixMessage(verdict: ReviewVerdict, reviewerName: string): string {
	const who = reviewerName.trim() || 'another agent';
	const reasons = (verdict.reasons ?? []).map((r) => r.trim()).filter(Boolean);
	const summary = (verdict.summary ?? '').trim();

	if (verdict.verdict === 'start_over') {
		if (reasons.length) {
			const list = reasons.map((r) => `- ${r}`).join('\n');
			return `A review by ${who} recommended starting over for these reasons. Rethink the approach, fix them, then run the checks again:\n\n${list}`;
		}
		if (summary) {
			return `A review by ${who} recommended starting over: ${summary}\n\nRethink the approach, then run the checks again.`;
		}
		return `A review by ${who} recommended starting over. Rethink the approach based on the review above, then run the checks again.`;
	}

	if (reasons.length) {
		const list = reasons.map((r) => `- ${r}`).join('\n');
		return `A review by ${who} found these. Fix them, then run the checks again:\n\n${list}`;
	}
	if (summary) {
		return `A review by ${who} asked for fixes: ${summary}\n\nFix these, then run the checks again.`;
	}
	return `A review by ${who} asked for fixes. Address the review above, then run the checks again.`;
}

/**
 * Normalised review state for a task-list `RunSummary`.
 * Returns `null` when the summary has no review field (including older control planes)
 * or when review is off with no review activity. Suppresses stale verdicts after newer work.
 */
export function reviewState(
	summary:
		| {
				review?: ReviewSummaryState | null;
				thread_status?: string;
				latest_work_id?: string | null;
		  }
		| null
		| undefined
): ParsedReviewState | null {
	const raw = summary?.review;
	if (!raw || typeof raw !== 'object') return null;

	const state: ReviewRunState | null =
		typeof raw.state === 'string' && KNOWN_STATES.has(raw.state) ? (raw.state as ReviewRunState) : null;
	const agent: ReviewAgent | null = isAgent(raw.agent) ? raw.agent : null;
	const setting: ReviewSettingValue | null = raw.setting ?? null;
	const inReview = state === 'running' || state === 'queued';

	const staleVerdict =
		raw.stale === true ||
		(typeof raw.review_of === 'string' &&
			typeof summary?.latest_work_id === 'string' &&
			raw.review_of !== summary.latest_work_id) ||
		(!inReview && (summary?.thread_status === 'running' || summary?.thread_status === 'queued'));

	let verdict: VerdictValue | null = null;
	let summaryText = '';
	if (!staleVerdict) {
		if (typeof raw.verdict === 'string' && KNOWN_VERDICTS.has(raw.verdict)) {
			verdict = raw.verdict as VerdictValue;
		} else if (raw.verdict && typeof raw.verdict === 'object') {
			if (typeof raw.verdict.verdict === 'string' && KNOWN_VERDICTS.has(raw.verdict.verdict)) {
				verdict = raw.verdict.verdict as VerdictValue;
			}
			if (typeof raw.verdict.summary === 'string') {
				summaryText = raw.verdict.summary;
			}
		}
	}

	if (!state && !verdict && !isReviewEnabled(setting)) return null;

	return { state, inReview, agent, verdict, summary: summaryText, setting };
}

/**
 * Remove the last fenced `json` block from a review run’s text once its verdict is parsed,
 * keeping all surrounding prose and any earlier code blocks intact.
 */
export function stripVerdictBlock(text: string): string {
	const lines = text.split('\n');
	let lastStart = -1;
	let lastEnd = -1;

	let i = 0;
	while (i < lines.length) {
		const open = /^\s*(`{3,}|~{3,})([^\n]*)$/.exec(lines[i]);
		if (!open) {
			i++;
			continue;
		}
		const fence = open[1];
		const info = open[2].trim().toLowerCase();
		const ch = fence[0];
		const minLen = fence.length;
		let j = i + 1;
		while (j < lines.length) {
			const trimmed = lines[j].trim();
			if (trimmed.length >= minLen && [...trimmed].every((c) => c === ch)) break;
			j++;
		}
		if (j < lines.length) {
			if (info === 'json' || info.startsWith('json ')) {
				lastStart = i;
				lastEnd = j;
			}
			i = j + 1;
		} else {
			break;
		}
	}

	if (lastStart < 0) return text;
	const before = lines.slice(0, lastStart).join('\n').replace(/\s+$/, '');
	const after = lines.slice(lastEnd + 1).join('\n').replace(/^\s+/, '');
	if (!before) return after;
	if (!after) return before;
	return `${before}\n\n${after}`;
}
