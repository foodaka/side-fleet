import { api, ApiError, currentKey, currentOrg, keyWorks, setKey, setOrg, Unauthorized } from './api';
import type { AuthMethods, MyMachine, Enrollment, Me, Member, RunSummary, Setup, Worker } from './types';
import { telemetry } from './telemetry.svelte';
import { toast } from 'svelte-sonner';
import { repoKey } from './format';
import { topic } from './topic';
import { wakeLabel } from './snooze';
import { projects } from './projects.svelte';

type Conn = 'connecting' | 'ok' | 'unreachable' | 'unauthorized';

const UPDATES_CLEARED = 'sf.updatesCleared';

/** Everything the pages share, refreshed from the control plane every 5 seconds. */
class Fleet {
	workers = $state<Worker[]>([]);
	/** Your machines, each once with the org it connected to; every one also serves your other orgs. */
	myMachines = $state<MyMachine[]>([]);
	/** Settings' "Your machines" dialog. */
	machinesOpen = $state(false);
	runs = $state<RunSummary[]>([]);
	/** Repos chosen for the composer menu; null until loaded. */
	added = $state<Set<string> | null>(null);
	setup = $state<Setup | null>(null);
	conn = $state<Conn>('connecting');
	loaded = $state(false);
	/** Why the last refresh failed, in words; empty while it works. */
	connError = $state('');
	/** A refresh the person asked for (Retry) is in flight. */
	retrying = $state(false);
	/** Ticks every second so relative times and durations stay fresh. */
	now = $state(Date.now());
	pickerOpen = $state(false);
	/** The New project dialog. */
	newProjectOpen = $state(false);
	/** The repo being set up with agent files from its project menu; null when closed. */
	agentFilesRepo = $state<string | null>(null);
	addMachineOpen = $state(false);
	/** Archived threads; null until the sidebar's archived list is first opened. */
	archived = $state<RunSummary[] | null>(null);
	/** A thread whose page should open the fork dialog for its latest message (asked from the sidebar). */
	forkThread = $state<string | null>(null);
	newOrgOpen = $state(false);
	renameOrgOpen = $state(false);
	/** The thread being renamed in the Rename dialog; null when closed. */
	renamingThread = $state<{ id: string; title: string } | null>(null);
	/** Titles given to threads on this page since they were loaded, by thread id, so an open thread shows it at once. */
	titles = $state<Record<string, string>>({});
	/** Threads whose agent is writing their title again. */
	retitling = $state<Record<string, true>>({});
	feedbackOpen = $state(false);
	/** How this control plane lets people in; null until loaded. */
	methods = $state<AuthMethods | null>(null);
	/** Who is signed in and their orgs. */
	me = $state<Me | null>(null);
	/** Machines waiting for someone in this org to approve them. */
	pending = $state<Enrollment[]>([]);
	orgId = $state(currentOrg());
	/** People in the org the page acts in (empty with the developer key). */
	members = $state<Member[]>([]);
	#membersFor = '';
	#membersAt = 0;
	/** The control plane build whose update notice was cleared on this device. */
	#updatesCleared = $state('');

