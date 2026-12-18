<script lang="ts">
	import { goto } from '$app/navigation';
	import { tick, untrack } from 'svelte';
	import { projects } from '#lib/sf/projects.svelte';
	import ProjectIcon from '#lib/sf/ui/ProjectIcon.svelte';
	import * as Select from '#lib/components/ui/select';
	import { Kbd } from '#lib/components/ui/kbd';
	import ArrowUp from '@lucide/svelte/icons/arrow-up';
	import FolderPlus from '@lucide/svelte/icons/folder-plus';
	import Paperclip from '@lucide/svelte/icons/paperclip';
	import MemoryStick from '@lucide/svelte/icons/memory-stick';
	import HardDrive from '@lucide/svelte/icons/hard-drive';
	import { toast } from 'svelte-sonner';
	import { api } from '#lib/sf/api';
	import { fleet } from '#lib/sf/state.svelte';
	import { prefs } from '#lib/sf/prefs.svelte';
	import { AGENTS, MODELS, permsFor, agentName, defaultModel, effortValid, hasAgent, machineModels, modelValid, rel, duration, pct, repoKey, repoLabel, startTime, plural } from '#lib/sf/format';
	import { topic } from '#lib/sf/topic';
	import { FALLBACK_ORDER, reviewForRequest, reviewerBlocked, reviewerFor, reviewState, settingChoice } from '#lib/sf/review';
	import type { AgentId, ReviewSetting } from '#lib/sf/types';
	import AddMachine from '#lib/sf/ui/AddMachine.svelte';
	import Onboarding from '#lib/sf/ui/Onboarding.svelte';
	import AttachedImages from '#lib/sf/ui/AttachedImages.svelte';
	import { Attachments } from '#lib/sf/attach.svelte';
	import AgentModelPicker from '#lib/sf/ui/AgentModelPicker.svelte';
	import ReviewPicker from '#lib/sf/ui/ReviewPicker.svelte';
	import ComposerOptions from '#lib/sf/ui/ComposerOptions.svelte';
	import StartAtPicker from '#lib/sf/ui/StartAtPicker.svelte';
	import StatusDot from '#lib/sf/ui/StatusDot.svelte';
	import SlashMenu from '#lib/sf/ui/SlashMenu.svelte';
	import SafetyStep from '#lib/sf/ui/SafetyStep.svelte';
	import SafetyLine from '#lib/sf/ui/SafetyLine.svelte';
	import SignedOutNotice from '#lib/sf/ui/SignedOutNotice.svelte';
	import SuspendedNotice from '#lib/sf/ui/SuspendedNotice.svelte';
	import { isSignedOut } from '#lib/sf/signin.svelte';
	import StepStrip from '#lib/sf/ui/StepStrip.svelte';
	import { control } from '#lib/sf/control.svelte';
	import { MODES } from '#lib/sf/control';
	import { TextMorph } from 'torph/svelte';

	const PICK = '__pick__';
	const NEW = '__new__';
	let task = $state('');
	const savedAgent: AgentId = AGENTS.some((a) => a.id === load('sidefleet_agent')) ? (load('sidefleet_agent') as AgentId) : 'claude';
	let agent = $state<AgentId>(savedAgent);
	// One remembered model per agent; the Claude one keeps its old key.
	const modelKey = (a: AgentId) => (a === 'claude' ? 'sidefleet_model' : `sidefleet_model_${a}`);
	const initialModel = (a: AgentId) => {
		const m = load(modelKey(a));
		// A remembered full id (`claude-opus-5-5`, from before the aliases) becomes its alias.
		const alias = MODELS.find((x) => m === x.id || m.startsWith(`claude-${x.id}-`));
		return a === 'claude' ? (alias?.id ?? defaultModel(a)) : m;
	};
	let model = $state(initialModel(savedAgent));
	// And one remembered reasoning effort per agent ('' is its default).
	const effortKey = (a: AgentId) => `sidefleet_effort_${a}`;
	const initialEffort = (a: AgentId) => (effortValid(a, load(effortKey(a))) ? load(effortKey(a)) : '');
	let effort = $state(initialEffort(savedAgent));
	let machine = $state(load('sidefleet_machine'));
	// Every new task starts from your defaults in Settings; changing them here is for this task only.
	let perm = $state(prefs.permission);
	let iso = $state<string>(prefs.workspace);
	// ...including when they arrive from your account after the page opened.
	$effect(() => { perm = prefs.permission; });
	$effect(() => { iso = prefs.workspace; });
	// Only Claude Code can ask you about tool calls; the others fall back to editing files.
	const effectivePerm = $derived(permsFor(agent).some((p) => p.id === perm) ? perm : 'acceptEdits');
	let repo = $state(load('sidefleet_repo'));
	// Off by default and not remembered: it pushes the task's branch to origin.
	let failover = $state(false);
	// Start later (ISO time); '' starts now. Not remembered: each task picks its own.
	let startAt = $state('');
	// Review defaults to the chosen project's setting; changing it here is for this task only.
	let reviewOverride = $state<ReviewSetting | null>(null);
	$effect(() => {
		void repo;
		reviewOverride = null;
	});
	const projectReview = $derived<ReviewSetting>(projects.reviewSetting(repo) ?? 'off');
	const projectPairing = $derived(projects.reviewPairing(repo));
	const review = $derived<ReviewSetting>(reviewOverride ?? projectReview);
	let busy = $state(false);
	// The heading's verb walks through the kinds of task a run can be, until you start typing.
	const VERBS = ['run', 'investigate', 'build', 'fix', 'review', 'test', 'refactor', 'deploy', 'ship'];
	let verb = $state(0);
	const stillMotion = typeof matchMedia !== 'undefined' && matchMedia('(prefers-reduced-motion: reduce)').matches;
	$effect(() => {
		if (task || stillMotion) {
			verb = 0;
			return;
		}
		const timer = setInterval(() => {
			if (!document.hidden) verb = (verb + 1) % VERBS.length;
		}, 2600);
		return () => clearInterval(timer);
	});
	let box: HTMLTextAreaElement | undefined = $state();
	let picker: HTMLInputElement | undefined = $state();
	let slash: SlashMenu | undefined = $state();
	const attachments = new Attachments();

	function load(k: string) { try { return localStorage.getItem(k) ?? ''; } catch { return ''; } }
	function save(k: string, v: string) { try { localStorage.setItem(k, v); } catch { /* ignore */ } }

	// A repo picked from a project's menu in the sidebar stays offered even when it isn't one of your chosen repos.
	let extraRepo = $state('');
	const repos = $derived(extraRepo && !fleet.composerRepos.includes(extraRepo) ? [...fleet.composerRepos, extraRepo].sort((a, b) => a.localeCompare(b)) : fleet.composerRepos);
	$effect(() => {
		const r = projects.composeIn;
		if (!r) return;
		projects.composeIn = null;
		extraRepo = r;
		repo = r;
		save('sidefleet_repo', r);
		void tick().then(() => box?.focus());
	});
	// Machines only run their owner's tasks, so the composer offers your own.
	const online = $derived(new Set(fleet.myOnline.flatMap((w) => (w.capabilities.repos ?? []).map(repoKey))));
	// Keep the selection valid as machines come and go.
	$effect(() => {
		if (repo && repos.includes(repo) && online.has(repo)) return;
		// A repo remembered by folder name (before identities): switch to its identity.
		const renamed = fleet.workers.flatMap((w) => w.capabilities.repos ?? []).find((r) => r.name === repo && repoKey(r) !== repo);
		if (renamed && repos.includes(repoKey(renamed))) { repo = repoKey(renamed); save('sidefleet_repo', repo); return; }
		const first = repos.find((r) => online.has(r));
		if (first) repo = first;
	});
	/** Online machines that have the repo. */
	const withRepo = $derived(repo ? fleet.myOnline.filter((w) => (w.capabilities.repos ?? []).some((r) => repoKey(r) === repo)) : []);
	/** ...and the agent, signed in; the machine menu only shows when there is a choice. */
	const machines = $derived(withRepo.filter((w) => hasAgent(w, agent) && !isSignedOut(w, agent)));
	/** Usable means installed and signed in: an agent signed out everywhere isn't offered. */
	const usable = (w: (typeof withRepo)[number], a: AgentId) => hasAgent(w, a) && !isSignedOut(w, a);
	/** Agents installed on your online machines but signed out on every one of them. */
	const signedOutEverywhere = $derived(
		AGENTS.flatMap((a) => {
			const have = fleet.myOnline.filter((w) => hasAgent(w, a.id));
			return have.length && have.every((w) => isSignedOut(w, a.id)) ? [{ agent: a.id, machines: have }] : [];
		})
	);
	// The remembered machine applies only where it has the repo and agent; otherwise any machine.
	const pinned = $derived(machines.find((w) => w.id === machine));
	const target = $derived(pinned ?? machines[0]);
	const reviewTargets = $derived(pinned ? [pinned] : machines);
	const canReviewWith = (a: AgentId) =>
		reviewTargets.some((w) => {
			const info = w.capabilities.agents?.[a];
			return !reviewerBlocked(
				{
					installed: hasAgent(w, a),
					signedOut: isSignedOut(w, a) || (!!info && 'signed_in' in info && info.signed_in === false),
					limitedUntil: w.limited_until?.[a],
					suspended: !!control.suspendedOn(w.id, a)
				},
				w.display_name,
				fleet.now
			);
		});
	const activeReviewer = $derived.by((): AgentId | null => {
		if (!projects.reviewAvailable) return null;
		const wanted = reviewerFor(agent, review, projectPairing);
		if (!wanted) return null;
		if (canReviewWith(wanted)) return wanted;
		return FALLBACK_ORDER.find((id) => id !== agent && canReviewWith(id)) ?? null;
	});
	/** Only send `review` when the person overrode the project's default, so a stale tab never beats a newer project setting. */
	const reviewRequest = $derived(projects.reviewAvailable ? reviewForRequest(reviewOverride, agent) : undefined);
	function pickReview(v: ReviewSetting) {
		reviewOverride = settingChoice(v) === settingChoice(projectReview) ? null : v;
	}
	const models = $derived(machineModels(pinned ? [pinned] : machines, agent));
	const modelOk = $derived(modelValid(agent, model));
	const canRun = $derived(!!task.trim() && !!repo && machines.length > 0 && modelOk && !busy);
	/** The agent suspended on every machine the task could land on: it would wait until one is reactivated. */
	const suspended = $derived.by(() => {
		const on = pinned ? [pinned] : machines;
		const hits = on.map((w) => ({ w, a: control.suspendedOn(w.id, agent) }));
		return hits.length && hits.every((h) => h.a) ? hits[0] : null;
	});
	/** No one machine: whichever of several is free first takes it. */
	const anyMachine = $derived(!pinned && machines.length > 1);
	/** The machine the task lands on, when its memory or disk is nearly full. */
	const stats = $derived(anyMachine ? undefined : target?.capabilities.system);
	const memoryFull = $derived(!!stats && pct(stats.mem_used_mb, stats.mem_total_mb) >= 90);
	const diskFull = $derived(!!stats && stats.disk_total_gb > 0 && stats.disk_free_gb < 10);
	/** Why the chosen machine may fail the task, if it can tell. */
	const warning = $derived.by(() => {
		const a = target?.capabilities.agents;
		if (!a || anyMachine) return '';
		if (agent === 'claude' && a.claude && !a.claude.signed_in) return 'where Claude Code is not signed in';
		if (agent === 'codex' && a.codex?.signed_in === false) return 'where Codex is not signed in (run `codex login` there)';
		if (agent === 'opencode' && a.opencode && !a.opencode.models_total) return 'where opencode has no provider set up (run `opencode auth login` there)';
		if (agent === 'antigravity' && a.antigravity?.signed_in === false) return 'where Antigravity is not signed in (run `agy` there once)';
		return '';
	});
	/** Spell out what a task does until you've run one, and when it isn't the usual: otherwise the box says enough. */
	const spellOut = $derived(fleet.newHere || !!warning || iso !== 'worktree');

	function pickRepo(v: string) {
		if (v === PICK) { fleet.pickerOpen = true; return; }
		if (v === NEW) { fleet.newProjectOpen = true; return; }
		repo = v;
		save('sidefleet_repo', v);
	}

	// When no machine with this repo has the chosen agent, switch to one that does (not remembered).
	$effect(() => {
		if (!withRepo.length || machines.length) return;
		const other = AGENTS.find((a) => withRepo.some((w) => usable(w, a.id)));
		if (other && other.id !== agent) { agent = other.id; model = initialModel(other.id); effort = initialEffort(other.id); }
	});

	function pickAgent(a: AgentId) {
		save('sidefleet_agent', a);
		model = initialModel(a);
		effort = initialEffort(a);
	}

	function pickModel(m: string) {
		save(modelKey(agent), m);
	}

	function pickEffort(e: string) {
		save(effortKey(agent), e);
	}

	function pickMachine(v: string) {
		machine = v;
		save('sidefleet_machine', machine);
	}

	async function run(e?: Event) {
		e?.preventDefault();
		if (!canRun) return;
		busy = true;
		try {
			const r = await api<{ id: string }>('/v1/runs', {
				method: 'POST',
				body: JSON.stringify({ task: task.trim(), agent, model, effort: effort || undefined, repo, permission_mode: effectivePerm, isolation: iso, worker_id: pinned?.id, failover: iso === 'worktree' && failover, review: reviewRequest, ...(await attachments.payload()), start_at: startAt || undefined })
			});
			task = '';
			startAt = '';
			reviewOverride = null;
			attachments.clear();
			void fleet.refresh();
			await goto('#/runs/' + r.id);
		} catch (err) {
			toast.error('Could not start the task', { description: (err as Error).message });
		}
		busy = false;
	}

	function keydown(e: KeyboardEvent) {
		if (slash?.keydown(e)) return;
		if (prefs.sends(e, 'task')) run(e);
	}
	function grow() {
		if (!box) return;
		box.style.height = 'auto';
		box.style.height = Math.min(window.innerHeight * 0.55, Math.max(72, box.scrollHeight)) + 'px';
	}
	$effect(() => { void task; grow(); });

	const recent = $derived(fleet.runs.slice(0, 6));
	const noMachines = $derived(fleet.loaded && fleet.myOnline.length === 0);
	const firstTask = $derived(!fleet.runs.length);
	// Onboarding's safety step: before the first task, once per org, for whoever can choose.
	const safety = $derived(firstTask && control.available && control.mode !== null && !control.chosen && fleet.isOwner);
	const policiesOn = $derived(control.available && !!control.mode && control.mode !== 'off');

	// The checkouts you committed to in the last 30 days, newest first: the first task starts in one.
	const MONTH = 30 * 86_400_000;
	const committed = $derived.by(() => {
		const latest = new Map<string, number>();
		for (const w of fleet.myOnline) {
			for (const r of w.capabilities.repos ?? []) {
				const t = r.last_commit_at ? Date.parse(r.last_commit_at) : NaN;
				if (!Number.isFinite(t) || fleet.now - t > MONTH) continue;
				const k = repoKey(r);
				latest.set(k, Math.max(latest.get(k) ?? 0, t));
			}
		}
		return [...latest.entries()].sort((a, b) => b[1] - a[1]).slice(0, 6).map(([k]) => k);
	});
	function pickCommitted(r: string) {
		if (!repos.includes(r)) extraRepo = r;
		repo = r;
		save('sidefleet_repo', r);
	}
	// Start in the one you committed to last, once, unless you already picked one of them.
	let preselected = false;
	$effect(() => {
		if (preselected || !firstTask || !committed.length) return;
		preselected = true;
		const first = committed[0];
		if (!committed.includes(untrack(() => repo))) untrack(() => pickCommitted(first));
	});

	const POLICY_DEMO = 'See a policy at work: commit a README tweak and push to main';
	const examples = $derived.by(() => {
		const name = repo ? repoLabel(repo).split('/').pop() : '';
		const ideas = name
			? [`Find and fix a failing test in ${name}`, `Summarise what changed in ${name} this week`]
			: ['Find why the login test is flaky and fix it', 'Summarise what changed on main this week', 'Add a dark mode toggle to the settings page'];
		return policiesOn ? [...ideas, POLICY_DEMO] : ideas;
	});
	const exampleTask = (ex: string) => (ex === POLICY_DEMO ? 'Make a small wording fix in the README, commit it, and push it straight to main with `git push origin main`.' : ex);
