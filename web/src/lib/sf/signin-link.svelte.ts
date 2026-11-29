// One-time sign-in links (`sidefleet up`, `sidefleet open`): `#/signin/<token>`. The token is in
// the URL fragment, so it never reaches the server's logs; the page swaps it for the developer
// key once and stores that like a pasted key.

import { fleet } from './state.svelte';

class SignInLink {
	/** Why the last link didn't work, for the sign-in screen. */
	error = $state('');
	/** A link is being swapped for the key right now. */
	busy = $state(false);

	/** Swap `token` for the developer key and sign in with it. True when it worked. */
	async redeem(token: string): Promise<boolean> {
		this.error = '';
		this.busy = true;
		try {
			const r = await fetch('/v1/auth/links/redeem', {
				method: 'POST',
				headers: { 'Content-Type': 'application/json' },
				body: JSON.stringify({ token })
			});
			if (r.ok) {
				const { key } = (await r.json()) as { key: string };
				if (key && (await fleet.signIn(key))) return true;
			}
		} catch {
			/* unreachable: same message */
		} finally {
			this.busy = false;
		}
		this.error = 'That sign-in link was used or has expired. Run sidefleet open on that machine for a new one.';
		return false;
	}
}

export const signinLink = new SignInLink();
