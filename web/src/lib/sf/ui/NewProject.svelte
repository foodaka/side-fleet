<script lang="ts">
	// New project: start an empty git repo, or clone one, on one of your machines, then
	// start a task in it. The machine makes it in its repos folder and reports it back.
	import * as Dialog from '#lib/components/ui/dialog';
	import * as Select from '#lib/components/ui/select';
	import { Button } from '#lib/components/ui/button';
	import { Input } from '#lib/components/ui/input';
	import { Textarea } from '#lib/components/ui/textarea';
	import FolderPlus from '@lucide/svelte/icons/folder-plus';
	import GitBranch from '@lucide/svelte/icons/git-branch';
	import LoaderCircle from '@lucide/svelte/icons/loader-circle';
	import { toast } from 'svelte-sonner';
	import { goto } from '$app/navigation';
	import { tick, untrack } from 'svelte';
	import { fleet } from '../state.svelte';
	import { projects } from '../projects.svelte';
	import { api } from '../api';
	import { agentName } from '../format';
	import { canOpenPr, localDate, NEW_PROJECT_QUESTIONS, newProjectTask, prBody, slug, treePreview } from '../agentFiles';
	import { agentFilesPr, pickAgentFor } from '../agentFiles.svelte';
	import type { Worker } from '../types';
	import Switch from './Switch.svelte';
	import AgentFilesInterview from './AgentFilesInterview.svelte';

	type Mode = 'empty' | 'clone';
	type Step = 'create' | 'interview' | 'brief';
	interface Status { status: 'pending' | 'running' | 'done' | 'failed'; repo?: string; path?: string; error?: string; warning?: string }

	const MACHINE = 'sidefleet_new_project_machine';

	let step = $state<Step>('create');
	let mode = $state<Mode>('empty');
	let name = $state('');
	let url = $state('');
	/** The name was typed, so a pasted URL no longer fills it in. */
	let nameTyped = $state(false);
	let setupAgentFiles = $state(true);
	let machineId = $state('');
	let busy = $state(false);
	let phase = $state<'' | 'waiting' | 'making'>('');
	let error = $state('');
	let created = $state<{ repo: string; project: string; slug: string; machine: Worker; org: string } | null>(null);
	let answers = $state<Record<string, string>>({});
	let firstBrief = $state('');
	/** The interview isn't done with: opening the dialog again goes back to it. */
	let unfinished = false;
	let content: HTMLElement | null = $state(null);
	let nameBox: HTMLInputElement | null = $state(null);
	let urlBox: HTMLInputElement | null = $state(null);
	let briefBox: HTMLElement | null = $state(null);

	/** The folder a name becomes: spaces to dashes, anything else git or the shell would mind dropped. */
	function folder(n: string) {
		return n.trim().replace(/\s+/g, '-').replace(/[^A-Za-z0-9._-]/g, '').replace(/^\.+/, '').slice(0, 100);
	}
	/** A clone's folder: the URL's last part without `.git`. */
	function fromUrl(u: string) {
		const last = u.trim().replace(/\/+$/, '').split(/[/:]/).pop() ?? '';
		return folder(last.replace(/\.git$/, ''));
	}

	// Your online machines; the ones whose Sidefleet can make projects come first.
	const able = $derived(fleet.myOnline.filter((w) => w.capabilities.new_repos_root));
	const tooOld = $derived(fleet.myOnline.filter((w) => !w.capabilities.new_repos_root));
	const machine = $derived(able.find((w) => w.id === machineId) ?? able[0]);
	const target = $derived(folder(name));
	const preview = $derived(treePreview(target || name || 'project'));
	const createdMachine = $derived(created ? (fleet.myOnline.find((w) => w.id === created!.machine.id) ?? created.machine) : null);
	const picked = $derived(createdMachine ? pickAgentFor(createdMachine) : null);
	const path = $derived(machine?.capabilities.new_repos_root ? `${machine.capabilities.new_repos_root.replace(/\/+$/, '')}/${target || '…'}` : '');
	const taken = $derived(!!target && !!machine?.capabilities.repos?.some((r) => r.name.toLowerCase() === target.toLowerCase()));
	const canSubmit = $derived(!!machine && !!target && !taken && (mode === 'empty' || !!url.trim()) && !busy);

	// Fresh each time it opens, on the machine used last; or back at an interview left part way.
	$effect(() => {
		if (!fleet.newProjectOpen) return;
		untrack(() => {
			if (busy || (unfinished && created?.org === fleet.orgId)) return;
			unfinished = false;
			step = 'create';
			name = '';
			url = '';
			nameTyped = false;
			setupAgentFiles = mode === 'empty';
			created = null;
			answers = {};
			firstBrief = '';
			error = '';
			try { machineId = localStorage.getItem(MACHINE) ?? ''; } catch { /* storage blocked */ }
		});
	});

	// A step's buttons go away with it; keep keyboard focus in the dialog.
	$effect(() => {
		void step;
		untrack(() => { if (content && !content.contains(document.activeElement)) content.focus(); });
	});

	/** Closed by hand: only an interview with something typed in it is worth coming back to. */
	function closed() {
		if (!busy) unfinished = step !== 'create' && [firstBrief, ...Object.values(answers)].some((a) => a.trim());
	}

	function pickMode(m: Mode) {
		if (m !== mode) setupAgentFiles = m === 'empty';
		mode = m;
		error = '';
		queueMicrotask(() => (m === 'clone' ? urlBox : nameBox)?.focus());
	}
	function pickMachine(id: string) {
		machineId = id;
		try { localStorage.setItem(MACHINE, id); } catch { /* storage blocked */ }
	}

	const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

	async function submit(e: SubmitEvent) {
		e.preventDefault();
		if (!canSubmit || !machine) return;
		const on = machine;
		busy = true;
		error = '';
		phase = 'waiting';
		try {
			const body = mode === 'clone' ? { name: target, url: url.trim() } : { name: target };
			const { id } = await api<{ id: string }>(`/v1/workers/${encodeURIComponent(on.id)}/new-repos`, { method: 'POST', body: JSON.stringify(body) });
			let s: Status = { status: 'pending' };
			// A clone can take minutes; the control plane gives up on a silent machine after 15.
			for (let i = 0; i < 1200 && (s.status === 'pending' || s.status === 'running'); i++) {
				await sleep(i < 20 ? 500 : 1500);
				s = await api<Status>(`/v1/new-repos/${id}`);
				if (s.status === 'running') phase = 'making';
			}
			if (s.status !== 'done' || !s.repo) throw new Error(s.error || 'The machine didn’t say how it went.');
			await fleet.refresh();
			// Closed while it was being made: the questions wait behind the toast, or the next New project.
			const away = setupAgentFiles && !fleet.newProjectOpen;
			toast.success(mode === 'clone' ? `Cloned ${target} on ${on.display_name}` : `Created ${target} on ${on.display_name}`, {
				description: s.path,
				...(away ? { action: { label: 'Set up agent files', onClick: () => (fleet.newProjectOpen = true) }, duration: 15_000 } : {})
			});
			if (s.warning) toast.warning(s.warning);
			if (!setupAgentFiles) {
				fleet.newProjectOpen = false;
				projects.composeIn = s.repo;
				await goto('#/');
				return;
			}
			created = { repo: s.repo, project: name.trim() || target, slug: slug(target), machine: on, org: fleet.orgId };
			answers = {};
			firstBrief = '';
			unfinished = true;
			step = 'interview';
		} catch (err) {
			error = (err as Error).message;
			if (!fleet.newProjectOpen) toast.error(`Could not ${mode === 'clone' ? 'clone' : 'create'} ${target}`, { description: error });
		} finally {
			busy = false;
			phase = '';
		}
	}

	async function skipSetup() {
		if (!created || busy) return;
		unfinished = false;
		fleet.newProjectOpen = false;
		projects.composeIn = created.repo;
		await goto('#/');
	}

	function toBrief() {
		error = '';
		step = 'brief';
		void tick().then(() => briefBox?.focus());
	}

	async function startSetup(e: SubmitEvent) {
		e.preventDefault();
		if (!created || !picked || busy) return;
		busy = true;
		error = '';
		try {
			const date = localDate();
			const brief = firstBrief.trim();
			const setupPrompt = newProjectTask(answers, {
				project: created.project,
				slug: created.slug,
				date,
				firstBrief: brief || undefined
			});
			const setupRun = await api<{ id: string }>('/v1/runs', {
				method: 'POST',
				body: JSON.stringify({
					task: setupPrompt,
					agent: picked.agent,
					model: picked.model,
					repo: created.repo,
					permission_mode: 'acceptEdits',
					isolation: 'worktree',
					worker_id: created.machine.id
				})
			});
			agentFilesPr.watch(
				setupRun.id,
				setupRun.id,
				created.repo,
				prBody({ project: created.project, kind: 'new' })
			);
			let openRunId = setupRun.id;
			if (brief) {
				try {
					const briefRun = await api<{ id: string }>('/v1/runs', {
						method: 'POST',
						body: JSON.stringify({
							task: brief,
							agent: picked.agent,
							model: picked.model,
							repo: created.repo,
							permission_mode: 'acceptEdits',
							isolation: 'worktree',
							worker_id: created.machine.id
						})
					});
					openRunId = briefRun.id;
				} catch (err) {
					toast.error('Agent files setup started, but the first task could not start', {
						description: (err as Error).message
					});
				}
			}
			unfinished = false;
			void fleet.refresh();
			fleet.newProjectOpen = false;
			await goto('#/runs/' + openRunId);
		} catch (err) {
			error = (err as Error).message;
		} finally {
			busy = false;
		}
	}
