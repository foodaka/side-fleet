// Pure helpers for remembering which threads have their pull request card dismissed.
// Stored locally as a bounded list of thread root IDs, most recently dismissed last.

export const DISMISSED_PRS_KEY = 'sidefleet_dismissed_prs';
export const MAX_DISMISSED_PRS = 300;

/** Parse a stored JSON array of thread IDs, dropping non-strings, blanks and duplicates. */
export function parseDismissedPrs(raw: string | null | undefined, max = MAX_DISMISSED_PRS): string[] {
	if (!raw) return [];
	try {
		const parsed: unknown = JSON.parse(raw);
		if (!Array.isArray(parsed)) return [];
		const seen = new Set<string>();
		const out: string[] = [];
		for (const item of parsed) {
			if (typeof item !== 'string' || !item || seen.has(item)) continue;
			seen.add(item);
			out.push(item);
		}
		return out.length > max ? out.slice(out.length - max) : out;
	} catch {
		return [];
	}
}

/** Add a thread ID to the dismissed list, moving it to the end and capping the list size. */
export function addDismissedPr(list: readonly string[], threadId: string, max = MAX_DISMISSED_PRS): string[] {
	if (!threadId) return [...list];
	const next = list.filter((id) => id !== threadId);
	next.push(threadId);
	return next.length > max ? next.slice(next.length - max) : next;
}

/** Remove a thread ID from the dismissed list. */
export function removeDismissedPr(list: readonly string[], threadId: string): string[] {
	return list.filter((id) => id !== threadId);
}
