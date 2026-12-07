// Agent files onboarding: interview questions, tree preview, task prompts, survey JSON
// parsing, and when to open the pull request. Plain TypeScript with no imports so
// `node --test` runs it directly.

export interface InterviewQuestion {
	id: string;
	question: string;
	placeholder: string;
	/** Where the agent puts the answer; a question the survey came up with leaves it to the agent. */
	goesIn?: string;
}

export interface NewProjectTaskOptions {
	project: string;
	slug: string;
	date: string;
	firstBrief?: string;
}

export interface WriteTaskOptions {
	project: string;
	slug: string;
	date: string;
	questions?: readonly InterviewQuestion[];
	/** What the survey found that disagrees. */
	conflicts?: readonly string[];
}

export interface SurveyResult {
	summary: string;
	found: string[];
	conflicts: string[];
	questions: InterviewQuestion[];
	fallback: boolean;
}

const AUDIENCE = '`## Who it’s for` on the project page.';
const FOCUS = '`## Current focus` on the project page, and `## What I’m working on` in `brain/me.md`.';
const NEVER = '`## Things I never want` in `brain/me.md`, and one line each at the end of `## Rules` in `AGENTS.md`.';

export const NEW_PROJECT_QUESTIONS: readonly InterviewQuestion[] = [
	{
		id: 'what',
		question: 'What is this project, in a sentence or two?',
		placeholder: 'A small invoicing tool for freelancers that turns time logs into PDFs.',
		goesIn: '`## What it is` on the project page.'
	},
	{
		id: 'audience',
		question: 'Who is it for?',
		placeholder: 'Solo consultants and small studios who bill hourly.',
		goesIn: AUDIENCE
	},
	{
		id: 'focus',
		question: 'What does it need to do well right now?',
		placeholder: 'Import CSV time logs cleanly and export a printable invoice without manual fixes.',
		goesIn: FOCUS
	},
	{
		id: 'me',
		question: 'What’s your name, and what do you do?',
		placeholder: 'Sam, independent developer building tools for small teams.',
		goesIn: '`Name:` in `brain/me.md`, with what they do on the line below it.'
	},
	{
		id: 'work_style',
		question: 'How do you like to work with agents (ask first, or get on with it)?',
		placeholder: 'Get on with small fixes; ask before changing the schema or adding dependencies.',
		goesIn: '`## How I like to work` in `brain/me.md`. Anything to ask about first is also a line at the end of `## Rules` in `AGENTS.md`.'
	},
	{
		id: 'voice',
		question: 'How do you write? Paste a sentence or two that sounds like you.',
		placeholder: 'Short, plain sentences. Example: "We moved the export button so it’s harder to miss."',
		goesIn: '`## How I write` in `brain/voice.md`. A pasted sample goes under `## Examples`, word for word.'
	},
	{
		id: 'avoid_words',
		question: 'Words or phrases you never want in anything written for you?',
		placeholder: 'No em dashes, no "delve", "leverage", "seamless", or "excited to announce".',
		goesIn: '`## Words and phrases I never use` in `brain/voice.md`, one per line.'
	},
	{
		id: 'never_do',
		question: 'What must agents never do here? (for example push to main, touch production, send email)',
		placeholder: 'Never push to main, touch production databases, or send messages to customers.',
		goesIn: NEVER
	},
	{
		id: 'facts',
		question: 'Facts every agent should know (stack, where it runs, accounts, links)?',
		placeholder: 'TypeScript and Postgres on Fly.io; tests run with pnpm test.',
		goesIn: '`brain/facts.md`, one dated line per fact. Links also go under `## Links` on the project page, and commands that check the work under `## Checks` in `AGENTS.md`.'
	},
	{
		id: 'other',
		question: 'Anything else an agent would get wrong without being told?',
		placeholder: 'Migrations live in db/migrations and must never be edited once merged.',
		goesIn: '`## Rules` in `AGENTS.md`, at the end, if it says what to do or not do. Otherwise a dated line in `brain/facts.md`.'
	}
];

