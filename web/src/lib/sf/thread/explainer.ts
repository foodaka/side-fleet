// The one-line "how Sidefleet checks commands" note: shown on the first policy hold, block or
// note anyone sees in this browser, and then never again.

const KEY = 'sidefleet_policy_explained';
let owner: string | null = null;

/** Whether the card with `key` shows the explainer: the first one ever asking does. */
export function claimExplainer(key: string): boolean {
	if (owner === key) return true;
	if (owner) return false;
	try {
		if (localStorage.getItem(KEY) === '1') return false;
		localStorage.setItem(KEY, '1');
	} catch {
		/* storage blocked: show it this once anyway */
	}
	owner = key;
	return true;
}

export const EXPLAINER = 'Sidefleet checks each command against your policies before it runs. Change them under Control plane, Policies.';
