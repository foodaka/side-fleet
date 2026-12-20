// Shapes returned by the Sidefleet control plane (crates/core/src/models.rs).

export type RunStatus = 'queued' | 'running' | 'succeeded' | 'failed' | 'stopped';

export type AgentId = 'claude' | 'codex' | 'opencode' | 'antigravity';

export interface Run {
	id: string;
	task: string;
	/** On a thread's first run: its topic, once the agent has written one (see `topic.ts`). */
	title?: string | null;
	agent: AgentId;
	/** Empty means the machine's default model (Codex, opencode, Antigravity). */
	model: string;
	/** Reasoning effort; null means the agent's default. */
	effort?: string | null;
	repo: string;
	status: RunStatus;
	worker_id: string | null;
	stop_requested: boolean;
	created_at: string;
	started_at: string | null;
	finished_at: string | null;
	result: Record<string, any> | null;
	parent_id: string | null;
	session_id: string | null;
	resume_session_id: string | null;
	pinned_worker_id: string | null;
	permission_mode: string | null;
	isolation: 'worktree' | 'checkout';
	/** Move to another machine if this one drops. */
	failover: boolean;
	/** On a run queued to replace one whose machine dropped: that run. */
	moved_from: string | null;
	/** The pushed branch a moved run continues from. */
	resume_from_branch: string | null;
	/** Images the user attached to this message. */
	images?: { id: string; media_type: string; bytes: number }[];
	/** Other files the user attached (markdown, text, code, PDFs). */
	files?: { id: string; name: string; media_type: string; bytes: number }[];
	/** `restore` runs put the thread's worktree back to a snapshot instead of running the agent;
	 * `pr` runs push the thread's branch and open a pull request. */
	kind: 'agent' | 'restore' | 'pr' | 'merge' | 'integrate' | 'handoff';
	restore_to: string | null;
	/** For a fork: the message (run) of the thread it continues from. */
	forked_from: string | null;
	fork_commit: string | null;
	/** On a thread's first run: when the thread was archived. */
	archived_at?: string | null;
	/** On a thread's first run: hidden from the list and the inbox until then (see `snooze.ts`). */
	snoozed_until?: string | null;
	/** On a thread's first run: when it was pinned to the top of the list. */
	pinned_at?: string | null;
	/** On a thread's first run: the pull request opened from its branch, as last checked. */
	pr?: PullRequest | null;
	/** Who sent this message (a user id); null for the developer key and older runs. */
	created_by?: string | null;
	/** The room this thread belongs to, if any. */
	room_id?: string | null;
	/** For an `integrate` run: the room branch it merges into. */
	context?: string | null;
	/** A task scheduled to start later: no machine picks it up before this time. */
	start_at?: string | null;
	/** On a review run: the work run it reviews. */
	review_of?: string | null;
	/** On a thread's root run: its cross-model review setting (null or 'off' = off). */
	review?: ReviewSetting | null;
	/** On a review run, once finished: the parsed verdict. */
	verdict?: Verdict | null;
}

/** How a thread or project configures cross-model review: off, automatic pairing, or a specific reviewer. */
export type ReviewSetting =
	| 'off'
	| 'auto'
	| { agent: AgentId | null; model?: string; effort?: string | null };

export type VerdictKind = 'ship' | 'fix' | 'start_over' | 'unknown';

export interface VerdictCheck {
	name: string;
	ok: boolean;
	note?: string;
}

/** What a review run concluded, stored in `runs.verdict` and sent as a `review_verdict` event. */
export interface Verdict {
	verdict: VerdictKind;
	summary: string;
	reasons?: string[];
	checks?: VerdictCheck[];
}

export type ReviewStatus = 'running' | 'queued' | 'done' | 'failed' | 'skipped';

/** Summary of a thread's review state in the task list (`RunSummary.review`). */
export interface ReviewState {
	setting?: ReviewSetting | null;
	state?: ReviewStatus | null;
	agent?: AgentId | null;
	verdict?: Verdict | VerdictKind | null;
	/** The work run this review belongs to, when reported by the control plane. */
	review_of?: string | null;
	/** True when newer work has run since this review. */
	stale?: boolean;
}

