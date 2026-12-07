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

/** Maximum total reviews per thread (automatic plus the Review button). */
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

/** What the Review button says: "Review again" once the latest work run has a review. */
export function reviewButtonLabel(hasReviewOfLatestWork: boolean): string {
	return hasReviewOfLatestWork ? 'Review again' : 'Review';
}

/** Why the Review button is shown but can't be pressed now; empty when it can. */
export function reviewOffReason(s: {
	/** The run that is queued or running is a review. */
	inReview?: boolean;
	/** Something is queued or running in the thread. */
	working?: boolean;
	/** A message is on its way to the server, or couldn't be sent. */
	unsent?: boolean;
	/** Every other agent is blocked on the thread's machine. */
	noReviewer?: boolean;
}): string {
	if (s.inReview) return 'Waiting for the review to finish';
	if (s.working) return 'Waiting for the agent to finish';
	if (s.unsent) return "Your message hasn't been sent yet";
	if (s.noReviewer) return 'No other agent can review on this machine';
	return '';
}

/** Whether a thread in the task list already has a review of its latest work run. */
export function hasReviewOfLatestWork(
	summary: { review?: ReviewSummaryState | null; latest_work_id?: string | null } | null | undefined
): boolean {
	const review = summary?.review;
	// A skipped review never ran.
	if (!review?.state || review.state === 'skipped' || review.stale) return false;
	return !review.review_of || !summary?.latest_work_id || review.review_of === summary.latest_work_id;
}

/** What the page knows about an agent on the thread's machine. */
export interface ReviewerStatus {
	installed: boolean;
	signedOut?: boolean;
	/** When its usage limit resets, if it hit one. */
	limitedUntil?: string | null;
	suspended?: boolean;
}

/** Why an agent can't review on `machine` now, in a few words; empty when it can. */
export function reviewerBlocked(status: ReviewerStatus, machine: string, now: number = Date.now()): string {
	if (!status.installed) return `Not on ${machine}`;
	if (status.signedOut) return `Signed out on ${machine}`;
	if (status.limitedUntil && !(Date.parse(status.limitedUntil) <= now)) return `At its usage limit on ${machine}`;
	if (status.suspended) return `Suspended on ${machine}`;
	return '';
}

/** The agents to offer as reviewers: all but the work agent, each with why it can't review now (empty when it can). */
export function reviewerChoices<T extends { id: ReviewAgent }>(
	agents: readonly T[],
	workAgent: ReviewAgent,
	blocked: (agent: ReviewAgent) => string
): (T & { why: string })[] {
	return agents.filter((a) => a.id !== workAgent).map((a) => ({ ...a, why: blocked(a.id) }));
}

/**
 * Who reviews when no reviewer is picked: the pairing's agent, or when it can't, the first that can
 * in the server's fallback order. `null` when none can.
 */
export function likelyReviewer(
	preferred: ReviewAgent | null,
	choices: readonly { id: ReviewAgent; why: string }[]
): ReviewAgent | null {
	const free = (id: ReviewAgent) => choices.some((c) => c.id === id && !c.why);
	if (preferred && free(preferred)) return preferred;
	return FALLBACK_ORDER.find(free) ?? null;
}

/**
 * Whether a verdict card offers "Fix this" or "Start over": the verdict asks for changes, it is the
 * thread's latest review, and the person can act (their thread, nothing running or queued).
 */
export function canFix(
	verdict: VerdictValue | ReviewVerdict | string | null | undefined,
	isLatestReview: boolean,
	canAct: boolean
): boolean {
	const v = verdictValueOf(verdict);
	return (v === 'fix' || v === 'start_over') && isLatestReview && canAct;
}

