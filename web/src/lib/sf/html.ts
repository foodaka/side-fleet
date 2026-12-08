// Pure HTML framing and detection helpers, shared by `show_html`, fenced HTML
// code blocks, and HTML files in diffs. Plain TypeScript with no imports so
// `node --test` runs it directly.

/** What a page may load: scripts, styles, images, fonts and media inline or over https; no fetch, XHR, WebSocket, forms or frames. */
export const PAGE_CSP = [
	"default-src 'none'",
	"script-src 'unsafe-inline' 'unsafe-eval' https: data: blob:",
	"style-src 'unsafe-inline' https: data:",
	'img-src https: data: blob:',
	'font-src https: data:',
	'media-src https: data: blob:',
	'worker-src blob:',
	"connect-src 'none'",
	"form-action 'none'",
	"frame-src 'none'",
	"base-uri 'none'"
].join('; ');

/** The message a page posts to report how tall it is, so the frame can fit it. */
export const HEIGHT_MESSAGE = 'sidefleet-page-height';

const reportHeight = `(function(){var last=0;function r(){var h=Math.ceil(document.documentElement.scrollHeight);if(h!==last){last=h;parent.postMessage({type:'${HEIGHT_MESSAGE}',height:h},'*');}}addEventListener('load',r);if(window.ResizeObserver)new ResizeObserver(r).observe(document.documentElement);r();})();`;

/**
 * The page as the frame gets it: the policy and the height report go first, so they
 * apply before anything of the page's own. After a doctype, so the page keeps it;
 * the parser moves them into the head.
 */
export function framedHtml(html: string): string {
	const head = `<meta http-equiv="Content-Security-Policy" content="${PAGE_CSP}"><script>${reportHeight}</script>`;
	const doctype = /^\uFEFF?\s*<!doctype[^>]*>/i.exec(html);
	return doctype ? doctype[0] + head + html.slice(doctype[0].length) : head + html;
}

/** "2.4 KB", "1.1 MB". */
export function pageSize(bytes: number): string {
	return bytes < 1024 * 1024 ? `${Math.max(1, Math.round(bytes / 1024))} KB` : `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

/** Byte length of a string as UTF-8, matching what `pageSize` expects. */
export function utf8Bytes(text: string): number {
	return new TextEncoder().encode(text).length;
}

/** Whether a fenced code block's language tag is HTML (`html` or `htm`). */
export function isHtmlLang(lang?: string | null): boolean {
	const first = (lang ?? '').trim().split(/\s+/, 1)[0]?.toLowerCase() ?? '';
	return first === 'html' || first === 'htm';
}

/** Whether a fenced code block can be rendered as an HTML preview. */
export function isPreviewableHtml(lang: string | null | undefined, code: string): boolean {
	return isHtmlLang(lang) && /<[a-z!/]/i.test(code);
}

/** Whether an HTML block looks like a full page (a prototype, mockup, report) rather than a small snippet. */
export function isHtmlDocument(code: string): boolean {
	return /^\uFEFF?\s*(?:<!doctype\s+html\b|<html[\s>])/i.test(code) || /<body[\s>]/i.test(code);
}

const MAX_TITLE = 120;

/** The page's `<title>` text when it has one, otherwise `fallback`. */
export function htmlTitle(html: string, fallback = 'HTML preview'): string {
	const m = /<title\b[^>]*>([\s\S]*?)<\/title>/i.exec(html);
	if (m) {
		const clean = m[1]
			.replace(/<[^>]*>/g, '')
			.replace(/&amp;/gi, '&')
			.replace(/&lt;/gi, '<')
			.replace(/&gt;/gi, '>')
			.replace(/&quot;/gi, '"')
			.replace(/&#0*39;|&apos;/gi, "'")
			.replace(/\s+/g, ' ')
			.trim();
		if (clean) return clean.slice(0, MAX_TITLE);
	}
	return fallback;
}
