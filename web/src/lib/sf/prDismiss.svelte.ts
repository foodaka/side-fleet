// Which threads have their pull request card hidden at the bottom of the conversation.
// Kept in this browser only and shared across its open tabs.

import { DISMISSED_PRS_KEY, addDismissedPr, parseDismissedPrs, removeDismissedPr } from './prDismiss';

function read(): string[] {
	try {
		return parseDismissedPrs(localStorage.getItem(DISMISSED_PRS_KEY));
	} catch {
		return [];
	}
}

class PrDismiss {
	#ids = $state<string[]>(read());

	constructor() {
		if (typeof window !== 'undefined') {
			window.addEventListener('storage', (e) => {
				if (e.key === DISMISSED_PRS_KEY) this.#ids = read();
			});
		}
	}

	isDismissed(threadId: string): boolean {
		return this.#ids.includes(threadId);
	}

	dismiss(threadId: string) {
		if (!threadId) return;
		this.#ids = addDismissedPr(this.#ids, threadId);
		this.#save();
	}

	restore(threadId: string) {
		if (!this.#ids.includes(threadId)) return;
		this.#ids = removeDismissedPr(this.#ids, threadId);
		this.#save();
	}

	#save() {
		try {
			localStorage.setItem(DISMISSED_PRS_KEY, JSON.stringify(this.#ids));
		} catch {
			/* storage blocked: lasts for this tab only */
		}
	}
}

export const prDismiss = new PrDismiss();
