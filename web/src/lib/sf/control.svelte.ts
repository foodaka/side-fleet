// What the sidebar and composer show for the control plane: the org's enforcement mode, how
// many approvals wait and how many agents there are. Polled while something on the page uses
// it; pages call `refresh()` after a change. While the mode is `off` only the mode is polled.

import { getMode, listAgents, listApprovals, lockedModes, setMode, ALL_ENTITLEMENTS, type Agent, type Entitlements, type Mode, type ModeState } from './control';
import { fleet } from './state.svelte';

const EVERY = 15_000;

class ControlCounts {
	pending = $state(0);
	agents = $state<number | null>(null);
	/** Agents suspended on a machine: they take no new tasks there, whatever the mode. */
	suspended = $state<Agent[]>([]);
	/** The org's enforcement mode; null until the first answer. */
	mode = $state<Mode | null>(null);
	/** The filter the agents list opens with, set by a link that leads there ("2 without an owner"). */
	agentsFilter = $state('');
	/** Whether the org has been through the onboarding's safety step. */
	chosen = $state(true);
	/** Tool calls checked so far. */
	decisions = $state(0);
	/** Whether the control plane answers these routes at all (an older one doesn't). */
	available = $state(true);
	/** What the org's plan includes (everything unless the control plane gates plans). */
	entitlements = $state<Entitlements>(ALL_ENTITLEMENTS);
	/** Modes the org can't switch to on its plan. */
	locked = $derived(lockedModes(this.entitlements, this.mode));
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
		this.entitlements = m.entitlements ?? ALL_ENTITLEMENTS;
	}

	async refresh() {
		if (!fleet.loaded || fleet.needsSignIn) return;
		const org = fleet.orgId;
		if (org !== this.#org) {
			this.#org = org;
			this.pending = 0;
			this.agents = null;
			this.suspended = [];
			this.mode = null;
			this.decisions = 0;
			this.chosen = true;
			this.entitlements = ALL_ENTITLEMENTS;
		}
		try {
			const m = await getMode();
			if (org !== fleet.orgId) return;
			this.#apply(m);
			this.available = true;
			if (m.mode === 'off') {
				const agents = await listAgents();
				if (org !== fleet.orgId) return;
				this.agents = null;
				this.suspended = agents.filter((x) => x.suspension);
				return;
			}
			const [a, agents] = await Promise.all([listApprovals('pending'), listAgents()]);
			if (org !== fleet.orgId) return;
			this.pending = a.counts?.pending ?? a.approvals.length;
			this.agents = agents.length;
			this.suspended = agents.filter((x) => x.suspension);
		} catch (e) {
			if ((e as { status?: number }).status === 404) this.available = false;
		}
	}

	/** The suspended agent of this kind on that machine, if any. */
	suspendedOn(workerId: string | null | undefined, kind: string): Agent | undefined {
		return workerId ? this.suspended.find((a) => a.worker_id === workerId && a.kind === kind) : undefined;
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