export const FALLBACK_QUESTIONS: readonly InterviewQuestion[] = [
	{
		id: 'audience',
		question: 'Who is this project for?',
		placeholder: 'Solo developers, an internal ops team, paying customers…',
		goesIn: AUDIENCE
	},
	{
		id: 'focus',
		question: 'What’s the current focus for this project?',
		placeholder: 'Getting the next release out, cutting build times, cleaning up auth…',
		goesIn: FOCUS
	},
	{
		id: 'voice',
		question: 'How do you write, and what words should agents avoid?',
		placeholder: 'Plain, short sentences; no marketing buzzwords or em dashes.',
		goesIn: '`## How I write` and `## Words and phrases I never use` in `brain/voice.md`.'
	},
	{
		id: 'never_do',
		question: 'What must agents never do in this repo?',
		placeholder: 'Never push to main, touch production, or commit secrets.',
		goesIn: NEVER
	}
];

/** Project name lowercased with non-alphanumeric runs turned into single dashes; empty falls back to `project`. */
export function slug(name: string): string {
	const out = name
		.toLowerCase()
		.replace(/[^a-z0-9-]+/g, '-')
		.replace(/-+/g, '-')
		.replace(/^-|-$/g, '');
	return out || 'project';
}

/** Today's date as `YYYY-MM-DD` in local time. */
export function localDate(now = new Date()): string {
	const y = now.getFullYear();
	const m = String(now.getMonth() + 1).padStart(2, '0');
	const d = String(now.getDate()).padStart(2, '0');
	return `${y}-${m}-${d}`;
}

/** Paths shown in the New project dialog preview. */
export function treePreview(projectSlug: string): string[] {
	const s = slug(projectSlug);
	return [
		'AGENTS.md',
		'CLAUDE.md',
		'brain/me.md',
		'brain/voice.md',
		'brain/facts.md',
		`brain/projects/${s}.md`,
		'briefs/'
	];
}

const REMOTE_REPO = /^[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)+(:[0-9]+)?(\/[A-Za-z0-9._-]+){2,}$/;

/** True when a repo identity looks like `host.tld/owner/name` (so a pull request can be opened). */
export function canOpenPr(repoIdentity: string | null | undefined): boolean {
	if (!repoIdentity || !REMOTE_REPO.test(repoIdentity)) return false;
	return !repoIdentity
		.split('/')
		.slice(1)
		.some((part) => part === '.' || part === '..');
}

function formatAnswers(
	answers: Record<string, string>,
	questions: readonly InterviewQuestion[]
): string[] {
	const byId = new Map(questions.map((q) => [q.id, q.question]));
	const lines: string[] = [];
	const seen = new Set<string>();

	for (const q of questions) {
		const raw = answers[q.id];
		const trimmed = typeof raw === 'string' ? raw.trim() : '';
		if (!trimmed) continue;
		seen.add(q.id);
		lines.push(`- **${q.question}**\n  ${trimmed.replace(/\n/g, '\n  ')}`);
	}

	for (const [key, raw] of Object.entries(answers)) {
		if (seen.has(key)) continue;
		const trimmed = typeof raw === 'string' ? raw.trim() : '';
		if (!trimmed) continue;
		const label = byId.get(key) ?? key;
		lines.push(`- **${label}**\n  ${trimmed.replace(/\n/g, '\n  ')}`);
	}

	return lines;
}

const NEVER_OVERWRITE_RULES = [
	'- Never overwrite, truncate, or delete any existing file. If a file already exists, leave it alone.',
	'- The only exception: if `CLAUDE.md` already exists and does not mention `AGENTS.md` (and `AGENTS.md` did not already exist), append a blank line and `@AGENTS.md` to `CLAUDE.md`.',
	'- Do not invent anything the answers or repo do not say. Keep sections short and leave empty prompts where nothing was provided.',
	'- Do not run `git add`, `git commit`, or `git push`. Sidefleet handles delivery.'
].join('\n');

