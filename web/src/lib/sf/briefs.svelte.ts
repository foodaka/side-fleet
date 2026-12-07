// Shared briefs state for the sidebar count, task tags and older-server detection.
// Polled while the sidebar or Briefs page is open; stops quietly if the server answers 404.

import { api, ApiError } from './api';
import { activeBriefCount } from './briefs';
import { fleet } from './state.svelte';
import type { BriefRow } from './types';

const EVERY = 10_000;

class BriefsStore {
	rows = $state<BriefRow[]>([]);
	/** Whether the control plane serves `/v1/briefs`: null until the first check, false on 404. */
	available = $state<boolean | null>(null);
	loaded = $state(false);
	error = $state('');

	/** Running plus queued briefs across the org (for the sidebar count). */
	activeCount = $derived(activeBriefCount(this.rows));

	#users = 0;
	#timer: ReturnType<typeof setInterval> | null = null;
	#org = '';

	/** Start polling; returns the cleanup function that stops it again. */
	use(): () => void {
		this.#users++;
		if (!this.#timer) {
			void this.refresh();
			this.#timer = setInterval(() => {
				if (this.available !== false) void this.refresh();
			}, EVERY);
		}
		return () => {
			this.#users--;
			if (this.#users <= 0 && this.#timer) {
				clearInterval(this.#timer);
				this.#timer = null;
			}
		};
	}

	/** Update rows from a fresh org-wide fetch (e.g. from the Briefs page). */
	setRows(list: BriefRow[]) {
		this.rows = list;
		this.available = true;
		this.loaded = true;
		this.error = '';
	}

	/** Mark `/v1/briefs` unavailable when an older control plane answers 404. */
	markUnavailable() {
		this.available = false;
		this.rows = [];
		this.loaded = true;
		this.error = '';
	}

	async refresh() {
		if (!fleet.loaded || fleet.needsSignIn) return;
		const org = fleet.orgId;
		if (org !== this.#org) {
			this.#org = org;
			this.rows = [];
			this.loaded = false;
			this.error = '';
		}
		if (this.available === false) return;
		try {
			const list = await api<BriefRow[]>('/v1/briefs');
			if (org !== fleet.orgId) return;
			this.setRows(list);
		} catch (e) {
			if (org !== fleet.orgId) return;
			if (e instanceof ApiError && e.status === 404) {
				this.markUnavailable();
				return;
			}
			this.error = (e as Error).message;
		}
	}
}

export const briefs = new BriefsStore();
