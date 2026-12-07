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

/** The person's own text as a quote, so headings in it don't read as part of the task. */
const quote = (text: string) =>
	text
		.trim()
		.split('\n')
		.map((line) => `> ${line}`.trimEnd())
		.join('\n');

/** The answered questions and where each answer goes; '' when they skipped them all. */
function formatAnswers(
	answers: Record<string, string>,
	questions: readonly InterviewQuestion[]
): string {
	return questions
		.filter((q) => answers[q.id]?.trim())
		.map((q) => [`### ${q.question}`, quote(answers[q.id]), ...(q.goesIn ? [`Goes in: ${q.goesIn}`] : [])].join('\n\n'))
		.join('\n\n');
}

const BLANK = '_Not filled in yet._';

/** Every file a setup task writes, as it looks with nothing filled in. Keep in step with `sidefleet init`'s templates. */
function starterFiles(project: string, projectSlug: string, date: string): string {
	const files: [path: string, lines: string[]][] = [
		[
			'AGENTS.md',
			[
				`# ${project}: how to work here`,
				'',
				'## Before you start',
				'',
				'Read these first:',
				'',
				'- `brain/me.md`: who you’re working for',
				'- `brain/voice.md`: how to write anything a person will read',
				'- `brain/facts.md`: what’s true about this project',
				'- The page in `brain/projects/` for what you’re working on',
				'- Any `skills/*/SKILL.md` that matches the task',
				'',
				'## Rules',
				'',
				'- Never delete anything in `brain/`. Mark a fact that’s no longer true `(outdated YYYY-MM-DD)`.',
				'- Date every new fact: `- (YYYY-MM-DD) ...`.',
				'- Ask before anything you can’t undo: sending a message or email, posting, paying, deleting data, pushing to main, force pushing, or touching production.',
				'- Follow `brain/voice.md` in anything a person will read.',
				'- When you’re corrected, add it to `brain/inbox.md`.',
				'- When something is decided, add it to `brain/decisions.md`.',
				'',
				'## Working on briefs',
				'',
				'Briefs are in `briefs/`. Read the whole brief before you start. When you finish, check the work against its “Done looks like” and “How to check”, then move it to `briefs/done/`.',
				'',
				'## Checks',
				'',
				BLANK
			]
		],
		['CLAUDE.md', ['@AGENTS.md']],
		[
			'brain/README.md',
			['# Brain', '', 'Long-term memory every agent reads before it starts. Keep files short and date every fact. Never delete anything: mark what’s no longer true as outdated.']
		],
		[
			'brain/me.md',
			['# Me', '', `Name: ${BLANK}`, '', '## What I’m working on', '', BLANK, '', '## How I like to work', '', BLANK, '', '## Things I never want', '', BLANK]
		],
		[
			'brain/voice.md',
			['# Voice', '', '## How I write', '', BLANK, '', '## Words and phrases I use', '', BLANK, '', '## Words and phrases I never use', '', BLANK, '', '## Examples', '', BLANK]
		],
		['brain/facts.md', ['# Facts', '', 'One fact per line, dated. Newest at the bottom.', '', `- (${date}) Set up agent files.`]],
		[
			`brain/projects/${projectSlug}.md`,
			[`# ${project}`, '', '## What it is', '', BLANK, '', '## Who it’s for', '', BLANK, '', '## Current focus', '', BLANK, '', '## Links', '', BLANK]
		],
		[
			'brain/decisions.md',
			['# Decisions', '', 'Date, decision, why, and what we’d need to see to change it.', '', '- (YYYY-MM-DD) Decision. Why: ... Would change if: ...']
		],
		['brain/inbox.md', ['# Inbox', '', 'Corrections, annoyances and ideas, one per line. Turn them into rules, skills or briefs.']],
		['brain/people/README.md', ['# People', '', 'One file per person: `first-last.md`.']],
		[
			'briefs/README.md',
			['# Briefs', '', 'One file per task, named `YYYY-MM-DD-short-name.md` and copied from `TEMPLATE.md`. Move it to `done/` when it’s finished.']
		],
		['briefs/TEMPLATE.md', ['# Brief: <short name>', '', '## Goal', '', '## Done looks like', '', '## Avoid', '', '## How to check']]
	];
	return files.map(([path, lines]) => `### \`${path}\`\n\n\`\`\`markdown\n${lines.join('\n')}\n\`\`\``).join('\n\n');
}