/** Per-project cross-model review defaults (`GET /v1/project-settings`). */
export interface ProjectSettings {
	repo: string;
	review?: ReviewSetting | null;
	pairing?: Partial<Record<AgentId, AgentId>> | null;
	updated_at?: string;
}

export interface PullRequest {
	url: string;
	number: number;
	state: 'open' | 'merged' | 'closed';
	// What its machine saw when it last looked; machines older than these report none of them.
	title?: string;
	/** The branch it merges into. */
	base?: string;
	draft?: boolean;
	/** Absent when the repo asks for no review. */
	review?: 'approved' | 'changes_requested' | 'review_required';
	/** GitHub can't merge it cleanly into `base`. */
	conflicts?: boolean;
	/** The checks on its last commit; absent when it has none. */
	checks?: { passed: number; failed: number; pending: number; failing?: { name: string; url?: string }[] };
}

/** What `POST /v1/runs/:id/pr` can ask for; all optional. */
export interface PrOptions {
	title?: string;
	body?: string;
	/** Have the agent write the title and description (the default when no title is given). */
	write?: boolean;
	draft?: boolean;
	/** Changed files to leave out of the commit. */
	exclude?: string[];
}

export type MergeMethod = 'squash' | 'merge' | 'rebase';

/** A pull request you authored, as one of your machines saw it on GitHub (the Pull requests page). */
export interface AuthoredPr {
	url: string;
	number: number;
	/** `owner/name`. */
	repo: string;
	title: string;
	state: PullRequest['state'];
	draft?: boolean;
	additions?: number;
	deletions?: number;
	head?: string;
	base?: string;
	author?: string;
	created_at?: string;
	updated_at?: string;
	review?: PullRequest['review'];
	checks?: PullRequest['checks'];
	/** The machine that saw it. */
	machine: string;
	/** The Sidefleet thread that opened it, if one did. */
	thread: { id: string; task: string } | null;
}

/** `GET /v1/pull-requests`. */
export interface PullRequestsPage {
	machines: { id: string; name: string; online: boolean; can_list: boolean; fetched_at: string | null; error: string | null; looking: boolean }[];
	prs: AuthoredPr[];
}

export interface RunSummary extends Omit<Run, 'review'> {
	follow_ups: number;
	thread_status: RunStatus;
	last_activity_at: string;
	/** Tool calls in the thread waiting for you to approve or deny them ("Ask me"). */
	pending_approvals?: number;
	/** What the thread's running message, else its latest, runs with: a follow-up can switch it, so `agent`, `model` and `effort` (the first message's) may be out of date. */
	latest_agent: AgentId;
	latest_model: string;
	latest_effort: string | null;
	/** The last machine to take a message of the thread. */
	latest_worker_id: string | null;
	/** Why a queued thread can't start now: its agent is suspended, or the machines that could run it are full. */
	blocked?: SuspendedBlock | BusyBlock | null;
	/** The latest non-review work run in the thread, when reported by the control plane. */
	latest_work_id?: string | null;
	/** Cross-model review state for the list; absent when off with no reviews or on older control planes. */
	review?: ReviewState | null;
}

/** Every machine that could run a queued task has all its task slots taken. */
export interface BusyBlock {
	reason: 'busy';
	machine: string;
	worker_id: string;
	busy: number;
	slots: number;
	/** How many machines could run it (all full); `machine` is the first. */
	machines: number;
	/** The tasks taking that machine's slots, those waiting for your approval first. */
	holders: { task_id: string; title: string; waiting_on_you: boolean }[];
}

export interface SuspendedBlock {
	reason: 'agent_suspended';
	/** The suspended agent's record on the control plane. */
	agent_id: string | null;
	agent: AgentId;
	agent_name: string | null;
	machine: string;
	worker_id: string;
	by: string | null;
	why: string | null;
	at: string | null;
}