	online = $derived(this.workers.filter((w) => w.online));
	/** Machines that run your tasks: each machine only runs its owner's. */
	mine = $derived(this.workers.filter((w) => w.mine !== false));
	myOnline = $derived(this.mine.filter((w) => w.online));
	/** You haven't run a task here yet, whatever your teammates have. */
	newHere = $derived(!this.runs.some((r) => !this.othersRun(r)));
	/** The signed-in user's id; null with the developer key. */
	userId = $derived(this.me?.user?.id ?? null);
	/** Several people share this org: show who started what. */
	multi = $derived(this.members.length > 1);
	memberLogin = $derived(new Map(this.members.map((m) => [m.id, m.login])));
	needsSignIn = $derived(this.conn === 'unauthorized');
	/** The org the page acts in. */
	org = $derived(this.me?.orgs.find((o) => o.id === this.orgId) ?? this.me?.orgs[0] ?? null);
	isOwner = $derived(this.org?.role === 'owner');
	/** A machine is updated by its owner; org owners only step in for one nobody owns. */
	canUpdate(w: Worker) {
		return w.mine !== false || (!w.owner && this.isOwner);
	}
	/** Online machines on an older build that you may update and haven't asked to yet. */
	updatable = $derived(this.workers.filter((w) => w.online && w.outdated && !w.update_requested && this.canUpdate(w)));
	/** The inbox's notice about them, until cleared; a newer control plane build brings it back. */
	updateNotice = $derived(this.updatable.length > 0 && this.#updatesCleared !== (this.setup?.build ?? ''));

	updateLabel = $derived(this.updatable.length === 1 ? `${this.updatable[0].display_name} can update` : `${this.updatable.length} machines can update`);

	#timer: ReturnType<typeof setInterval> | undefined;
	#asked = false;
	/** When the last refresh started. */
	#refreshedAt = 0;

	start() {
		if (this.#timer) return;
		try { this.#updatesCleared = localStorage.getItem(UPDATES_CLEARED) ?? ''; } catch { /* storage blocked */ }
		void fetch('/v1/auth')
			.then((r) => (r.ok ? r.json() : null))
			.then((m) => (this.methods = m ?? { github: false, dev_key: true, hosted: false }))
			.catch(() => (this.methods = { github: false, dev_key: true, hosted: false }));
		void this.refresh();
		// Every 5 seconds in front, every 30 in a background tab, like the Mac app: the inbox
		// stream refreshes at once when something starts or stops waiting on you.
		this.#timer = setInterval(() => {
			if (document.visibilityState === 'visible' || Date.now() - this.#refreshedAt >= 30_000) void this.refresh();
		}, 5000);
		setInterval(() => (this.now = Date.now()), 1000);
		// Background tabs throttle timers; catch up the moment the tab is visible again.
		document.addEventListener('visibilitychange', () => {
			if (document.visibilityState === 'visible') {
				this.now = Date.now();
				void this.refresh();
			}
		});
	}

	async refresh(retry = true) {
		// Signed out: stop polling until a key is entered (GitHub sign-in reloads the page).
		if (this.conn === 'unauthorized' && this.#asked && !currentKey()) return;
		this.#asked = true;
		this.#refreshedAt = Date.now();
		try {
			// Until signed in, ask once instead of firing every call into a 401.
			if (this.conn !== 'ok') await api<Me>('/v1/me');
			const [me, workers, runs, repos, pending, myMachines] = await Promise.all([
				api<Me>('/v1/me'),
				api<Worker[]>('/v1/workers'),
				api<RunSummary[]>('/v1/runs?limit=100'),
				api<{ added: string[] }>('/v1/repos'),
				api<Enrollment[]>('/v1/enrollments'),
				api<MyMachine[]>('/v1/me/machines').catch(() => [] as MyMachine[])
			]);
			this.me = me;
			this.workers = workers;
			this.myMachines = myMachines;
			this.runs = runs;
			this.pending = pending;
			telemetry.ingest(workers, runs);
			this.added = new Set(repos.added);
			void this.#migrateAdded(workers, repos.added);
			if (!this.setup) this.setup = await api<Setup>('/v1/setup');
			void this.#loadMembers();
			void projects.load();
			this.conn = 'ok';
			this.connError = '';
			this.loaded = true;
		} catch (e) {
			// The remembered org is gone (left it, or another account): fall back to the first one.
			if (e instanceof ApiError && e.status === 403 && this.orgId && retry) {
				this.switchOrg('');
				return;
			}
			this.conn = e instanceof Unauthorized ? 'unauthorized' : 'unreachable';
			this.connError = e instanceof ApiError ? `The control plane answered ${e.status}: ${e.message}` : "The browser couldn't reach the control plane. Check that it is running and that this device can get to it.";
		}
	}

	/** Try again now instead of waiting for the next poll. */
	async retry() {
		this.retrying = true;
		try {
			await this.refresh();
		} finally {
			this.retrying = false;
		}
	}

	clearUpdateNotice() {
		this.#updatesCleared = this.setup?.build ?? '';
		try { localStorage.setItem(UPDATES_CLEARED, this.#updatesCleared); } catch { /* storage blocked: lasts until reload */ }
	}

	/** The org's members, refreshed when the org changes and every minute or so. */
	async #loadMembers(force = false) {
		const org = this.org;
		if (!this.me?.user || !org) {
			this.members = [];
			return;
		}
		if (!force && this.#membersFor === org.id && Date.now() - this.#membersAt < 60_000) return;
		this.#membersFor = org.id;
		this.#membersAt = Date.now();
		try {
			this.members = await api<Member[]>(`/v1/orgs/${org.id}/members`);
		} catch {
			/* keep what we had */
		}
	}

	reloadMembers() {
		return this.#loadMembers(true);
	}

	/** A machine's name for people; its id when it isn't in the list (gone, or not loaded yet). */
	workerName(id: string | null | undefined): string {
		return id ? (this.workers.find((w) => w.id === id)?.display_name || id) : '';
	}

	/** A user's login, if they are in this org. */
	login(id: string | null | undefined): string | null {
		return id ? (this.memberLogin.get(id) ?? null) : null;
	}

	/** Whether a thread (or message) was started by someone else; unknown authors count as yours. */
	othersRun(r: { created_by?: string | null }): boolean {
		return !!r.created_by && !!this.userId && r.created_by !== this.userId;
	}

	async loadArchived() {
		try {
			this.archived = await api<RunSummary[]>('/v1/runs?archived=true&limit=100');
		} catch (e) {
			toast.error('Could not load archived tasks', { description: (e as Error).message });
		}
	}

	/** Archive a thread (or bring it back), moving it between the lists at once; archiving offers an undo. */
	async setArchived(r: RunSummary, archived: boolean) {
		const moved = { ...r, archived_at: archived ? new Date().toISOString() : null };
		const [from, to] = archived ? ['runs', 'archived'] as const : ['archived', 'runs'] as const;
		const before = { runs: this.runs, archived: this.archived };
		if (this[from]) this[from] = this[from]!.filter((x) => x.id !== r.id);
		if (this[to]) this[to] = [moved, ...this[to]!].sort((a, b) => b.last_activity_at.localeCompare(a.last_activity_at));
		try {
			await api(`/v1/runs/${r.id}/archive`, { method: 'POST', body: JSON.stringify({ archived }) });
			if (archived) toast('Archived', { description: topic(r).slice(0, 80), action: { label: 'Undo', onClick: () => void this.setArchived(moved, false) } });
		} catch (e) {
			Object.assign(this, before);
			toast.error(archived ? 'Could not archive' : 'Could not unarchive', { description: (e as Error).message });
		}
		void this.refresh();
	}

	/** Snooze a thread until `until` (or wake it with null), at once; snoozing offers an undo. */
	async setSnoozed(r: RunSummary, until: Date | null) {
		const iso = until?.toISOString() ?? null;
		const before = this.runs;
		this.runs = this.runs.map((x) => (x.id === r.id ? { ...x, snoozed_until: iso } : x));
		try {
			await api(`/v1/runs/${r.id}/snooze`, { method: 'POST', body: JSON.stringify({ until: iso }) });
			if (until) toast('Snoozed until ' + wakeLabel(until, Date.now()), { description: topic(r).slice(0, 80), action: { label: 'Undo', onClick: () => void this.setSnoozed(r, null) } });
		} catch (e) {
			this.runs = before;
			toast.error(until ? 'Could not snooze' : 'Could not unsnooze', { description: (e as Error).message });
		}
		void this.refresh();
	}

	/** Pin a thread to the top of the list (or unpin it), at once. */
	async setPinned(r: RunSummary, pinned: boolean) {
		const at = pinned ? (r.pinned_at ?? new Date().toISOString()) : null;
		const before = { runs: this.runs, archived: this.archived };
		const mark = (list: RunSummary[]) => list.map((x) => (x.id === r.id ? { ...x, pinned_at: at } : x));
		this.runs = mark(this.runs);
		if (this.archived) this.archived = mark(this.archived);
		try {
			await api(`/v1/runs/${r.id}/pin`, { method: 'POST', body: JSON.stringify({ pinned }) });
		} catch (e) {
			Object.assign(this, before);
			toast.error(pinned ? 'Could not pin' : 'Could not unpin', { description: (e as Error).message });
		}
		void this.refresh();
	}

	/** Show `title` on the thread `id` everywhere on the page. */
	#titled(id: string, title: string) {
		this.titles = { ...this.titles, [id]: title };
		const mark = (list: RunSummary[]) => list.map((x) => (x.id === id ? { ...x, title } : x));
		this.runs = mark(this.runs);
		if (this.archived) this.archived = mark(this.archived);
	}

	/** Rename a thread. Throws when the control plane refuses, for the dialog to say why. */
	async renameThread(id: string, title: string) {
		const root = await api<{ id: string; title: string | null }>(`/v1/runs/${id}/title`, { method: 'PUT', body: JSON.stringify({ title }) });
		this.#titled(root.id, root.title ?? title);
	}

	/** Have a thread's agent write its title again, on the thread's machine, and show it when it's done. */
	async regenerateTitle(id: string) {
		if (this.retitling[id]) return;
		this.retitling = { ...this.retitling, [id]: true };
		type Job = { state: 'waiting' | 'working' | 'done' | 'failed'; title: string | null; message: string | null };
		const path = `/v1/runs/${id}/title/regenerate`;
		try {
			let job = await api<Job>(path, { method: 'POST' });
			const until = Date.now() + 4 * 60_000;
			while (job.state !== 'done' && job.state !== 'failed') {
				if (Date.now() > until) throw new Error("The thread's machine didn't answer in time.");
				await new Promise((ok) => setTimeout(ok, 1500));
				// A 404 now means the control plane restarted and forgot the job.
				job = await api<Job>(path).catch((e) => {
					throw e instanceof ApiError && e.status === 404 ? new Error('The control plane restarted; try again.') : e;
				});
			}
			if (job.state === 'failed' || !job.title) throw new Error(job.message || 'The agent wrote no title.');
			this.#titled(id, job.title);
		} catch (e) {
			toast.error('Could not write a new title', { description: (e as Error).message });
		} finally {
			this.retitling = Object.fromEntries(Object.entries(this.retitling).filter(([k]) => k !== id));
		}
	}

	/** Rename the org the page acts in (owners). */
	async renameOrg(name: string) {
		const org = this.org;
		if (!org || !this.me) return;
		const r = await api<{ name: string }>(`/v1/orgs/${org.id}`, { method: 'PATCH', body: JSON.stringify({ name }) });
		this.me = { ...this.me, orgs: this.me.orgs.map((o) => (o.id === org.id ? { ...o, name: r.name } : o)) };
		void this.refresh();
	}

	/** Act in another of the user's orgs: everything on the page is per org. */
	switchOrg(id: string) {
		setOrg(id);
		this.orgId = id;
		this.workers = [];
		this.runs = [];
		this.archived = null;
		this.agentFilesRepo = null;
		this.pending = [];
		this.members = [];
		this.#membersFor = '';
		projects.reset();
		this.added = null;
		this.setup = null;
		this.#migrated = false;
		this.loaded = false;
		this.conn = 'connecting';
		if (location.hash.startsWith('#/runs/')) location.hash = '#/runs';
		else if (location.hash.startsWith('#/rooms/')) location.hash = '#/rooms';
		void this.refresh(false);
	}

	async signIn(key: string): Promise<boolean> {
		if (!(await keyWorks(key))) return false;
		setKey(key);
		this.conn = 'connecting';
		this.setup = null;
		await this.refresh();
		return true;
	}

	async signOut() {
		if (this.me?.user) await fetch('/auth/logout', { method: 'POST', credentials: 'same-origin' }).catch(() => {});
		setKey('');
		setOrg('');
		this.orgId = '';
		this.me = null;
		this.conn = 'unauthorized';
	}

	/** Every repo any machine reports, name -> machines (online ones first). */
	allRepos = $derived.by(() => {
		const m = new Map<string, Worker[]>();
		[...this.workers]
			.sort((a, b) => Number(b.online) - Number(a.online))
			.forEach((w) =>
				(w.capabilities.repos ?? []).forEach((r) => {
					const k = repoKey(r);
					const list = m.get(k) ?? [];
					if (!list.includes(w)) list.push(w); // a machine can hold several clones
					m.set(k, list);
				})
			);
		return m;
	});

	onlineRepos = $derived(new Set(this.online.flatMap((w) => (w.capabilities.repos ?? []).map(repoKey))));

	/** What the composer's repo menu offers: the chosen repos, or all of them when there are only a few. */
	composerRepos = $derived.by(() => {
		const FEW = 8;
		const picked =
			this.added && this.added.size ? [...this.added] : this.onlineRepos.size <= FEW ? [...this.onlineRepos] : [];
		return picked.sort((a, b) => a.localeCompare(b));
	});

	#migrated = false;
	/** Repos chosen before identities existed are stored by folder name; convert them once. */
	async #migrateAdded(workers: Worker[], added: string[]) {
		if (this.#migrated || !added.length) return;
		const byName = new Map<string, string>();
		workers.forEach((w) => (w.capabilities.repos ?? []).forEach((r) => { if (r.id && r.id !== r.name) byName.set(r.name, r.id); }));
		if (!byName.size) return; // workers have not reported identities yet
		this.#migrated = true;
		// Also repair ids whose host was an SSH alias (`github.com-work/org/repo`): same path, real host.
		const keys = new Set(workers.flatMap((w) => (w.capabilities.repos ?? []).map(repoKey)));
		const byPath = new Map<string, string[]>();
		keys.forEach((k) => { const p = k.split('/').slice(1).join('/'); if (p) byPath.set(p, [...(byPath.get(p) ?? []), k]); });
		const fix = (n: string) => {
			if (keys.has(n)) return n;
			if (byName.has(n)) return byName.get(n)!;
			const same = byPath.get(n.split('/').slice(1).join('/'));
			return same && same.length === 1 ? same[0] : n;
		};
		const next = [...new Set(added.map(fix))];
		if (next.length !== added.length || next.some((n, i) => n !== added[i])) await this.saveAdded(next);
	}

	/** Pin a repo to the top of the repo menu, or unpin it: shown at once, undone if saving fails. */
	async togglePinned(repo: string) {
		const before = this.added ?? new Set<string>();
		const next = new Set(before);
		if (!next.delete(repo)) next.add(repo);
		this.added = next;
		try {
			await this.saveAdded([...next]);
		} catch (e) {
			this.added = before;
			throw e;
		}
	}

	async saveAdded(names: string[]) {
		const r = await api<{ added: string[] }>('/v1/repos', { method: 'PUT', body: JSON.stringify({ added: names }) });
		this.added = new Set(r.added);
		return r.added;
	}
}

export const fleet = new Fleet();

const INSTALL = 'curl -fsSL https://raw.githubusercontent.com/foodaka/side-fleet/main/install.sh | sh';
export const installCmd = INSTALL;

/** The connect line. Without a static token (hosted orgs) the machine asks to join and is approved on Machines. */
export function connectCmd(masked: boolean) {
	const t = fleet.setup?.worker_token;
	if (!t) return `sidefleet connect --control ${location.origin}`;
	const tok = masked ? t.slice(0, 4) + '••••••••' : t;
	return `sidefleet connect --control ${location.origin} --token ${tok}`;
}

export function agentPrompt(masked: boolean) {
	const t = fleet.setup?.worker_token;
	if (!t)
		return `Read ${location.origin}/connect.md and follow it to connect this machine to Sidefleet. Control plane: ${location.origin}. There is no token: run connect without --token and tell me the code it prints so I can approve it on the Machines page.`;
	const tok = masked ? t.slice(0, 4) + '••••••••' : t;
	return `Read ${location.origin}/connect.md and follow it to connect this machine to Sidefleet. Control plane: ${location.origin}. Worker token: ${tok} (keep it out of logs and your summary).`;
}
