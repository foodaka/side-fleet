// HTML pages an agent showed with its show_html tool (a mockup, a chart, a report).
// The control plane serves a page's text, never HTML from this origin, and the page
// runs in a sandboxed frame: `sandbox="allow-scripts"` without `allow-same-origin`
// gives it an opaque origin, so it can't read this page, its storage or its key,
// and the policy below stops it making requests or submitting forms.
import { authHeaders } from './api';

/** A page from a tool result, stored on the control plane (`GET /v1/pages/:id`). */
export interface PageRef {
	id: string;
	title: string;
	bytes: number;
}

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
	const doctype = /^﻿?\s*<!doctype[^>]*>/i.exec(html);
	return doctype ? doctype[0] + head + html.slice(doctype[0].length) : head + html;
}

// Pages never change, so each is fetched once per page load.
const cache = new Map<string, Promise<string>>();

/** A page's HTML, ready for `srcdoc`. Fetched with the key: a frame's `src` can't send it. */
export function loadPage(id: string): Promise<string> {
	let p = cache.get(id);
	if (!p) {
		p = fetch(`/v1/pages/${id}`, { headers: authHeaders(), credentials: 'same-origin' }).then(async (r) => {
			if (!r.ok) throw new Error(r.status === 404 ? 'Page not found' : `Could not load the page (${r.status})`);
			return framedHtml(await r.text());
		});
		p.catch(() => cache.delete(id));
		cache.set(id, p);
	}
	return p;
}

/** "2.4 KB", "1.1 MB". */
export function pageSize(bytes: number): string {
	return bytes < 1024 * 1024 ? `${Math.max(1, Math.round(bytes / 1024))} KB` : `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}
