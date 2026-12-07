// Shared briefs state for the sidebar count, task tags, Briefs page and older-server detection.
// Runs a single poller (10s in the background, 5s while the Briefs page is open), skips hidden
// tabs and overlapping fetches, and retries every minute after a 404 (e.g. mid-deploy).

import { toast } from 'svelte-sonner';
import { api, ApiError } from './api';
import { activeBriefCount } from './briefs';
import { fleet } from './state.svelte';
import type { BriefRow } from './types';

const BACKGROUND_EVERY = 10_000;
const PAGE_EVERY = 5_000;
const RETRY_404_EVERY = 60_000;

interface RefreshOptions {
	/** Bypass the 404 backoff window (e.g. manual refresh or opening the Briefs page). */
	force?: boolean;
	/** Show the refresh spinner and toast on error. */
	loud?: boolean;
	/** Also refresh the org-wide list when viewing a repo-filtered Briefs page. */
	both?: boolean;
}

class BriefsStore {
	/** Org-wide briefs list (powers the sidebar badge, repo menu and unfiltered Briefs page). */
	rows = $state<BriefRow[]>([]);
	/** Filtered list while the Briefs page has `?repo=` set; null while loading. */
	filteredRows = $state<BriefRow[] | null>(null);
	/** Active repo filter on the Briefs page, '' for all projects, null when the page is closed. */
	pageRepo = $state<string | null>(null);
	/** Whether the control plane serves `/v1/briefs`: null until checked, false on 404. */
	available = $state<boolean | null>(null);
	/** Whether the org-wide list has loaded for the current org. */
	loaded = $state(false);
	error = $state('');
	pageError = $state('');
	refreshing = $state(false);

	/** Running plus queued briefs across the org (for the sidebar count). */
	activeCount = $derived(activeBriefCount(this.rows));

	#users = 0;
	#pageOpen = false;
	#timer: ReturnType<typeof setInterval> | null = null;
	#intervalMs = 0;
	#listening = false;
	#org = '';
	#unavailableAt = 0;
	#inFlight: Promise<void> | null = null;
	#inFlightKey = '';
	#inFlightId = 0;

	#onVisibility = () => {
		if (typeof document !== 'undefined' && document.visibilityState === 'visible') {
			void this.refresh();
		}
	};

	#syncTimer() {
		const active = this.#users > 0 || this.#pageOpen;
		if (!active) {
			if (this.#timer) {
				clearInterval(this.#timer);
				this.#timer = null;
				this.#intervalMs = 0;
			}
			if (this.#listening && typeof document !== 'undefined') {
				document.removeEventListener('visibilitychange', this.#onVisibility);
				this.#listening = false;
			}
			return;
		}
		if (!this.#listening && typeof document !== 'undefined') {
			document.addEventListener('visibilitychange', this.#onVisibility);
			this.#listening = true;
		}
		const want = this.#pageOpen ? PAGE_EVERY : BACKGROUND_EVERY;
		if (this.#timer && this.#intervalMs === want) return;
		if (this.#timer) clearInterval(this.#timer);
		this.#intervalMs = want;
		this.#timer = setInterval(() => {
			if (typeof document !== 'undefined' && document.hidden) return;
			void this.refresh();
		}, want);
	}

	/** Keep background polling alive for the sidebar and rail; returns cleanup. */
	use(): () => void {
		this.#users++;
		const first = this.#users === 1 && !this.#pageOpen;
		this.#syncTimer();
		if (first) void this.refresh();
		return () => {
			this.#users = Math.max(0, this.#users - 1);
			this.#syncTimer();
		};
	}

	/** Attach the Briefs page to the shared poller at 5s cadence; returns cleanup. */
	watchPage(repo: string): () => void {
		this.#pageOpen = true;
		this.pageRepo = repo;
		if (repo) {
			this.filteredRows = null;
			this.pageError = '';
		}
		this.#syncTimer();
		void this.refresh({ force: true });
		return () => {
			this.#pageOpen = false;
			this.pageRepo = null;
			this.#syncTimer();
		};
	}

	async refresh(opts: RefreshOptions = {}): Promise<void> {
		if (!fleet.loaded || fleet.needsSignIn) return;
		const { force = false, loud = false, both = false } = opts;

		const org = fleet.orgId;
		if (org !== this.#org) {
			this.#org = org;
			this.rows = [];
			this.filteredRows = null;
			this.loaded = false;
			this.error = '';
			this.pageError = '';
		}

		if (!force && this.available === false && Date.now() - this.#unavailableAt < RETRY_404_EVERY) {
			return;
		}

		const repo = this.#pageOpen ? (this.pageRepo ?? '') : '';
		const key = `${org}|${repo}`;

		// Skip overlapping polls for the same org and filter instead of discarding a slow response.
		if (this.#inFlight && this.#inFlightKey === key && !both) {
			if (loud) {
				this.refreshing = true;
				try {
					await this.#inFlight;
				} finally {
					this.refreshing = false;
				}
			}
			return this.#inFlight;
		}

		const needAll = !repo || !this.loaded || both;
		const id = ++this.#inFlightId;
		if (loud) this.refreshing = true;

		const task = (async () => {
			try {
				if (repo) {
					const filteredReq = api<BriefRow[]>(`/v1/briefs?repo=${encodeURIComponent(repo)}`);
					const allReq = needAll ? api<BriefRow[]>('/v1/briefs') : null;
					const [list, all] = await Promise.all([filteredReq, allReq]);
					if (org !== fleet.orgId) return;
					this.available = true;
					this.#unavailableAt = 0;
					if (all) {
						this.rows = all;
						this.loaded = true;
						this.error = '';
					}
					if (this.#pageOpen && this.pageRepo === repo) {
						this.filteredRows = list;
						this.pageError = '';
					}
				} else {
					const list = await api<BriefRow[]>('/v1/briefs');
					if (org !== fleet.orgId) return;
					this.rows = list;
					this.available = true;
					this.#unavailableAt = 0;
					this.loaded = true;
					this.error = '';
					this.pageError = '';
				}
			} catch (e) {
				if (org !== fleet.orgId) return;
				if (e instanceof ApiError && e.status === 404) {
					this.available = false;
					this.#unavailableAt = Date.now();
					this.rows = [];
					this.filteredRows = [];
					this.loaded = true;
					this.error = '';
					this.pageError = '';
					return;
				}
				const msg = (e as Error).message;
				if (repo && this.#pageOpen && this.pageRepo === repo) this.pageError = msg;
				else this.error = msg;
				if (loud) toast.error('Couldn’t refresh briefs', { description: msg });
			} finally {
				if (this.#inFlightId === id) {
					this.#inFlight = null;
					this.#inFlightKey = '';
				}
				if (loud) this.refreshing = false;
			}
		})();

		this.#inFlight = task;
		this.#inFlightKey = key;
		return task;
	}
}

export const briefs = new BriefsStore();