export type ApprovalStatus = 'pending' | 'approved' | 'denied' | 'expired' | 'cancelled';

export interface RunEvent {
	run_id: string;
	seq: number;
	kind: string;
	payload: Record<string, any>;
	at: string;
}

export interface SystemStats {
	cpu_cores: number;
	cpu_percent: number;
	load_avg_1m: number;
	mem_total_mb: number;
	mem_used_mb: number;
	disk_total_gb: number;
	disk_free_gb: number;
	uptime_secs: number;
}

export interface Capabilities {
	/** This worker's build answers Clean up. */
	can_clean_worktrees?: boolean;
	/** This worker's build sends a thread's files to a fork on another machine. */
	can_hand_off_files?: boolean;
	/** This worker's build leaves files out of a pull request, has the agent write it, opens drafts and merges. */
	can_manage_prs?: boolean;
	/** Where this worker makes new projects (its repos folder); set by builds that can. */
	new_repos_root?: string;
	agents: {
		claude?: { version: string; signed_in: boolean; sign_in_error?: string; models?: Record<string, string> };
		codex?: { version: string; signed_in?: boolean; models?: string[] };
		/** `models` is capped; `models_total` is how many opencode reported. */
		opencode?: { version: string; models: string[]; models_total: number };
		/** Google's Antigravity CLI (`agy`); its model ids carry the effort (`gemini-4-neon-high`). */
		antigravity?: { version: string; signed_in?: boolean; models: string[] };
		ollama?: { version: string; models: string[] };
	};
	/** `id` is the project's identity across machines (normalised git remote, or the folder name). */
	repos: { name: string; path: string; id?: string; /** When the last commit in that checkout was made (newer workers). */ last_commit_at?: string }[];
	hostname: string;
	os: string;
	version: string;
	system?: SystemStats;
	slots?: { parallel: number; active: number };
	/** Agents installed here whose sign-in expired: the machine takes no tasks for them until signed in again. */
	signed_out?: SignedOut[];
	/** This machine's Sidefleet can sign agents in when the page asks. */
	can_sign_in?: boolean;
	/** This machine's Sidefleet can keep a one-year Claude Code sign-in, and remove it. */
	can_keep_signed_in?: boolean;
	/** The one-year Claude Code token this machine runs with, if it has one (never the token). */
	claude_token?: ClaudeToken | null;
}

/** A one-year Claude Code token on a machine (`claude setup-token`). */
export interface ClaudeToken {
	/** When Sidefleet saved it; absent for one set by hand. */
	saved_at?: string | null;
	/** The login of whoever made it from the page. */
	by?: string | null;
	/** It is in the machine's Sidefleet settings, so Sidefleet can remove it. */
	removable: boolean;
}

/** What a sign-in from the page does: the agent's own sign-in, or Claude Code's one-year one, or removing that. */
export type SignInMode = 'login' | 'long_lived' | 'sign_out';

/** An agent on a machine whose sign-in expired. */
export interface SignedOut {
	agent: AgentId;
	since: string;
	/** The agent's own words, one line. */
	message?: string;
}

/** Which machine and agent to sign in (from a machine, a bell item or a task). */
export interface SignInTarget {
	worker_id: string;
	machine: string;
	agent: AgentId;
	/** `login` when absent. */
	mode?: SignInMode;
}

/** `GET /v1/sign-ins/:id`: a sign-in from the page, as it goes. `link` and `user_code` are sensitive. */
export interface SignInState {
	id: string;
	agent: AgentId;
	machine: string;
	worker_id: string;
	state: 'waiting' | 'starting' | 'link' | 'needs_code' | 'working' | 'done' | 'failed';
	link: string | null;
	user_code: string | null;
	message: string | null;
	mode?: SignInMode;
	/** Tasks that waited for this agent and can start now. */
	resumed: number;
	/** After `sign_out`: whether Claude Code is still signed in on the machine with its own login. */
	signed_in?: boolean | null;
	/** The command to run on the machine instead. */
	manual: string;
}