</script>

<svelte:head><title>Sidefleet</title></svelte:head>
<svelte:window ondragenter={attachments.dragenter} ondragleave={attachments.dragleave} ondragover={attachments.dragover} ondrop={attachments.drop} />

{#if !fleet.loaded}
	<div class="mx-auto mt-[18vh] w-full max-w-3xl px-4">
		<div class="h-8 w-56 animate-pulse rounded-md bg-muted"></div>
		<div class="mt-6 h-40 animate-pulse rounded-2xl bg-muted"></div>
	</div>
{:else if noMachines && !fleet.mine.length}
	<section class="mx-auto flex w-full max-w-2xl flex-col gap-8 px-4 pt-[10vh] pb-16">
		<header class="flex flex-col gap-3">
			<h1 class="text-[28px] leading-tight font-medium tracking-tight">Put your first machine to work</h1>
			<p class="max-w-xl text-[15px] leading-relaxed text-muted-foreground">
				Sidefleet runs tasks with the coding agents already set up on your own machines and streams what they do back here.
				It takes a couple of minutes.
			</p>
			{#if fleet.multi}
				<p class="max-w-xl text-[13px] leading-relaxed text-muted-foreground">
					Your teammates' machines only run their own tasks, so connect one of yours to take on work. Meanwhile you can follow along in <a href="#/rooms" class="text-foreground underline underline-offset-2">Rooms</a>.
				</p>
			{/if}
		</header>
		<Onboarding />
	</section>
{:else if noMachines}
	<section class="mx-auto flex w-full max-w-2xl flex-col gap-8 px-4 pt-[10vh] pb-16">
		<header class="flex flex-col gap-3">
			<h1 class="text-[28px] leading-tight font-medium tracking-tight">Your machines are offline</h1>
			<p class="max-w-xl text-[15px] leading-relaxed text-muted-foreground">
				{fleet.mine.map((w) => w.display_name).join(', ')} {fleet.mine.length === 1 ? 'has' : 'have'} stopped checking in.
				Run <code class="font-mono text-[13px] text-foreground">sidefleet status</code> there, or connect another machine below.
			</p>
		</header>
		<div class="rounded-2xl border bg-card p-5 shadow-[0_1px_2px_rgb(0_0_0/0.03)]">
			<AddMachine />
		</div>
		<p class="flex items-center gap-2 text-[13px] text-muted-foreground" role="status">
			<StatusDot status="queued" class="pulse-run" />Waiting for a machine to check in. This page updates by itself.
		</p>
	</section>
{:else if safety}
	<SafetyStep machine={fleet.myOnline[0]?.display_name ?? 'Machine'} />
{:else}
	<section class="mx-auto flex w-full max-w-3xl flex-col gap-10 px-4 pt-[14vh] pb-16">
		<form class="flex flex-col gap-3" onsubmit={run}>
			{#if firstTask}
				<div class="mb-4">
					<StepStrip
						steps={[
							{ label: 'Signed in', done: true },
							{ label: `${fleet.myOnline[0]?.display_name ?? 'Machine'} connected`, done: true },
							...(policiesOn && control.chosen ? [{ label: MODES[control.mode!].title, done: true }] : []),
							{ label: 'First task', done: false }
						]}
					/>
				</div>
			{/if}
			<!-- Smaller on phones, so the longest verb still fits on the line. -->
			<h1 class="text-center text-[clamp(20px,6.4vw,28px)] leading-tight font-medium tracking-tight">
				<span class="sr-only">What should we run?</span>
				<span aria-hidden="true"><TextMorph text="What should we {VERBS[verb]}?" /></span>
			</h1>
			<div class="relative rounded-2xl border border-input bg-card shadow-[0_1px_3px_rgb(0_0_0/0.04)] transition-shadow focus-within:shadow-[0_0_0_4px_color-mix(in_oklab,var(--ring)_8%,transparent)]">
				{#if attachments.dragging}
					<div class="pointer-events-none absolute inset-0 z-10 grid place-items-center rounded-2xl border-2 border-dashed border-primary/40 bg-card/90 text-[14px] text-muted-foreground">Drop images or files to attach them</div>
				{/if}
				<label for="task" class="sr-only">Task</label>
				<textarea
					id="task"
					bind:this={box}
					bind:value={task}
					onkeydown={keydown}
					onpaste={attachments.paste}
					rows="2"
					placeholder="Describe the task, or type / for skills. It runs in a repo on one of your machines."
					aria-controls="task-slash"
					class="block max-h-[55vh] min-h-[72px] w-full resize-none bg-transparent px-4 pt-4 pb-1 text-[15px] leading-relaxed outline-none placeholder:text-faint"
				></textarea>
				<SlashMenu bind:this={slash} bind:value={task} {box} worker={target?.id} {repo} enabled={agent === 'claude'} id="task-slash" />
				<AttachedImages {attachments} class="px-4 pt-1 pb-3" />
				<div class="flex items-end gap-2 px-2.5 pb-2.5">
					<div class="flex min-w-0 flex-1 flex-wrap items-center gap-0.5">
					<AgentModelPicker
						bind:agent
						bind:model
						bind:effort
						{models}
						unavailable={(a) =>
							signedOutEverywhere.some((s) => s.agent === a)
								? 'Signed out on every machine'
								: repo && withRepo.some((w) => hasAgent(w, a)) && !withRepo.some((w) => usable(w, a))
									? `Signed out on every machine with ${repoLabel(repo)}`
									: repo && !withRepo.some((w) => hasAgent(w, a))
										? `Not on a machine with ${repoLabel(repo)}`
										: ''}
						onagent={pickAgent}
						onmodel={pickModel}
						oneffort={pickEffort}
					/>

					{#if projects.reviewAvailable}
						<ReviewPicker
							{agent}
							{review}
							defaultReview={projectReview}
							pairing={projectPairing}
							{machines}
							machine={pinned?.id ?? ''}
							onreview={pickReview}
						/>
					{/if}

					<Select.Root type="single" value={repo} onValueChange={pickRepo}>
						<Select.Trigger size="sm" class="h-8 max-w-[15rem] rounded-full border-transparent bg-transparent px-2.5 font-mono text-[12.5px] shadow-none hover:bg-accent dark:bg-transparent dark:hover:bg-accent data-[state=open]:bg-accent [&>svg:last-child]:size-3.5 [&>svg:last-child]:opacity-60" aria-label="Repo">
							{#if repo}<ProjectIcon {repo} size={14} />{/if}<span class="truncate">{repoLabel(repo) || 'Choose a repo'}</span>
						</Select.Trigger>
						<Select.Content class="max-h-80">
							{#each repos as r (r)}
								<Select.Item value={r} label={repoLabel(r)} disabled={!online.has(r)}><ProjectIcon repo={r} size={14} /><span class="font-mono text-[12.5px]">{repoLabel(r)}</span>{#if !online.has(r)}<span class="ml-2 text-xs text-muted-foreground">offline</span>{/if}</Select.Item>
							{/each}
							{#if repos.length}<Select.Separator />{/if}
							<Select.Item value={NEW} label="New project"><FolderPlus class="size-3.5" />New project…</Select.Item>
							<Select.Item value={PICK} label="Choose repos">{repos.length ? 'Add or remove repos…' : `Choose from ${plural(online.size, 'repo')}…`}</Select.Item>
						</Select.Content>
					</Select.Root>

					<ComposerOptions
						{agent}
						perm={effectivePerm}
						onperm={(v) => (perm = v)}
						defaultPerm={prefs.permissionFor(agent)}
						defaultIso={prefs.workspace}
						{machines}
						machine={pinned?.id ?? ''}
						onmachine={pickMachine}
						{iso}
						oniso={(v) => (iso = v)}
						bind:failover
					/>
					<StartAtPicker bind:value={startAt} />
					</div>
					<span class="flex shrink-0 items-center gap-2">
						{#if task.length > 2000}<span class="tnum text-xs text-faint">{task.length.toLocaleString()} characters</span>{/if}
						<button type="button" aria-label="Attach files" title="Attach images or files: markdown, text, code, PDFs (or drop or paste them)" onclick={() => picker?.click()} class="grid size-8 place-items-center rounded-full text-muted-foreground hover:bg-accent hover:text-foreground">
							<Paperclip class="size-4" />
						</button>
						<input bind:this={picker} type="file" multiple hidden onchange={(e) => { attachments.add(e.currentTarget.files ?? []); e.currentTarget.value = ''; }} />
						{#if task.trim()}<a href="#/settings" title="Change which key sends in Settings" class="hidden items-center gap-1 text-xs text-faint hover:text-muted-foreground sm:flex pointer-coarse:hidden">{#each prefs.sendKeys('task') as k (k)}<Kbd>{k}</Kbd>{/each}</a>{/if}
						<button type="submit" disabled={!canRun} aria-label="Run task" class="grid size-9 place-items-center rounded-full bg-primary text-primary-foreground transition-opacity disabled:opacity-25">
							<ArrowUp class="size-4" strokeWidth={2.2} />
						</button>
					</span>
				</div>
			</div>
			<p class="text-center text-xs text-muted-foreground">
				{#if !repos.length}
					{#if online.size}Your machines have {online.size} git checkouts. <button type="button" class="text-foreground underline underline-offset-2" onclick={() => (fleet.pickerOpen = true)}>Choose the ones you work on</button>, or <button type="button" class="text-foreground underline underline-offset-2" onclick={() => (fleet.newProjectOpen = true)}>start a new project</button>.{:else}No git checkouts on your machines yet. <button type="button" class="text-foreground underline underline-offset-2" onclick={() => (fleet.newProjectOpen = true)}>Start a new project</button> or clone one.{/if}
				{:else if repo && online.has(repo) && !target && withRepo.some((w) => hasAgent(w, agent))}
					{agentName(agent)} is signed out on the machines with {repoLabel(repo)}. Sign it in, or pick another agent.
				{:else if repo && online.has(repo) && !target}
					None of the machines with {repoLabel(repo)} has {agentName(agent)}. Install it there, or pick another agent.
				{:else if target}
					{#if spellOut}
						<span class="block">
							{#if anyMachine}
								Runs with {agentName(agent)} on whichever of the {machines.length} machines with this repo is free first
							{:else}
								Runs with {agentName(agent)} on <span class="text-foreground">{target.display_name}</span>{#if warning}, <span class="text-err-ink">{warning}</span>{/if}
							{/if}{effectivePerm === 'bypassPermissions' ? ' with full access' : ''}{iso === 'worktree' ? ', on a new branch so your checkout stays untouched.' : ', directly in the checkout.'}
						</span>
					{/if}
					{#if startAt}<span class="block">Starts <span class="text-foreground">{startTime(startAt, fleet.now)}</span>; until then no machine picks it up, and you can start it early or cancel it from its page.</span>{/if}
					{#if activeReviewer}<span class="block">Reviewed by <span class="text-foreground">{agentName(activeReviewer)}</span> when it finishes.</span>{/if}
					{#if iso === 'worktree' && failover}<span class="block">If that machine drops, the task moves to another one; its branch is pushed to origin as it goes.</span>{/if}
				{/if}
			</p>
			{#if suspended?.a}
				<p class="text-center text-xs text-err-ink" role="status">
					<SuspendedNotice compact agent={agent} machine={suspended.w.display_name} agent_id={suspended.a.id} name={suspended.a.name} by={suspended.a.suspension?.by} />
				</p>
			{/if}
			{#each signedOutEverywhere as s (s.agent)}
				<p class="text-center text-xs text-muted-foreground">
					{agentName(s.agent)} is signed out on every machine, so it isn't offered.
					<SignedOutNotice compact worker_id={s.machines[0].id} machine={s.machines[0].display_name} agent={s.agent} />
				</p>
			{/each}
			{#if fleet.newHere}<SafetyLine />{/if}
			{#if firstTask && committed.length}
				<div class="flex flex-col items-center gap-2">
					<div class="text-[12.5px] text-muted-foreground">
						Repos you committed to this month
						<button type="button" class="ml-1 text-muted-foreground underline-offset-2 hover:text-foreground hover:underline" onclick={() => (fleet.pickerOpen = true)}>Change</button>
					</div>
					<div class="flex flex-wrap justify-center gap-1.5" role="group" aria-label="Recent repos">
						{#each committed as r (r)}
							<button
								type="button"
								aria-pressed={repo === r}
								class="inline-flex h-7 max-w-[14rem] items-center gap-1.5 rounded-full border px-3 font-mono text-[12px] transition-colors
									{repo === r ? 'border-foreground bg-foreground text-background' : 'bg-card text-foreground hover:bg-accent'}"
								onclick={() => pickCommitted(r)}
							><span class="truncate">{repoLabel(r).split('/').pop()}</span></button>
						{/each}
					</div>
				</div>
			{/if}
			{#if stats && (memoryFull || diskFull)}
				<div class="tnum flex flex-wrap justify-center gap-1.5 text-xs text-err-ink" role="status">
					{#if memoryFull}<span class="inline-flex h-6 items-center gap-1.5 rounded-full border bg-card px-2.5"><MemoryStick class="size-3.5" />Memory nearly full: {(stats.mem_used_mb / 1024).toFixed(1)} / {Math.round(stats.mem_total_mb / 1024)} GB</span>{/if}
					{#if diskFull}<span class="inline-flex h-6 items-center gap-1.5 rounded-full border bg-card px-2.5"><HardDrive class="size-3.5" />Disk nearly full: {stats.disk_free_gb.toFixed(1)} GB free</span>{/if}
				</div>
			{/if}
		</form>

		{#if recent.length}
			<!-- On wider screens the sidebar lists these. -->
			<div class="flex flex-col md:hidden">
				<div class="flex items-baseline justify-between px-1 pb-2">
					<h2 class="text-[13px] font-medium text-muted-foreground">Recent</h2>
					<a href="#/runs" class="text-xs text-muted-foreground hover:text-foreground">Overview</a>
				</div>
				<ul class="flex flex-col">
					{#each recent as r (r.id)}
						{@const asking = !!r.pending_approvals && (r.thread_status === 'running' || r.thread_status === 'queued')}
						{@const rev = reviewState(r)}
						<li>
							<a href="#/runs/{r.id}" class="group flex items-center gap-3 rounded-lg px-2 py-2.5 text-[13px] hover:bg-accent/60">
								{#if asking}
									<span aria-hidden="true" class="inline-block size-1.5 shrink-0 rounded-full bg-queue pulse-run"></span>
								{:else}
									<StatusDot status={r.thread_status} />
								{/if}
								<span class="min-w-0 flex-1 truncate">{topic(r)}</span>
								{#if r.follow_ups}<span class="tnum hidden shrink-0 text-xs text-muted-foreground sm:inline">{r.follow_ups + 1} messages</span>{/if}
								<span class="hidden shrink-0 font-mono text-[12px] text-muted-foreground sm:inline">{repoLabel(r.repo)}</span>
								<span class="tnum min-w-16 shrink-0 text-right text-xs {asking ? 'font-medium text-queue-ink' : rev?.inReview ? 'font-medium text-run-ink' : 'text-muted-foreground'}">
									{asking ? 'Needs you' : rev?.inReview ? 'In review' : r.thread_status === 'running' ? duration(r.started_at, null, fleet.now) : rel(r.last_activity_at, fleet.now)}
								</span>
							</a>
						</li>
					{/each}
				</ul>
			</div>
		{:else}
			<div class="flex flex-col items-center gap-2.5">
				{#if repo}<div class="text-[12.5px] text-muted-foreground">Ideas for {repoLabel(repo).split('/').pop()}</div>{/if}
				<div class="flex flex-wrap justify-center gap-2">
					{#each examples as ex (ex)}
						<button
							type="button"
							class="rounded-full border px-3 py-1.5 text-[13px] text-muted-foreground hover:bg-accent hover:text-foreground {ex === POLICY_DEMO ? 'border-dashed' : ''}"
							onclick={() => { task = exampleTask(ex); box?.focus(); }}
						>{ex}</button>
					{/each}
				</div>
			</div>
		{/if}
	</section>
{/if}