/** Task prompt for setting up agent files in a new or freshly cloned project. */
export function newProjectTask(
	answers: Record<string, string>,
	opts: NewProjectTaskOptions
): string {
	const projectSlug = slug(opts.slug || opts.project);
	const brief = opts.firstBrief?.trim() ?? '';
	const answered = formatAnswers(answers, NEW_PROJECT_QUESTIONS);

	const files = [
		`- \`AGENTS.md\`: start with \`# ${opts.project}: how to work here\`, \`## Before you start\` (read \`brain/me.md\`, \`brain/voice.md\`, \`brain/facts.md\`, the page in \`brain/projects/\`, and matching \`skills/*/SKILL.md\`), \`## Rules\` (never delete in \`brain/\`, mark stale facts \`(outdated YYYY-MM-DD)\`, date new facts \`- (YYYY-MM-DD) ...\`, ask before irreversible actions, follow \`brain/voice.md\`, log corrections to \`brain/inbox.md\`, record decisions in \`brain/decisions.md\`, plus any project-specific rules from the answers), \`## Working on briefs\`, and \`## Checks\`.`,
		'- `CLAUDE.md`: exactly `@AGENTS.md` and a trailing newline.',
		'- `brain/README.md`: one short paragraph explaining that `brain/` is long-term memory every agent reads; keep files short, date facts, never delete, mark stale items outdated.',
		'- `brain/me.md`: `# Me`, `Name:`, `## What I’m working on`, `## How I like to work`, `## Things I never want`, filled in the person’s own words from their answers.',
		'- `brain/voice.md`: `# Voice`, `## How I write`, `## Words and phrases I use`, `## Words and phrases I never use`, `## Examples`, filled from their answers.',
		`- \`brain/facts.md\`: \`# Facts\`, a line "One fact per line, dated. Newest at the bottom.", \`- (${opts.date}) Set up agent files.\`, and dated facts from the answers (\`- (${opts.date}) ...\`).`,
		`- \`brain/projects/${projectSlug}.md\`: \`# ${opts.project}\` with \`## What it is\`, \`## Who it’s for\`, \`## Current focus\`, and \`## Links\`, filled from the answers.`,
		'- `brain/decisions.md`: `# Decisions`, "Date, decision, why, and what we’d need to see to change it.", and one empty example entry.',
		'- `brain/inbox.md`: `# Inbox`, short prompt for corrections, annoyances, and ideas to turn into rules, skills, or briefs.',
		'- `brain/people/README.md`: short note explaining one file per person (`people/first-last.md`).',
		'- `briefs/README.md`: short note explaining that briefs live here as `YYYY-MM-DD-short-name.md` from `TEMPLATE.md` and move to `done/` when finished.',
		'- `briefs/TEMPLATE.md`: `# Brief: <short name>` with `## Goal`, `## Done looks like`, `## Avoid`, and `## How to check`.'
	];

	if (brief) {
		files.push(
			`- \`briefs/${opts.date}-first-brief.md\`: save the person’s first brief below using the \`briefs/TEMPLATE.md\` structure, in their words without inventing requirements.`
		);
	}

	const sections: string[] = [
		`Set up the agent files for ${opts.project} (today’s date: ${opts.date}).`,
		`## Rules\n${NEVER_OVERWRITE_RULES}`,
		`## Files to write\n${files.join('\n')}`
	];

	if (answered.length) {
		sections.push(`## Answers from the person\nUse their words where relevant.\n\n${answered.join('\n')}`);
	} else {
		sections.push('## Answers from the person\nNo answers were provided. Write clean, short starter templates for the person to fill in.');
	}

	if (brief) {
		sections.push(`## First brief\nSave this to \`briefs/${opts.date}-first-brief.md\`:\n\n${brief}`);
	}

	sections.push(
		'## When finished\nReply with a short list of files created, files appended to, and existing files left alone.'
	);

	return sections.join('\n\n');
}