export interface WorktreeItem {
	root_id: string;
	repo: string;
	branch: string;
	state: 'merged' | 'on_default' | 'in_use' | 'changes' | 'unmerged' | 'other_branch' | 'failed';
	bytes: number;
	/** The thread's first message, when this org has it. */
	task?: string;
}

export interface WorktreeCleanupTotals {
	removed: number;
	freed_bytes: number;
	kept_in_use: number;
	kept_changes: number;
	kept_unmerged: number;
	failed: number;
	at: string;
}

/** `GET /v1/workers/:id/clean-worktrees`: only the machine's owner sees the lists. */
export interface WorktreeCleanupStatus {
	pending: 'preview' | 'remove' | null;
	preview: { items: WorktreeItem[]; at: string } | null;
	cleanup: (WorktreeCleanupTotals & { items: WorktreeItem[] }) | null;
}

/** A slash command or skill Claude Code offers on a machine (see /v1/workers/{id}/commands). */
export interface SlashCommand {
	/** Without the slash: `review`, `stripe:test-cards`. */
	name: string;
	description?: string;
	argument_hint?: string;
}

export interface Worker {
	id: string;
	display_name: string;
	capabilities: Capabilities;
	last_heartbeat_at: string;
	online: boolean;
	update_requested: boolean;
	/** Runs another commit than the control plane, and updating could change that. */
	outdated: boolean;
	/** Its last update came back on the same build: nothing newer for how it installs (releases, while main is ahead). */
	nothing_newer?: boolean;
	/** What it's been asked to do with its worktrees and hasn't reported back on. */
	worktree_cleanup_pending?: 'preview' | 'remove' | null;
	/** What the last cleanup did. */
	worktree_cleanup?: WorktreeCleanupTotals | null;
	/** Agents whose usage limit this machine's account hit, with when it resets; it takes none of their tasks until then. */
	limited_until?: Partial<Record<AgentId, string>>;
	/** Whose machine it is; null for machines connected with a static token. */
	owner?: { id: string; login: string } | null;
	/** It runs your tasks: machines only run their owner's tasks. Absent on older control planes (treat as yours). */
	mine?: boolean;
	/** Connected to another of its owner's orgs and serving them here too; doesn't count against this org's plan. */
	guest?: boolean;
}

/** One of your machines and the org it connected to (`GET /v1/me/machines`); it serves you in all your orgs. */
export interface MyMachine {
	id: string;
	display_name: string;
	org: { id: string; name: string };
	online: boolean;
	last_heartbeat_at: string;
	/** Repo keys, as tasks match them. */
	repos: string[];
	agents: AgentId[];
}

/** Someone in an org (`GET /v1/orgs/:org/members`). */
export interface Member {
	id: string;
	login: string;
	role: 'owner' | 'member';
}

/** A link that lets someone join an org. */
export interface Invite {
	id: string;
	role: 'owner' | 'member';
	created_by_login: string | null;
	expires_at: string;
	max_uses: number | null;
	uses: number;
	revoked_at: string | null;
}

/** What an invite link says about itself (`GET /v1/invites/:code`, no sign-in needed). */
export interface InviteInfo {
	org_name: string;
	inviter_login: string | null;
	role: string;
	valid: boolean;
	reason?: 'expired' | 'revoked' | 'used_up' | 'not_found' | (string & {});
}

/** A shared goal split into tasks, each on its owner's machine, merged into one room branch. */
export interface Room {
	id: string;
	name: string;
	goal: string;
	repo: string;
	branch: string;
	created_by: string | null;
	created_by_login: string | null;
	created_at: string;
	archived_at: string | null;
	/** First successful integration; new tasks then start from the room branch. */
	integrated_at: string | null;
	last_activity_at: string;
	task_count: number;
	active_count: number;
	integrated_count: number;
}

export interface RoomNote {
	id: string;
	author_id: string | null;
	author_login: string | null;
	body: string;
	created_at: string;
	edited_at: string | null;
}