/** What the button that sends a review's findings back to the work agent says. */
export function fixLabel(verdict: VerdictValue | ReviewVerdict | string | null | undefined): string {
	return verdictValueOf(verdict) === 'start_over' ? 'Start over' : 'Fix this';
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

export type ReviewChoice = 'off' | 'auto' | ReviewAgent;

export interface KnownReviewAgent {
	id: ReviewAgent;
	name: string;
}

export interface ReviewCommand {
	agent?: ReviewAgent;
	focus?: string;
}

const AGENT_NAMES: Record<ReviewAgent, string> = {
	claude: 'Claude Code',
	codex: 'Codex',
	opencode: 'opencode',
	antigravity: 'Antigravity'
};

const DEFAULT_KNOWN_AGENTS: readonly KnownReviewAgent[] = (Object.keys(AGENT_NAMES) as ReviewAgent[]).map((id) => ({
	id,
	name: AGENT_NAMES[id]
}));

const FOCUS_INTRO = 'The person who asked for this review wants you to focus on:';

function escapeRegex(s: string): string {
	return s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

/**
 * Effective choice shown in the composer's Review picker for `setting` and `workAgent`.
 * Returns the setting as it is, except naming `workAgent` itself turns into `'auto'`.
 */
export function reviewChoiceFor(
	setting: ReviewSettingValue | null | undefined,
	workAgent: ReviewAgent
): ReviewChoice {
	const choice = settingChoice(setting);
	if (choice === 'off') return 'off';
	if (choice === 'auto' || choice === workAgent) return 'auto';
	return choice;
}

/**
 * Build the `review` value for `POST /v1/runs` from a per-task override, or `undefined` when
 * using the project default. Only a choice naming `workAgent` itself turns into `'auto'`;
 * availability and usage-limit fallback happen on the server.
 */
export function reviewForRequest(
	override: ReviewSettingValue | null | undefined,
	workAgent: ReviewAgent
): 'off' | 'auto' | { agent: ReviewAgent; model: string; effort: string | null } | undefined {
	if (override === null || override === undefined) return undefined;
	const apiVal = toApiReview(override);
	if (typeof apiVal === 'object' && apiVal.agent === workAgent) return 'auto';
	return apiVal;
}

/** Short label on the composer's Review pill: "Review: Off", "Review: Auto", or "Review: Codex". */
export function reviewPillLabel(choice: ReviewChoice): string {
	if (choice === 'off') return 'Review: Off';
	if (choice === 'auto') return 'Review: Auto';
	return `Review: ${AGENT_NAMES[choice]}`;
}

/** Filter local slash commands by name prefix (case-insensitive), never by description. */
export function matchLocalCommands<T extends { name: string }>(commands: readonly T[], query: string): T[] {
	const q = query.toLowerCase();
	if (!q) return [...commands];
	return commands.filter((c) => c.name.toLowerCase().startsWith(q));
}

/**
 * Extract the on-demand review focus note from a review run's task prompt.
 * Reads the quoted lines (`> ...`) that follow the focus intro paragraph, or returns `null`.
 */
export function focusNoteFromTask(task: string | null | undefined): string | null {
	if (!task) return null;
	const lines = task.replace(/\r\n/g, '\n').split('\n');
	let introIdx = -1;
	for (let k = lines.length - 1; k >= 0; k--) {
		if (lines[k].trim() === FOCUS_INTRO) {
			introIdx = k;
			break;
		}
	}
	if (introIdx < 0) return null;

	let i = introIdx + 1;
	while (i < lines.length && !lines[i].trim()) i++;
	if (i >= lines.length || !lines[i].startsWith('>')) return null;

	const quoted: string[] = [];
	while (i < lines.length && lines[i].startsWith('>')) {
		quoted.push(lines[i].replace(/^> ?/, ''));
		i++;
	}
	const note = quoted.join('\n').trim();
	return note || null;
}

/**
 * Parse a `/review` command typed in the reply composer.
 * Returns `null` when `text` is not the command (must start with `/review` followed by
 * end of text or whitespace; `/reviewer` is not the command).
 * Matches an optional agent by id or display name (case-insensitive, including two-word
 * names like "claude code"), with any remaining text as the focus note.
 */
export function parseReviewCommand(
	text: string,
	knownAgents: readonly KnownReviewAgent[] = DEFAULT_KNOWN_AGENTS
): ReviewCommand | null {
	const trimmed = text.trim();
	const match = /^\/review(?:$|\s+([\s\S]*))$/i.exec(trimmed);
	if (!match) return null;
	const rest = (match[1] ?? '').trim();
	if (!rest) return {};

	const candidates: { id: ReviewAgent; words: string[]; len: number }[] = [];
	for (const agent of knownAgents) {
		for (const raw of [agent.name, agent.id]) {
			const words = raw.trim().toLowerCase().split(/\s+/).filter(Boolean);
			if (words.length) candidates.push({ id: agent.id, words, len: words.join(' ').length });
		}
	}
	// Longer names first so "claude code" matches before "claude".
	candidates.sort((a, b) => b.words.length - a.words.length || b.len - a.len);

	for (const c of candidates) {
		const re = new RegExp(`^${c.words.map(escapeRegex).join('\\s+')}(?:$|\\s+([\\s\\S]*))$`, 'i');
		const hit = re.exec(rest);
		if (hit) {
			const focus = (hit[1] ?? '').trim();
			return focus ? { agent: c.id, focus } : { agent: c.id };
		}
	}

	return { focus: rest };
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
