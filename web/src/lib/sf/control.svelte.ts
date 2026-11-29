// What the sidebar and composer show for the control plane: the org's enforcement mode, how
// many approvals wait and how many agents there are. Polled while something on the page uses
// it; pages call `refresh()` after a change. While the mode is `off` only the mode is polled.

import { getMode, listAgents, listApprovals, setMode, type Mode, type ModeState } from './control';
import { fleet } from './state.svelte';

const EVERY = 15_000;

class ControlCounts {
	pending = $state(0);
	agents = $state<number | null>(null);
	/** The org's enforcement mode; null until the first answer. */
	mode = $state<Mode | null>(null);
	/** Whether the org has been through the onboarding's safety step. */
	chosen = $state(true);
	/** Tool calls checked so far. */
	decisions = $state(0);
	/** Whether the control plane answers these routes at all (an older one doesn't). */
	available = $state(true);
	/** Something has happened worth the full section: checked calls or approvals. */
	active = $derived(this.mode !== null && this.mode !== 'off' && (this.decisions > 0 || this.pending > 0));
	#users = 0;
	#timer: ReturnType<typeof setInterval> | null = null;
	#org = '';

	/** Start polling; returns the function that stops it again. */
	use(): () => void {
		this.#users++;
		if (!this.#timer) {
			void this.refresh();
			this.#timer = setInterval(() => void this.refresh(), EVERY);
		}
		return () => {
			this.#users--;
			if (this.#users <= 0 && this.#timer) {
				clearInterval(this.#timer);
				this.#timer = null;
			}
		};
	}

	#apply(m: ModeState) {
		this.mode = m.mode;
		this.chosen = m.chosen;
		this.decisions = m.decisions ?? 0;
		this.pending = m.pending_approvals ?? this.pending;
	}

	async refresh() {
		if (!fleet.loaded || fleet.needsSignIn) return;
		const org = fleet.orgId;
		if (org !== this.#org) {
			this.#org = org;
			this.pending = 0;
			this.agents = null;
			this.mode = null;
			this.decisions = 0;
			this.chosen = true;
		}
		try {
			const m = await getMode();
			if (org !== fleet.orgId) return;
			this.#apply(m);
			this.available = true;
			if (m.mode === 'off') {
				this.agents = null;
				return;
			}
			const [a, agents] = await Promise.all([listApprovals('pending'), listAgents()]);
			if (org !== fleet.orgId) return;
			this.pending = a.counts?.pending ?? a.approvals.length;
			this.agents = agents.length;
		} catch (e) {
			if ((e as { status?: number }).status === 404) this.available = false;
		}
	}

	/** Change the org's mode (owners only); answers what the server says, `skipped` included. */
	async set(mode: Mode): Promise<ModeState> {
		const m = await setMode(mode);
		this.#apply(m);
		void this.refresh();
		return m;
	}
}

export const control = new ControlCounts();
