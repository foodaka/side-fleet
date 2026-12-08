// A markdown file's changes shown as the document: its new text cut into blocks
// (a heading, a paragraph, a list item, a code fence, a table), the blocks a change
// touched marked, and what was removed shown where it was. Cut by lines rather than
// by a markdown parser, so the Mac app cuts the same way; each section is then
// rendered on its own, and neighbouring blocks with the same mark stay together.

import type { DiffFile, Hunk, Parsed } from './parse';

/** `same`: untouched. `add`: every line is new. `change`: edited. `del`: removed text, from the old file. */
export type Mark = 'same' | 'add' | 'change' | 'del';

export interface Section {
	mark: Mark;
	/** Markdown to render. */
	text: string;
	/** Where it starts in the new file (1-based); for removed text, the line it sat above. */
	line: number;
}

const EXT = /\.(md|markdown|mdown|mkd)$/i;
export const isMarkdown = (path: string) => EXT.test(path);

const HTML_EXT = /\.(html|htm)$/i;
export const isHtml = (path: string) => HTML_EXT.test(path);

/** The file's whole new text, when the change carries it: the worker sends it for edited markdown, and an added file's patch is all of it. */
export function newText(file: DiffFile, parsed: Parsed | null): string | null {
	if (!isMarkdown(file.path) || file.status === 'deleted') return null;
	if (file.text != null) return file.text;
	if (file.status === 'added' && parsed) return parsed.newText.join('\n') + '\n';
	return null;
}

/** An HTML file's whole new text, when the change carries it: the worker sends it for edited HTML, and an added file's patch is all of it. */
export function htmlText(file: DiffFile, parsed: Parsed | null): string | null {
	if (!isHtml(file.path) || file.status === 'deleted') return null;
	if (file.text != null) return file.text;
	if (file.status === 'added' && parsed) return parsed.newText.join('\n') + '\n';
	return null;
}

interface Block {
	from: number;
	/** Last line with something on it. */
	to: number;
	kind: 'item' | 'heading' | 'fence' | 'other';
}

const ITEM = /^([-*+]|\d{1,9}[.)])(\s|$)/;
const HEADING = /^ {0,3}#{1,6}(\s|$)/;
const FENCE = /^\s*(`{3,}|~{3,})/;
const indent = (l: string) => (/^[ \t]*/.exec(l)?.[0] ?? '').replace(/\t/g, '    ').length;
const blank = (l: string) => !l.trim();

/** YAML front matter: its closing line, or 0 when there is none. */
function frontMatter(lines: string[]): number {
	if (lines[0]?.trimEnd() !== '---') return 0;
	for (let i = 1; i < lines.length; i++) if (/^(---|\.\.\.)\s*$/.test(lines[i])) return i + 1;
	return 0;
}

/** The blocks of a document, by line. Lines between blocks are blank. */
export function blocks(lines: string[]): Block[] {
	const out: Block[] = [];
	const fm = frontMatter(lines);
	if (fm) out.push({ from: 1, to: fm, kind: 'other' });
	let cur: Block | null = null;
	let gap = false;
	let fence: { ch: string; len: number } | null = null;
	for (let i = fm; i < lines.length; i++) {
		const l = lines[i], n = i + 1;
		if (fence && cur) {
			cur.to = n;
			const close = /^\s*(`{3,}|~{3,})\s*$/.exec(l);
			if (close && close[1][0] === fence.ch && close[1].length >= fence.len) fence = null;
			continue;
		}
		if (blank(l)) { gap = true; continue; }
		const item = ITEM.test(l), heading = HEADING.test(l), open = FENCE.exec(l);
		// Inside a list item: a nested list, or a later paragraph or code indented under it.
		const inItem = cur?.kind === 'item' && indent(l) >= 2;
		const goesOn = cur && cur.kind !== 'heading' && cur.kind !== 'fence' && !gap && !item && !heading && !open;
		if (cur && (goesOn || inItem)) {
			cur.to = n;
		} else {
			cur = { from: n, to: n, kind: open ? 'fence' : item ? 'item' : heading ? 'heading' : 'other' };
			out.push(cur);
		}
		if (open) fence = { ch: open[1][0], len: open[1].length };
		gap = false;
	}
	return out;
}

/**
 * The document in sections, given the new text and the change's hunks. Pass no
 * hunks for a file that is new as a whole: nothing in it needs marking.
 */
export function sections(text: string, hunks: Hunk[]): Section[] {
	const src = text.replace(/\r\n?/g, '\n');
	const lines = src.endsWith('\n') ? src.slice(0, -1).split('\n') : src.split('\n');
	const bs = blocks(lines);
	const fm = frontMatter(lines);

	// Added lines, and where each run of removed lines sat in the new file.
	const added = new Set<number>();
	const removed = new Map<number, string[]>();
	for (const h of hunks) {
		let next = Math.max(h.newStart, 1);
		for (let i = 0; i < h.lines.length; i++) {
			const l = h.lines[i];
			if (l.kind !== 'del') {
				if (l.kind === 'add' && l.new != null) added.add(l.new);
				if (l.new != null) next = l.new + 1;
				continue;
			}
			const run: string[] = [];
			while (i < h.lines.length && h.lines[i].kind === 'del') run.push(h.lines[i++].text);
			i--;
			const at = h.lines.slice(i + 1).find((x) => x.new != null)?.new ?? next;
			removed.set(at, [...(removed.get(at) ?? []), ...run]);
		}
	}

	const marks: Mark[] = bs.map((b) => {
		let some = false, all = true;
		for (let n = b.from; n <= b.to; n++) {
			if (blank(lines[n - 1] ?? '')) continue;
			if (added.has(n)) some = true;
			else all = false;
		}
		const cut = [...removed.keys()].some((at) => at > b.from && at <= b.to);
		return some && all && !cut ? 'add' : some || cut ? 'change' : 'same';
	});

	// Removed text goes above the block it sat in or before.
	const before = new Map<number, string[]>();
	for (const [at, run] of removed) {
		let k = bs.findIndex((b) => at <= b.to);
		if (k < 0) k = bs.length;
		before.set(k, [...(before.get(k) ?? []), ...run]);
	}

	const slice = (from: number, to: number) => {
		const part = lines.slice(from - 1, to);
		// Front matter reads as what it is rather than as a rule and a heading.
		if (from === 1 && fm) part.splice(0, fm, '```yaml', ...lines.slice(1, fm - 1), '```');
		return part.join('\n').replace(/\n+$/, '');
	};
	const out: Section[] = [];
	const del = (k: number) => {
		const run = before.get(k);
		if (run) out.push({ mark: 'del', text: run.join('\n').replace(/^\n+|\n+$/g, ''), line: bs[k]?.from ?? lines.length + 1 });
	};
	let k = 0;
	while (k < bs.length) {
		del(k);
		let end = k;
		while (end + 1 < bs.length && marks[end + 1] === marks[k] && !before.has(end + 1)) end++;
		const from = k === 0 ? 1 : bs[k].from;
		const to = end + 1 < bs.length ? bs[end + 1].from - 1 : lines.length;
		out.push({ mark: marks[k], text: slice(from, to), line: bs[k].from });
		k = end + 1;
	}
	del(bs.length);
	return out.filter((s) => s.text.trim());
}