/** What every setup task is held to; `source` is all it may write from. */
const rules = (source: string) => [
	'- Never overwrite, rename, shorten or delete a file that already exists. Look for each file before you write it. If it’s there, leave it exactly as it is and go on to the next.',
	'- The one exception: if `CLAUDE.md` exists and doesn’t mention `AGENTS.md`, and there was no `AGENTS.md` before you started, add a blank line and `@AGENTS.md` at the end of `CLAUDE.md`. Change nothing else in it.',
	'- If something belongs in a file you have to leave alone, put it in your final reply instead, as lines to add by hand.',
	`- Do not invent anything. Write only what ${source}. Don’t round a short answer up into a longer one.`,
	'- Keep passwords, tokens and keys out of every file, even if an answer has one.',
	'- Write no other files. You don’t need the shell.',
	'- Do not run `git add`, `git commit` or `git push`, and don’t open a pull request. Sidefleet takes it from there.'
];

const fillIn = (projectSlug: string) =>
	`Create each of these that doesn’t exist yet, starting from exactly the text shown (without the code fence). Keep every heading, in this order. Replace \`${BLANK}\` where you have something to put there, in short lines, and leave it where you don’t. “The project page” is \`brain/projects/${projectSlug}.md\`. \`CLAUDE.md\` and everything in \`briefs/\` stay as shown.`;

/** Task prompt for setting up agent files in a new or freshly cloned project. */
export function newProjectTask(
	answers: Record<string, string>,
	opts: NewProjectTaskOptions
): string {
	const brief = opts.firstBrief?.trim() ?? '';
	const answered = formatAnswers(answers, NEW_PROJECT_QUESTIONS);

	const sections = [
		`Set up the agent files for ${opts.project}.`,
		`Today is ${opts.date}. Agent files tell every coding agent who it’s working for, what’s true about the project, and how to work in it.`,
		`## Rules\n\n${rules(brief ? 'the answers and the first brief below say' : 'the answers below say').join('\n')}`,
		`## Files to write\n\n${fillIn(opts.slug)}\n\n${starterFiles(opts.project, opts.slug, opts.date)}`,
		answered
			? `## Answers from the person\n\nUse their words: fix typos, but don’t rewrite. In \`brain/me.md\` and \`brain/voice.md\`, write as them (“I”).\n\n${answered}`
			: '## Answers from the person\n\nThey skipped the questions, so write every file as shown.'
	];

	if (brief) {
		sections.push(
			`## First brief\n\nAlso save this as \`briefs/${opts.date}-first-brief.md\`, laid out like \`briefs/TEMPLATE.md\`: a short name in the title, their words under \`## Goal\`, and \`${BLANK}\` under any heading they didn’t cover. Only save it. Don’t start on the work: another task is already doing it.\n\n${quote(brief)}`
		);
	}

	sections.push(
		'## When you finish\n\nReply with three short lists: files you created, files you added a line to, and files that already existed and you left alone. Skip a list that’s empty.'
	);

	return sections.join('\n\n');
}

/** Read-only survey task for an existing project. */
export function surveyTask(project = 'this repo'): string {
	return [
		`Add agent files to ${project}: read the repo first. This step is read-only.`,
		[
			'## Rules',
			'',
			'- Read-only: don’t create, edit or delete any file, and don’t stage, commit or push anything.',
			'- Read what’s there of: the README, `CLAUDE.md`, `AGENTS.md`, `brain/`, `docs/`, the package and build files (`package.json`, `Cargo.toml`, `pyproject.toml`, `go.mod`, `Makefile`), the CI workflows, and the last 50 git commits. If you can’t run git, skip the commits.',
			'- Do not invent anything. Report only what you read, and remember which file or commit it came from: the next step cites it.',
			'- Look for conflicts: two different test commands, a rule in `CLAUDE.md` that the README contradicts. Report both sides and don’t pick one.',
			'- This isn’t a planning task. Don’t write a plan, and don’t stop to ask anything: your questions go in the reply below.'
		].join('\n'),
		[
			'## Your reply',
			'',
			'Sidefleet reads your final message and shows it to the person. End it with one fenced `json` block in exactly this shape, and nothing after it:',
			'',
			'```json',
			'{',
			'  "summary": "What this repo is and how it’s built, in one or two plain sentences.",',
			'  "found": ["One concrete fact and its source, like: Tests run with pnpm test (package.json)"],',
			'  "conflicts": ["Both sides and their sources, like: README.md says npm test, ci.yml runs pnpm test"],',
			'  "questions": ["A short question?"]',
			'}',
			'```',
			'',
			'- `found`: the 3 to 8 facts an agent working here most needs.',
			'- `conflicts`: an empty list if there are none.',
			'- `questions`: 3 to 5, each about one thing the repo doesn’t say and answerable in a sentence. Good ones to ask if you couldn’t find out: who it’s for, what matters most right now, how the person writes, what agents must never do here.'
		].join('\n')
	].join('\n\n');
}

