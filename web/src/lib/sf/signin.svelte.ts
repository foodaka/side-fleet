// Agents whose sign-in expired on a machine, and signing them in again from the page.
// The sign-in link and code the machine relays are never logged or kept: they live in the
// dialog while it's open and go when it closes. Claude Code can also be given a one-year
// sign-in: the machine runs `claude setup-token` and keeps the token itself.

import { fleet } from './state.svelte';
import { agentName } from './format';
import type { AgentId, ClaudeToken, SignedOut, SignInTarget, Worker } from './types';

/** The command that signs an agent in, run on its machine. */
export const SIGN_IN_COMMAND: Record<AgentId, string> = {
	claude: 'claude auth login',
	codex: 'codex login',
	opencode: 'opencode auth login',
	antigravity: 'agy acp --login'
};

export const signedOutOf = (w: Worker): SignedOut[] => w.capabilities.signed_out ?? [];
export const isSignedOut = (w: Worker, agent: AgentId) => signedOutOf(w).some((s) => s.agent === agent);

/** What the person is told: what's wrong. The banner says what to run under it. */
export const signedOutText = (agent: AgentId, machine: string) =>
	`${agentName(agent)} on ${machine} is signed out, so ${machine} takes no ${agentName(agent)} tasks until it's signed in again.`;

/** What makes a one-year Claude Code token, run on the machine. */
export const SETUP_TOKEN_COMMAND = 'claude setup-token';

/** The one-year Claude Code token `w` runs with, if any. */
export const claudeTokenOf = (w: Worker | undefined): ClaudeToken | null => w?.capabilities.claude_token ?? null;

/** About when a one-year token saved at `iso` stops working. */
export function tokenEnds(iso: string | null | undefined): Date | null {
	if (!iso) return null;
	const d = new Date(iso);
	if (Number.isNaN(d.getTime())) return null;
	d.setFullYear(d.getFullYear() + 1);
	return d;
}

/** A date with its year: "Dec 20, 2027". */
export const longDate = (d: Date) => d.toLocaleDateString([], { month: 'short', day: 'numeric', year: 'numeric' });

/** Claude Code's one-year sign-in on `machine` stopped working: what the person is told. */
export const tokenStoppedText = (machine: string) =>
	`The one-year sign-in Claude Code uses on ${machine} stopped working, so ${machine} takes no Claude Code tasks. Sign in again and it picks them up.`;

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

/**
 * Whether you can give Claude Code on machine `id` a one-year sign-in (or remove one): you can
 * sign it in, and its Sidefleet can keep the token.
 */
export function canKeepSignedIn(id: string | null | undefined): boolean {
	const w = fleet.workers.find((x) => x.id === id);
	return !!w?.capabilities.agents.claude && !!w.capabilities.can_keep_signed_in && canSignIn(id, 'claude');
}

/** The one sign-in dialog, opened from wherever a signed-out agent shows. */
class SignInDialog {
	target = $state<SignInTarget | null>(null);
	/**
	 * The one-year sign-in and removing it say what they do before anything starts; this is set
	 * once the person goes ahead. The regular sign-in starts at once.
	 */
	confirmed = $state(false);
	/**
	 * A tab opened in the click that started the sign-in, so the browser allows it; it goes to
	 * the sign-in page once the machine prints the link.
	 */
	tab: Window | null = null;

	open(t: SignInTarget) {
		this.confirmed = false;
		if ((t.mode ?? 'login') !== 'login') {
			this.tab = null;
			this.target = t;
			return;
		}
		this.openTab(t);
		this.target = t;
	}

	/** Go ahead with a one-year sign-in or a removal: called from the click that confirms it. */
	begin() {
		const t = this.target;
		if (!t) return;
		if (t.mode === 'long_lived') this.openTab(t);
		this.confirmed = true;
	}

	private openTab(t: SignInTarget) {
		try {
			this.tab = window.open('', '_blank');
			if (this.tab) {
				this.tab.document.title = 'Signing in…';
				this.tab.document.body.textContent = `Waiting for ${t.machine} to start the ${agentName(t.agent)} sign-in…`;
			}
		} catch {
			this.tab = null;
		}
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
