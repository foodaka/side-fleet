// HTML pages an agent showed with its show_html tool (a mockup, a chart, a report).
// The control plane serves a page's text, never HTML from this origin, and the page
// runs in a sandboxed frame: `sandbox="allow-scripts"` without `allow-same-origin`
// gives it an opaque origin, so it can't read this page, its storage or its key,
// and the policy below stops it making requests or submitting forms.
import { authHeaders } from './api';
import { framedHtml } from './html';

export {
	HEIGHT_MESSAGE,
	PAGE_CSP,
	framedHtml,
	htmlTitle,
	isHtmlDocument,
	isHtmlLang,
	isPreviewableHtml,
	pageSize,
	utf8Bytes
} from './html';

/** A page from a tool result, stored on the control plane (`GET /v1/pages/:id`). */
export interface PageRef {
	id: string;
	title: string;
	bytes: number;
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