/** Read-only survey task for an existing project. */
export function surveyTask(): string {
	return [
		'Inspect this repository so we can draft agent files for it. This step is strictly read-only.',
		[
			'## Rules',
			'- Read-only: do not create, edit, delete, stage, commit, or push any files.',
			'- Do not invent anything the repository does not say.',
			'- Read the README, any existing `CLAUDE.md` or `AGENTS.md`, `docs/` (if present), package or build files (such as `package.json`, `Cargo.toml`, `pyproject.toml`, `go.mod`, `Makefile`), and the last 50 git commits.',
			'- Note any contradictions you spot (for example two different test commands, or a rule in `CLAUDE.md` that the README contradicts).',
			'- Ask 3 to 5 short questions covering only what the repository could not tell you (such as who it is for, writing voice, what agents must never do, or current focus).'
		].join('\n'),
		[
			'## Output format',
			'End your reply with one fenced `json` code block with this exact shape:',
			'```json',
			'{',
			'  "summary": "Short plain summary of what this repo is and how it is built.",',
			'  "found": ["Short concrete fact found in the repo"],',
			'  "conflicts": ["Any contradiction between docs, configs, or rules (empty array if none)"],',
			'  "questions": ["3 to 5 short questions about only what you could not find in the repo"]',
			'}',
			'```'
		].join('\n')
	].join('\n\n');
}

/** Follow-up task that writes agent files for an existing project using the survey context and answers. */
export function writeTask(answers: Record<string, string>, opts: WriteTaskOptions): string {
	const projectSlug = slug(opts.slug || opts.project);
	const questions = opts.questions ?? FALLBACK_QUESTIONS;
	const answered = formatAnswers(answers, questions);

	const files = [
		`- \`brain/facts.md\`: concrete facts from what you read in the repo and from the answers, one per line, dated \`- (${opts.date}) ...\`.`,
		`- \`brain/projects/${projectSlug}.md\`: \`# ${opts.project}\` with \`## What it is\`, \`## Who it’s for\`, \`## Current focus\`, and \`## Links\`.`,
		'- `brain/decisions.md`: notable decisions evidenced by the repo or answers (date, decision, why), plus a `## Conflicts` section if anything disagreed.',
		`- \`AGENTS.md\`: only if it does not already exist; start with \`# ${opts.project}: how to work here\`, \`## Before you start\`, \`## Rules\`, \`## Working on briefs\`, and \`## Checks\`.`,
		'- `CLAUDE.md`: `@AGENTS.md` (with trailing newline) if it does not exist, or follow the append exception below if it already exists.',
		'- `brain/README.md`, `brain/me.md`, `brain/voice.md`, `brain/inbox.md`, `brain/people/README.md`, `briefs/README.md`, and `briefs/TEMPLATE.md`: create any that do not already exist.'
	];

	const rules = [
		NEVER_OVERWRITE_RULES,
		`- Source citation required: every line drafted from the repo must end with its source in brackets, for example \`[README.md]\`, \`[docs/setup.md]\`, or \`[commit 3f2a1c9]\`. Every line drafted from the person’s answers must end with \`[you, ${opts.date}]\`.`,
		'- Never resolve conflicts yourself. When what you read disagrees with itself or with an answer (two different test commands, a rule in `CLAUDE.md` that contradicts the README), list each conflict under a `## Conflicts` section in `brain/decisions.md` for the person to settle, and do not pick a winner.'
	].join('\n');

	const sections: string[] = [
		`Write the agent files for ${opts.project} (today’s date: ${opts.date}) using what you read in the repo and the answers below.`,
		`## Rules\n${rules}`,
		`## Files to write\n${files.join('\n')}`
	];

	if (answered.length) {
		sections.push(`## Answers from the person\n${answered.join('\n')}`);
	} else {
		sections.push('## Answers from the person\nNo answers were provided. Draft only from what you read in the repo and leave short starter prompts for the rest.');
	}

	sections.push(
		'## When finished\nReply with a short summary listing every file added, any file appended to, existing files left alone, and any conflicts recorded in `brain/decisions.md`.'
	);

	return sections.join('\n\n');
}

