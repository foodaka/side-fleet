// Questions the agent asks with Claude Code's AskUserQuestion tool. They arrive as an approval
// whose tool is `AskUserQuestion`; answering approves it with one answer per question. This
// module holds the logic of the panel above the composer (picks, typed answers, the stepper)
// on plain objects, so it can be tested without a browser.

/** Claude Code's tool for asking the person multiple-choice questions. */
export const QUESTION_TOOL = 'AskUserQuestion';

export const isQuestion = (toolName: string) => toolName === QUESTION_TOOL;

export interface QuestionOption {
	label: string;
	description: string;
	/** Something to show under the option, e.g. a code sample. */
	preview: string;
}

export interface Question {
	question: string;
	/** A short label for it, like "Colour". */
	header: string;
	multiSelect: boolean;
	options: QuestionOption[];
}

/** The person's answers so far, one slot per question. */
export interface Draft {
	/** The question showing, from 0. */
	step: number;
	/** The labels picked for each question. */
	picks: string[][];
	/** What was typed for each question; it replaces the picks when not blank. */
	text: string[];
}

const str = (v: unknown) => (typeof v === 'string' ? v : '');

/** The questions in an AskUserQuestion input. Anything malformed (clipped, redacted) is read as best it can be. */
export function parseQuestions(input: unknown): Question[] {
	const list = (input as { questions?: unknown } | null)?.questions;
	if (!Array.isArray(list)) return [];
	return list
		.filter((q): q is Record<string, unknown> => !!q && typeof q === 'object')
		.map((q) => ({
			question: str(q.question),
			header: str(q.header),
			multiSelect: q.multiSelect === true,
			options: (Array.isArray(q.options) ? q.options : [])
				.filter((o): o is Record<string, unknown> => !!o && typeof o === 'object' && str(o.label) !== '')
				.map((o) => ({ label: str(o.label), description: str(o.description), preview: str(o.preview) }))
		}));
}

export function newDraft(count: number): Draft {
	return { step: 0, picks: Array.from({ length: count }, () => []), text: Array.from({ length: count }, () => '') };
}

/** A draft read back from storage, if it still fits these questions; else a fresh one. */
export function restoreDraft(raw: unknown, questions: Question[]): Draft {
	const n = questions.length;
	const d = raw as Partial<Draft> | null;
	const fits =
		!!d &&
		Array.isArray(d.picks) && d.picks.length === n && d.picks.every((p) => Array.isArray(p) && p.every((l) => typeof l === 'string')) &&
		Array.isArray(d.text) && d.text.length === n && d.text.every((t) => typeof t === 'string') &&
		Number.isInteger(d.step);
	if (!fits) return newDraft(n);
	return {
		step: Math.min(Math.max(0, d.step!), Math.max(0, n - 1)),
		// Only labels the question still offers.
		picks: d.picks!.map((p, i) => p.filter((l) => questions[i].options.some((o) => o.label === l))),
		text: [...d.text!]
	};
}

/**
 * Pick option `index` of the question showing: a single-select question takes it, a
 * multi-select one toggles it. A pick is a choice, so it clears what was typed for that
 * question. Returns true when the panel should move on by itself (a single-select pick
 * with another question after it).
 */
export function pick(d: Draft, questions: Question[], index: number): boolean {
	const q = questions[d.step];
	const option = q?.options[index];
	if (!option) return false;
	d.text[d.step] = '';
	if (q.multiSelect) {
		const had = d.picks[d.step].includes(option.label);
		// Keep the options' order, whatever order they were picked in.
		d.picks[d.step] = q.options.map((o) => o.label).filter((l) => (l === option.label ? !had : d.picks[d.step].includes(l)));
		return false;
	}
	d.picks[d.step] = [option.label];
	return d.step < questions.length - 1;
}

/** One question's answer: what was typed, else the picked labels joined with ", ". Blank: not answered. */
export function answerOf(d: Draft, i: number): string {
	const typed = d.text[i]?.trim() ?? '';
	return typed || (d.picks[i] ?? []).join(', ');
}

/** What the server takes: exactly one string per question, in order. */
export function answers(d: Draft, questions: Question[]): string[] {
	return questions.map((_, i) => answerOf(d, i));
}

/** At least one question has an answer (the server refuses all blank). */
export const canSubmit = (d: Draft, questions: Question[]) => answers(d, questions).some((a) => a !== '');

export const isLast = (d: Draft, questions: Question[]) => d.step >= questions.length - 1;

export function next(d: Draft, questions: Question[]) {
	if (!isLast(d, questions)) d.step++;
}

export function back(d: Draft) {
	if (d.step > 0) d.step--;
}

/** The send button while a question is open. */
export function actionLabel(d: Draft, questions: Question[]): string {
	if (!isLast(d, questions)) return 'Next question';
	return questions.length > 1 ? 'Submit answers' : 'Submit answer';
}

/** The composer's placeholder while it holds the typed answer (`short` for a phone's width). */
export const placeholder = (q: Question | undefined, short = false) =>
	!q || !q.options.length ? 'Type your answer'
	: short ? 'Or type your own answer'
	: 'Type your own answer, or leave this blank to use the selected option';

/** The option a key picks: 1 to 9 for the first nine, null for any other key (or a held one, or with a modifier). */
export function digit(e: { key: string; repeat?: boolean; ctrlKey?: boolean; metaKey?: boolean; altKey?: boolean }): number | null {
	if (e.repeat || e.ctrlKey || e.metaKey || e.altKey) return null;
	return /^[1-9]$/.test(e.key) ? Number(e.key) - 1 : null;
}

/** What a question is called in one line: its header, else its text. */
export const title = (q: Question, i: number) => q.header.trim() || q.question.trim() || `Question ${i + 1}`;

/** "Colour → Teal · Style → Flat, Outline". */
export function answeredLine(questions: Question[], given: string[]): string {
	return questions
		.map((q, i) => `${title(q, i)} → ${given[i]?.trim() ? given[i].trim() : 'no answer'}`)
		.join(' · ');
}

/** The one-line record a decided question leaves in the thread. */
export function outcomeText(status: string, questions: Question[], given: string[] | null): string {
	switch (status) {
		case 'approved':
			return given?.length ? `Answered: ${answeredLine(questions, given)}` : 'Answered';
		case 'denied':
			return 'Dismissed';
		case 'expired':
			return 'Nobody answered in time';
		case 'cancelled':
			return 'Not answered: the run ended';
		default:
			return 'Waiting for an answer';
	}
}

/** How long is left before it expires, quietly: "12 min left", "40 s left". */
export function timeLeft(expiresAt: string, now: number): string {
	const left = Math.max(0, new Date(expiresAt).getTime() - now);
	return left >= 60_000 ? `${Math.ceil(left / 60_000)} min left` : `${Math.ceil(left / 1000)} s left`;
}

const KEY = 'sf.question.';

/** The draft kept for a question, so it survives switching tasks and reloading the page. */
export function loadDraft(id: string, questions: Question[]): Draft {
	try {
		return restoreDraft(JSON.parse(sessionStorage.getItem(KEY + id) ?? 'null'), questions);
	} catch {
		return newDraft(questions.length);
	}
}

export function saveDraft(id: string, d: Draft) {
	try {
		sessionStorage.setItem(KEY + id, JSON.stringify(d));
	} catch {
		/* storage blocked: the draft lasts while the page is open */
	}
}

export function clearDraft(id: string) {
	try {
		sessionStorage.removeItem(KEY + id);
	} catch {
		/* ignore */
	}
}