/** Follow-up task that writes agent files for an existing project using the survey context and answers. */
export function writeTask(answers: Record<string, string>, opts: WriteTaskOptions): string {
	const answered = formatAnswers(answers, opts.questions ?? FALLBACK_QUESTIONS);

	const sections = [
		`Now write the agent files for ${opts.project}.`,
		`Today is ${opts.date}. Use what you read in the repo and the answers below. You can edit files now.`,
		`## Rules\n\n${[
			...rules('the repo and the answers below say'),
			`- Cite every line you write. One from the repo ends with the file or commit it came from: \`[README.md]\`, \`[docs/setup.md]\`, \`[commit 3f2a1c9]\`. One from an answer ends with \`[you, ${opts.date}]\`. For example: \`- (${opts.date}) Tests run with pnpm test. [package.json]\`. If you can’t name the source, leave the line out. The starting text below needs no source.`,
			'- Never settle a conflict yourself, whether two sources disagree or a source disagrees with an answer. List each one under a `## Conflicts` heading at the end of `brain/decisions.md`, with both sides and their sources, and leave it out of the other files. If `brain/decisions.md` already existed, list them in your reply instead. No conflicts, no heading.',
			'- Don’t copy people’s names or email addresses out of the git history.'
		].join('\n')}`,
		`## Files to write\n\n${fillIn(opts.slug)}\n\n${[
			'From the repo, fill in:',
			'',
			'- `brain/facts.md`: what an agent needs to know and would otherwise have to look up (stack, commands, layout, where it runs), one dated line each.',
			'- The project page: what it is, who it’s for, current focus and links.',
			'- `brain/decisions.md`: decisions the repo gives a reason for, dated when they were made. Leave out any without a reason.',
			'- `AGENTS.md`: under `## Checks`, the commands that check the work. At the end of `## Rules`, rules the repo states, unless `CLAUDE.md` already has them.',
			'- `brain/me.md` and `brain/voice.md`: from the answers only.'
		].join('\n')}\n\n${starterFiles(opts.project, opts.slug, opts.date)}`
	];

	if (opts.conflicts?.length) {
		sections.push(`## Conflicts you found\n\n${opts.conflicts.map((c) => `- ${c}`).join('\n')}`);
	}

	sections.push(
		answered
			? `## Answers from the person\n\nUse their words: fix typos, but don’t rewrite. Where it doesn’t say where an answer goes, put it where it fits best.\n\n${answered}`
			: '## Answers from the person\n\nThey skipped the questions, so write only from the repo.',
		'## When you finish\n\nReply with short lists: files you created, files you added a line to, files that already existed and you left alone, and conflicts to settle. Skip a list that’s empty. If `AGENTS.md` already existed, also give the lines to add to it so agents read `brain/`.'
	);

	return sections.join('\n\n');
}

/**
 * What to do about the pull request for a setup run, given every run of its thread: wait while
 * anything is still going, open it once the run succeeds, or drop it when the run didn’t or one
 * was already asked for (by another tab, or by hand).
 */
export function prStep(
	thread: readonly { id: string; status: string; kind: string }[],
	runId: string
): 'wait' | 'open' | 'drop' {
	const run = thread.find((r) => r.id === runId);
	if (!run || run.status === 'failed' || run.status === 'stopped') return 'drop';
	if (thread.some((r) => r.kind === 'pr')) return 'drop';
	return thread.some((r) => r.status === 'queued' || r.status === 'running') ? 'wait' : 'open';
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
			`Adds agent files (\`AGENTS.md\`, \`CLAUDE.md\`, \`brain/\` and \`briefs/\`) for ${opts.project}.`
		);
	} else {
		lines.push(
			`Adds agent files for ${opts.project}, drafted from the repo and your answers. Each drafted line names its source.`
		);
	}
	lines.push(
		'',
		'The agent was told to leave existing files alone, apart from adding `@AGENTS.md` to a `CLAUDE.md` that didn’t mention it.'
	);
	const conflicts = (opts.conflicts ?? []).map((c) => c.trim()).filter(Boolean);
	if (conflicts.length) {
		lines.push('', '## Conflicts to settle', ...conflicts.map((c) => `- ${c}`));
	} else if (opts.kind === 'existing') {
		lines.push('', 'Check `brain/decisions.md` for any conflicts noted while drafting.');
	}
	return lines.join('\n');
}