export interface TaskCard {
	/** The thread's root run id. */
	id: string;
	title: string;
	created_by: string | null;
	created_by_login: string | null;
	agent: AgentId;
	model: string;
	worker_id: string | null;
	status: RunStatus;
	last_activity_at: string;
	files: string[];
	additions: number;
	deletions: number;
	integration: null | { status: RunStatus | (string & {}); at: string; commit?: string; error?: string; conflicts?: string[] };
	pr: PullRequest | null;
}

export interface RoomDetail {
	room: Room;
	notes: RoomNote[];
	tasks: TaskCard[];
}

export interface Setup {
	control_url: string;
	worker_token: string;
	worker_token_count: number;
	version: string;
	build?: string;
	/** Worker id of the machine hosting the control plane, if it also runs tasks. */
	host_worker?: string | null;
	/** Multi-tenant (GitHub sign-in); machines join with org tokens or approval on the page. */
	hosted?: boolean;
}

export interface AuthMethods {
	github: boolean;
	dev_key: boolean;
	hosted: boolean;
}

export interface Limits {
	machines: number;
	parallel_runs: number;
}

export interface Org {
	id: string;
	name: string;
	slug: string;
	plan: 'free' | 'pro';
	role: 'owner' | 'member';
	/** Null for the default org of a self-hosted control plane. */
	limits: Limits | null;
}

export interface Me {
	/** Null when signed in with the developer key. */
	user: { id: string; login: string; email: string | null } | null;
	orgs: Org[];
}

export interface WorkerToken {
	id: string;
	name: string;
	prefix: string;
	created_at: string;
	revoked_at: string | null;
	last_used_at: string | null;
	/** Only in the response that created it. */
	token?: string;
}

export type ApiScope = 'read' | 'tasks' | 'full';

/** A personal token for scripts and chat agents (Hermes, OpenClaw, MCP clients): acts as its user in one org. */
export interface ApiToken {
	id: string;
	name: string;
	scope: ApiScope;
	prefix: string;
	created_at: string;
	revoked_at: string | null;
	last_used_at: string | null;
	/** Updates in chat: Sidefleet tells the app when tasks finish or need an OK. */
	updates: ChatUpdates | null;
	/** Only in the response that created it. */
	token?: string;
}

export interface ChatUpdates {
	kind: 'hermes' | 'openclaw' | 'webhook';
	url: string;
	/** Every task, not only the ones this app started or replied to. */
	all_tasks: boolean;
	last_at: string | null;
	/** Why the last update didn't arrive. */
	last_error: string | null;
}

export interface Enrollment {
	id: string;
	code: string;
	machine_name: string;
	worker_id: string;
	capabilities: { hostname?: string; os?: string; version?: string; repo_count?: number; agents?: Capabilities['agents'] };
	status: 'pending' | 'approved' | 'denied' | 'collected';
	created_at: string;
	expires_at: string;
}

/** Why a task waits on you (crates/server/src/attention.rs). */
export type InboxReason = 'finished' | 'failed' | 'usage_limit' | 'machine_lost' | 'approval_needed' | 'signed_out' | 'approval_expired' | 'review_ship' | 'review_fix' | 'review_start_over';

/** A task in the "waiting on you" inbox (`GET /v1/inbox`). */
export interface InboxItem {
	/** The task (its thread's first run). */
	id: string;
	/** Its latest run. */
	run_id: string;
	title: string;
	repo: string;
	agent: AgentId;
	/** Unknown reasons may appear from newer control planes; show their label. */
	reason: InboxReason | (string & {});
	label: string;
	detail?: string;
	/** When it started waiting. */
	since: string;
	/** Waiting on a signed-out agent: which machine and agent to sign in. */
	sign_in?: { worker_id: string | null; machine: string | null; agent: AgentId } | null;
	/** `machine`: about a machine, not a task (a signed-out agent no task has run into yet). */
	kind?: 'machine';
}
