// Agents whose sign-in expired on a machine, and signing them in again from the page.
// The sign-in link and code the machine relays are never logged or kept: they live in the
// dialog while it's open and go when it closes.

import { fleet } from './state.svelte';
import { agentName } from './format';
import type { AgentId, SignedOut, SignInTarget, Worker } from './types';

/** The command that signs an agent in, run on its machine. */
export const SIGN_IN_COMMAND: Record<AgentId, string> = {
	claude: 'claude auth login',
	codex: 'codex login',
	opencode: 'opencode auth login',
	antigravity: 'agy acp --login'
};

export const signedOutOf = (w: Worker): SignedOut[] => w.capabilities.signed_out ?? [];
export const isSignedOut = (w: Worker, agent: AgentId) => signedOutOf(w).some((s) => s.agent === agent);

/** What the person is told: what's wrong and what to run. */
export const signedOutText = (agent: AgentId, machine: string) =>
	`${agentName(agent)} on ${machine} is signed out. Run \`${SIGN_IN_COMMAND[agent]}\` on ${machine}, then it picks tasks up again.`;

/** Text with `code` spans, split for display: odd pieces are code. */
export const codeSpans = (text: string) => text.split('`');

/**
 * Whether you can sign `agent` in on machine `id` from the page: it's your machine (or, one
 * nobody owns, you own the org), its Sidefleet can do it, and the agent's sign-in works there
 * without questions (opencode asks for a provider first).
 */
export function canSignIn(id: string | null | undefined, agent: AgentId): boolean {
	const w = fleet.workers.find((x) => x.id === id);
	if (!w || agent === 'opencode' || !w.capabilities.can_sign_in) return false;
	return w.owner ? w.mine === true : fleet.isOwner;
}

/** The one sign-in dialog, opened from wherever a signed-out agent shows. */
class SignInDialog {
	target = $state<SignInTarget | null>(null);
	/**
	 * A tab opened in the click that started the sign-in, so the browser allows it; it goes to
	 * the sign-in page once the machine prints the link.
	 */
	tab: Window | null = null;

	open(t: SignInTarget) {
		try {
			this.tab = window.open('', '_blank');
			if (this.tab) {
				this.tab.document.title = 'Signing in…';
				this.tab.document.body.textContent = `Waiting for ${t.machine} to start the ${agentName(t.agent)} sign-in…`;
			}
		} catch {
			this.tab = null;
		}
		this.target = t;
	}

	/** Close the waiting tab if the link never came. */
	dropTab(keepIfUsed: boolean) {
		if (this.tab && !(keepIfUsed && this.tabUsed)) {
			try { this.tab.close(); } catch { /* gone already */ }
		}
		this.tab = null;
		this.tabUsed = false;
	}
	tabUsed = false;
}

export const signInDialog = new SignInDialog();