const JSON_FENCE = /```[ \t]*json[ \t]*\r?\n([\s\S]*?)```/gi;

function fallbackSurvey(): SurveyResult {
	return {
		summary: '',
		found: [],
		conflicts: [],
		questions: [...FALLBACK_QUESTIONS],
		fallback: true
	};
}

function cleanStringList(value: unknown): string[] {
	if (!Array.isArray(value)) return [];
	return value
		.filter((item): item is string => typeof item === 'string')
		.map((s) => s.trim())
		.filter(Boolean);
}

/** Parse the last fenced `json` block from a survey reply, clamping questions to 3..5 or falling back. */
export function parseSurvey(text: string): SurveyResult {
	let lastBlock: string | null = null;
	for (const match of text.matchAll(JSON_FENCE)) {
		lastBlock = match[1];
	}
	if (lastBlock === null) return fallbackSurvey();

	let parsed: unknown;
	try {
		parsed = JSON.parse(lastBlock.trim());
	} catch {
		return fallbackSurvey();
	}

	if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
		return fallbackSurvey();
	}

	const obj = parsed as Record<string, unknown>;
	if (
		!('summary' in obj) &&
		!('found' in obj) &&
		!('conflicts' in obj) &&
		!('questions' in obj)
	) {
		return fallbackSurvey();
	}

	const summary = typeof obj.summary === 'string' ? obj.summary.trim() : '';
	const found = cleanStringList(obj.found);
	const conflicts = cleanStringList(obj.conflicts);

	const rawQuestions: InterviewQuestion[] = [];
	if (Array.isArray(obj.questions)) {
		for (const item of obj.questions) {
			if (typeof item === 'string') {
				const q = item.trim();
				if (q) {
					rawQuestions.push({
						id: `q${rawQuestions.length + 1}`,
						question: q,
						placeholder: 'Optional'
					});
				}
			} else if (item && typeof item === 'object' && !Array.isArray(item)) {
				const rec = item as Record<string, unknown>;
				const q = typeof rec.question === 'string' ? rec.question.trim() : '';
				const placeholder =
					typeof rec.placeholder === 'string' && rec.placeholder.trim()
						? rec.placeholder.trim()
						: 'Optional';
				if (q) {
					rawQuestions.push({
						id: `q${rawQuestions.length + 1}`,
						question: q,
						placeholder
					});
				}
			}
		}
	}

	const questions = rawQuestions.slice(0, 5);
	const existing = new Set(questions.map((q) => q.question.toLowerCase()));
	for (const fb of FALLBACK_QUESTIONS) {
		if (questions.length >= 3) break;
		if (existing.has(fb.question.toLowerCase())) continue;
		questions.push(fb);
		existing.add(fb.question.toLowerCase());
	}

	return { summary, found, conflicts, questions, fallback: false };
}

/** Pull request description for an agent-files run. */
export function prBody(opts: {
	project: string;
	kind: 'new' | 'existing';
	conflicts?: string[];
}): string {
	const lines: string[] = [];
	if (opts.kind === 'new') {
		lines.push(
			`Adds starter agent files (\`AGENTS.md\`, \`CLAUDE.md\`, \`brain/\`, and \`briefs/\`) for ${opts.project}.`
		);
	} else {
		lines.push(
			`Adds agent files for ${opts.project}, drafted from the repo and onboarding answers with source citations.`
		);
	}
	lines.push(
		'',
		'Existing files were left untouched (except appending `@AGENTS.md` to `CLAUDE.md` when it did not already mention `AGENTS.md`). Review the diff for the exact list of files added or appended to.'
	);
	const conflicts = (opts.conflicts ?? []).map((c) => c.trim()).filter(Boolean);
	if (conflicts.length) {
		lines.push('', '## Conflicts to settle', ...conflicts.map((c) => `- ${c}`));
	} else if (opts.kind === 'existing') {
		lines.push('', 'Check `brain/decisions.md` for any conflicts noted while drafting.');
	}
	return lines.join('\n');
}