</script>

<Dialog.Root bind:open={fleet.newProjectOpen} onOpenChange={(v) => { if (!v) closed(); }}>
	<Dialog.Content
		bind:ref={content}
		tabindex={-1}
		class={step === 'interview' ? 'flex max-h-[85dvh] flex-col sm:max-w-[36rem]' : 'max-h-[95dvh] overflow-y-auto sm:max-w-[30rem]'}
		showCloseButton={!busy || step === 'create'}
		interactOutsideBehavior={busy ? 'ignore' : 'close'}
		escapeKeydownBehavior={busy ? 'ignore' : 'close'}
		onOpenAutoFocus={(e) => { if (step === 'create') { e.preventDefault(); (mode === 'clone' ? urlBox : nameBox)?.focus(); } }}
	>
		{#if step === 'interview' && created}
			<Dialog.Header>
				<Dialog.Title>Set up agent files for {created.project}</Dialog.Title>
				<Dialog.Description>Every question is optional. Skip any you’d rather leave blank; nothing is invented.</Dialog.Description>
			</Dialog.Header>
			<!-- Room for the boxes' focus rings, which the scroller would cut off. -->
			<div class="-m-1 min-h-0 flex-1 overflow-y-auto p-1 [scrollbar-width:thin]">
				<AgentFilesInterview questions={NEW_PROJECT_QUESTIONS} bind:answers disabled={busy} />
			</div>
			<div class="flex items-center justify-between gap-3 pt-1">
				<button type="button" class="text-left text-xs text-muted-foreground underline-offset-2 hover:text-foreground hover:underline" disabled={busy} onclick={skipSetup}>
					Skip setup
				</button>
				<Button type="button" class="h-9 rounded-full px-4" disabled={busy} onclick={toBrief}>
					Continue
				</Button>
			</div>
		{:else if step === 'brief' && created}
			<Dialog.Header>
				<Dialog.Title>What’s one task you’d hand an agent today?</Dialog.Title>
				<Dialog.Description>
					Leave it blank to just set up the files. An answer is saved to <span class="font-mono text-[12px] text-foreground">briefs/</span> and starts right away.
				</Dialog.Description>
			</Dialog.Header>
			<form onsubmit={startSetup} class="flex flex-col gap-4">
				<label for="new-project-first-brief" class="sr-only">First brief</label>
				<Textarea
					id="new-project-first-brief"
					bind:ref={briefBox}
					bind:value={firstBrief}
					rows={4}
					placeholder="For example: set up the project structure, add a health check endpoint, or write a test for the main flow."
					class="min-h-24 text-[13.5px]"
					disabled={busy}
				/>
				<p class="text-xs leading-relaxed text-muted-foreground" aria-live="polite">
					{#if error}
						<span class="text-err-ink">{error}</span>
					{:else if !picked}
						<span class="text-err-ink">No signed-in agent is available on {created.machine.display_name}.</span> Sign one in from Machines, or go back and skip setup.
					{:else if firstBrief.trim()}
						Runs the setup and this task with {agentName(picked.agent)} on <span class="text-foreground">{created.machine.display_name}</span>, then opens your task.{canOpenPr(created.repo) ? ' A pull request opens once setup finishes.' : ''}
					{:else}
						Runs setup with {agentName(picked.agent)} on <span class="text-foreground">{created.machine.display_name}</span> on its own branch.{canOpenPr(created.repo) ? ' A pull request opens once it finishes.' : ''}
					{/if}
				</p>
				<div class="flex items-center justify-between gap-3">
					<Button type="button" variant="ghost" class="h-9 rounded-full" disabled={busy} onclick={() => { error = ''; step = 'interview'; }}>Back</Button>
					<Button type="submit" class="h-9 rounded-full px-4" disabled={busy || !picked}>
						{#if busy}<LoaderCircle class="size-4 animate-spin" />{/if}
						{busy ? 'Starting…' : firstBrief.trim() ? 'Set up and start task' : 'Set up agent files'}
					</Button>
				</div>
			</form>
		{:else}
		<Dialog.Header>
			<Dialog.Title>New project</Dialog.Title>
			<Dialog.Description>Start a git repo or clone one on your machine, then start a task in it.</Dialog.Description>
		</Dialog.Header>

		{#if !fleet.myOnline.length}
			<p class="rounded-lg border border-dashed p-4 text-sm text-muted-foreground">
				None of your machines is online. Start Sidefleet on one, or <button type="button" class="text-foreground underline underline-offset-2" onclick={() => { fleet.newProjectOpen = false; fleet.addMachineOpen = true; }}>add a machine</button>.
			</p>
		{:else if !able.length}
			<p class="rounded-lg border border-dashed p-4 text-sm text-muted-foreground">
				{tooOld.length === 1 ? tooOld[0].display_name + '’s' : 'Your machines’'} Sidefleet is too old to make projects from here. Update it from the <a href="#/machines" class="text-foreground underline underline-offset-2" onclick={() => (fleet.newProjectOpen = false)}>Machines</a> page.
			</p>
		{:else}
			<form onsubmit={submit} class="flex flex-col gap-4">
				<div class="flex rounded-lg bg-muted p-0.5" role="radiogroup" aria-label="Start from">
					{#each [{ id: 'empty', label: 'Empty repo', icon: FolderPlus }, { id: 'clone', label: 'Clone from URL', icon: GitBranch }] as const as o (o.id)}
						<button
							type="button"
							role="radio"
							aria-checked={mode === o.id}
							disabled={busy}
							class="flex h-8 flex-1 items-center justify-center gap-1.5 rounded-md text-[13px] transition-colors {mode === o.id ? 'bg-card font-medium text-foreground shadow-sm' : 'text-muted-foreground hover:text-foreground'}"
							onclick={() => pickMode(o.id)}
						><o.icon class="size-3.5" />{o.label}</button>
					{/each}
				</div>

				{#if mode === 'clone'}
					<label class="flex flex-col gap-1.5 text-[13px] font-medium">
						Git URL
						<Input
							bind:ref={urlBox}
							bind:value={url}
							oninput={() => { if (!nameTyped) name = fromUrl(url); }}
							placeholder="git@github.com:you/app.git"
							class="h-9 font-mono text-[12.5px]"
							autocomplete="off"
							spellcheck="false"
							disabled={busy}
						/>
					</label>
				{/if}
				<label class="flex flex-col gap-1.5 text-[13px] font-medium">
					{mode === 'clone' ? 'Folder' : 'Name'}
					<Input
						bind:ref={nameBox}
						bind:value={name}
						oninput={() => (nameTyped = !!name)}
						placeholder="my-app"
						maxlength={100}
						class="h-9"
						autocomplete="off"
						spellcheck="false"
						disabled={busy}
					/>
				</label>

				<div class="flex flex-col gap-2 rounded-lg border bg-muted/30 px-3 py-2.5">
					<div class="flex items-center justify-between gap-3">
						<span id="new-project-agent-files-label" class="text-[13px] font-medium">Set up agent files for this repo</span>
						<Switch
							checked={setupAgentFiles}
							onchange={(v) => { if (!busy) setupAgentFiles = v; }}
							aria-labelledby="new-project-agent-files-label"
						/>
					</div>
					{#if mode === 'clone'}
						<p class="text-xs leading-relaxed text-muted-foreground">If the repo already has CLAUDE.md or AGENTS.md, they’re left alone.</p>
					{/if}
					{#if setupAgentFiles}
						<div class="flex flex-wrap gap-1 pt-0.5 font-mono text-[11px] text-muted-foreground">
							{#each preview as item (item)}
								<span class="rounded bg-card px-1.5 py-0.5 ring-1 ring-border">{item}</span>
							{/each}
						</div>
					{/if}
				</div>

				{#if able.length > 1}
					<div class="flex items-center justify-between gap-3 text-[13px]">
						<span class="font-medium">Machine</span>
						<Select.Root type="single" value={machine?.id ?? ''} onValueChange={pickMachine} disabled={busy}>
							<Select.Trigger size="sm" class="h-8 min-w-[10rem] rounded-full" aria-label="Machine">{machine?.display_name}</Select.Trigger>
							<Select.Content>
								{#each able as w (w.id)}<Select.Item value={w.id} label={w.display_name}>{w.display_name}</Select.Item>{/each}
							</Select.Content>
						</Select.Root>
					</div>
				{/if}

				<p class="-mt-1 min-h-10 text-xs leading-relaxed text-muted-foreground" aria-live="polite">
					{#if error}
						<span class="text-err-ink">{error}</span>
					{:else if taken}
						<span class="text-err-ink">{machine?.display_name} already has a {target} folder.</span> Pick another name, or <button type="button" class="text-foreground underline underline-offset-2" onclick={() => { fleet.newProjectOpen = false; fleet.pickerOpen = true; }}>choose it from your repos</button>.
					{:else if phase === 'waiting'}
						Waiting for {machine?.display_name} to pick this up…
					{:else if phase === 'making'}
						{mode === 'clone' ? 'Cloning' : 'Creating'} <span class="font-mono text-foreground">{path}</span>…
					{:else}
						{mode === 'clone' ? 'Clones into' : 'Creates'} <span class="font-mono text-foreground">{path}</span>{able.length === 1 ? ` on ${machine?.display_name}` : ''}{mode === 'empty' ? ', with a README and a first commit.' : '.'}
						{#if target && target !== name.trim() && name.trim()}<br />Spaces become dashes and other symbols are left out.{/if}
					{/if}
				</p>

				<div class="flex items-center justify-between gap-3">
					<button type="button" class="text-left text-xs text-muted-foreground underline-offset-2 hover:text-foreground hover:underline" disabled={busy} onclick={() => { fleet.newProjectOpen = false; fleet.pickerOpen = true; }}>
						Pick an existing repo
					</button>
					<Button type="submit" class="h-9 rounded-full px-4" disabled={!canSubmit}>
						{#if busy}<LoaderCircle class="size-4 animate-spin" />{/if}
						{busy ? (mode === 'clone' ? 'Cloning…' : 'Creating…') : mode === 'clone' ? 'Clone project' : 'Create project'}
					</Button>
				</div>
			</form>
		{/if}
		{/if}
	</Dialog.Content>
</Dialog.Root>
