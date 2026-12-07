<script lang="ts">
	// Add agent files to an existing repo: read-only scan, short gaps interview,
	// then a follow-up in the same thread that writes the files and opens a pull request.
	import * as Dialog from '#lib/components/ui/dialog';
	import * as Select from '#lib/components/ui/select';
	import { Button } from '#lib/components/ui/button';
	import LoaderCircle from '@lucide/svelte/icons/loader-circle';
	import { toast } from 'svelte-sonner';
	import { goto } from '$app/navigation';
	import { untrack } from 'svelte';
	import { api, ApiError } from '../api';
	import { followRun } from '../sse';
	import { fleet } from '../state.svelte';
	import { projectName } from '../projects.svelte';
	import { agentName, repoKey, repoLabel } from '../format';
	import {
		canOpenPr,
		localDate,
		parseSurvey,
		prBody,
		slug,
		surveyTask,
		writeTask,
		type SurveyResult
	} from '../agentFiles';
	import { agentFilesPr, pickAgentFor, surveys } from '../agentFiles.svelte';
	import type { Run } from '../types';
	import AgentFilesInterview from './AgentFilesInterview.svelte';

	type Step = 'intro' | 'reading' | 'gaps';

	/** The repo all this is about. It outlives the dialog, so closing it loses nothing. */
	let repo = $state('');
	let step = $state<Step>('intro');
	let machineId = $state('');
	let runMachine = $state('');
	let surveyRunId = $state('');
	let activity = $state('');
	let survey = $state<SurveyResult | null>(null);
	let answers = $state<Record<string, string>>({});
	let busy = $state(false);
	let error = $state('');

	let content: HTMLElement | null = $state(null);

	let abort: AbortController | null = null;

	const open = $derived(!!fleet.agentFilesRepo);
	const title = $derived(repo ? projectName(repo) : '');
	const machines = $derived(
		repo
			? fleet.myOnline.filter((w) => (w.capabilities.repos ?? []).some((r) => repoKey(r) === repo))
			: []
	);
	const machine = $derived(
		machines.find((w) => w.id === machineId) ??
			machines.find((w) => !!pickAgentFor(w)) ??
			machines[0] ??
			null
	);
	const picked = $derived(machine ? pickAgentFor(machine) : null);

	// Opened: carry on where this repo was left (even by an earlier page load), else start fresh.
	$effect.pre(() => {
		const r = fleet.agentFilesRepo;
		if (r) untrack(() => {
			if (r === repo && step !== 'intro') return;
			reset();
			repo = r;
			const s = surveys.find(r);
			if (s) void watchSurvey(s.runId, s.machine, true);
		});
	});

	// It all belongs to one org: let go of it on switching (and when the page goes).
	$effect(() => {
		void fleet.orgId;
		return reset;
	});

	// A step's buttons go away with it; keep keyboard focus in the dialog.
	$effect(() => {
		void step;
		untrack(() => { if (content && !content.contains(document.activeElement)) content.focus(); });
	});

	function reset() {
		abort?.abort();
		abort = null;
		repo = '';
		step = 'intro';
		machineId = '';
		runMachine = '';
		surveyRunId = '';
		activity = '';
		survey = null;
		answers = {};
		error = '';
	}

	function close() {
		fleet.agentFilesRepo = null;
	}

	/** Back to the start, with a new survey. */
	function again() {
		const r = repo;
		surveys.drop(r);
		reset();
		repo = r;
	}

	async function startSurvey() {
		if (!repo || !machine || !picked || busy) return;
		const target = repo;
		const on = machine;
		busy = true;
		error = '';
		try {
			const r = await api<{ id: string }>('/v1/runs', {
				method: 'POST',
				body: JSON.stringify({
					task: surveyTask(projectName(target)),
					agent: picked.agent,
					model: picked.model,
					repo: target,
					permission_mode: 'plan',
					isolation: 'worktree',
					worker_id: on.id
				})
			});
			void fleet.refresh();
			// Gone if they switched org meanwhile; the task itself carries on.
			if (repo !== target) return;
			surveys.keep(target, r.id, on.display_name);
			void watchSurvey(r.id, on.display_name);
		} catch (err) {
			error = (err as Error).message;
		} finally {
			busy = false;
		}
	}

	async function watchSurvey(runId: string, machineName: string, kept = false) {
		abort?.abort();
		const ac = new AbortController();
		abort = ac;
		const target = repo;
		const name = projectName(target);
		surveyRunId = runId;
		runMachine = machineName;
		activity = `Waiting for ${machineName}…`;
		error = '';
		step = 'reading';

		const texts: string[] = [];
		let resultText = '';
		let status = '';
		let failReason = '';

		// One kept from earlier may be deleted by now, and the event stream would retry it forever.
		if (kept) {
			const gone = await api<Run>(`/v1/runs/${runId}`).then(() => false, (e) => e instanceof ApiError && e.status === 404);
			if (ac.signal.aborted) return;
			if (gone) return again();
		}

		await followRun(
			runId,
			(ev) => {
				const p = ev.payload ?? {};
				switch (ev.kind) {
					case 'status':
						if (typeof p.status === 'string') status = p.status;
						if (p.status === 'queued') activity = `Waiting for ${machineName}…`;
						else if (p.status === 'running') activity = `Reading ${name} on ${machineName}…`;
						break;
					case 'activity':
						if (typeof p.text === 'string' && p.text) activity = p.text;
						break;
					case 'tool_use':
						if (typeof p.summary === 'string' && p.summary) activity = p.summary;
						else activity = `Reading ${name}…`;
						break;
					case 'assistant_text':
						if (typeof p.text === 'string' && p.text) texts.push(p.text);
						break;
					case 'result':
						if (typeof p.result === 'string' && p.result) resultText = p.result;
						break;
					case 'error':
						if (typeof p.message === 'string' && p.message) failReason = p.message;
						break;
				}
			},
			ac.signal
		);

		if (ac.signal.aborted) return;

		const finalRun = await api<Run>(`/v1/runs/${runId}`).catch(() => null);
		if (ac.signal.aborted) return;

		const finalStatus = finalRun?.status ?? status;
		if (finalStatus === 'failed' || finalStatus === 'stopped') {
			surveys.drop(target);
			error = finalStatus === 'stopped' ? 'The task was stopped.' : failReason || 'The task failed.';
			return;
		}

		const parts = [...texts];
		const tail =
			resultText || (typeof finalRun?.result?.result === 'string' ? finalRun.result.result : '');
		if (tail && tail !== parts.at(-1)) parts.push(tail);

		survey = parseSurvey(parts.join('\n\n'));
		answers = {};
		step = 'gaps';
		if (!fleet.agentFilesRepo) {
			toast.success(`Finished reading ${name}`, {
				description: 'Answer a few questions and the agent files get written.',
				action: { label: 'Answer', onClick: () => (fleet.agentFilesRepo = target) },
				duration: 15_000
			});
		}
	}

	async function writeFiles(e: SubmitEvent) {
		e.preventDefault();
		if (!repo || !surveyRunId || !survey || busy) return;
		const target = repo;
		const rootId = surveyRunId;
		const { questions, conflicts } = survey;
		busy = true;
		error = '';
		try {
			const proj = projectName(target);
			const task = writeTask(answers, {
				project: proj,
				slug: slug(proj),
				date: localDate(),
				questions,
				conflicts
			});
			const res = await api<{ id: string }>(`/v1/runs/${rootId}/messages`, {
				method: 'POST',
				body: JSON.stringify({
					task,
					permission_mode: 'acceptEdits'
				})
			});
			agentFilesPr.watch(res.id, rootId, target, prBody({ project: proj, kind: 'existing', conflicts }));
			surveys.drop(target);
			void fleet.refresh();
			close();
			reset();
			await goto('#/runs/' + rootId);
		} catch (err) {
			error = (err as Error).message;
		} finally {
			busy = false;
		}
	}
</script>

<Dialog.Root {open} onOpenChange={(v) => { if (!v) close(); }}>
	<Dialog.Content
		bind:ref={content}
		tabindex={-1}
		class={step === 'gaps' ? 'flex max-h-[85dvh] flex-col sm:max-w-[36rem]' : 'sm:max-w-[30rem]'}
		showCloseButton={!busy}
		interactOutsideBehavior={busy ? 'ignore' : 'close'}
		escapeKeydownBehavior={busy ? 'ignore' : 'close'}
	>
		{#if repo}
			{#if step === 'intro'}
				<Dialog.Header>
					<Dialog.Title>Add agent files to {title}</Dialog.Title>
					<Dialog.Description>
						An agent reads <span class="font-mono text-[12px] text-foreground">{repoLabel(repo)}</span> first in read-only mode, asks only what it couldn’t find, then writes the files on a new branch.
					</Dialog.Description>
				</Dialog.Header>

				<div class="flex flex-col gap-3 text-[13px]">
					<div class="rounded-lg border bg-muted/40 px-3.5 py-2.5 text-xs leading-relaxed text-muted-foreground">
						<p class="font-medium text-foreground">Nothing is overwritten.</p>
						<p class="mt-0.5">
							Existing files stay as they are. If <code class="font-mono text-foreground">CLAUDE.md</code> exists and doesn’t mention <code class="font-mono text-foreground">AGENTS.md</code>, only <code class="font-mono text-foreground">@AGENTS.md</code> is appended.
						</p>
					</div>

					{#if !machines.length}
						<p class="rounded-lg border border-dashed px-3.5 py-3 text-xs text-muted-foreground">
							None of your online machines has this repo right now.
						</p>
					{:else}
						{#if machines.length > 1}
							<div class="flex items-center justify-between gap-3">
								<span class="font-medium">Machine</span>
								<Select.Root type="single" value={machine?.id ?? ''} onValueChange={(v) => (machineId = v)} disabled={busy}>
									<Select.Trigger size="sm" class="h-8 min-w-[10rem] rounded-full" aria-label="Machine">{machine?.display_name}</Select.Trigger>
									<Select.Content>
										{#each machines as w (w.id)}<Select.Item value={w.id} label={w.display_name}>{w.display_name}</Select.Item>{/each}
									</Select.Content>
								</Select.Root>
							</div>
						{/if}

						{#if picked && machine}
							<p class="text-xs leading-relaxed text-muted-foreground">
								Runs with {agentName(picked.agent)} on <span class="text-foreground">{machine.display_name}</span>.{canOpenPr(repo) ? ' Opens a pull request once the files are written.' : ' Changes stay on the task’s own branch.'}
							</p>
						{:else if machine}
							<p class="text-xs text-err-ink">
								No signed-in agent is available on {machine.display_name}. Sign one in from Machines, or pick another machine.
							</p>
						{/if}
					{/if}

					{#if error}
						<p class="rounded-lg bg-err-soft px-3 py-2 text-xs text-err-ink" role="alert">{error}</p>
					{/if}
				</div>

				<Dialog.Footer>
					<Button type="button" variant="ghost" class="h-9 rounded-full" disabled={busy} onclick={close}>Cancel</Button>
					<Button type="button" class="h-9 rounded-full px-4" disabled={busy || !machine || !picked} onclick={startSurvey}>
						{#if busy}<LoaderCircle class="size-4 animate-spin" />{/if}
						{busy ? 'Starting…' : 'Start'}
					</Button>
				</Dialog.Footer>
			{:else if step === 'reading'}
				<Dialog.Header>
					<Dialog.Title>Reading {title}</Dialog.Title>
					<Dialog.Description>
						Reading the README, docs, build files and recent commits on {runMachine}. Nothing is edited in this step.
					</Dialog.Description>
				</Dialog.Header>

				<div class="flex flex-col gap-3 text-[13px]">
					{#if error}
						<p class="rounded-lg bg-err-soft px-3 py-2 text-xs text-err-ink" role="alert">{error}</p>
					{:else}
						<div class="flex items-center gap-2.5 rounded-lg border bg-muted/30 px-3.5 py-3 text-xs text-muted-foreground">
							<LoaderCircle class="size-4 shrink-0 animate-spin text-foreground" />
							<span class="min-w-0 flex-1 truncate">{activity || `Reading ${title}…`}</span>
						</div>
					{/if}

					<p class="text-xs leading-relaxed text-muted-foreground">
						{#if error}
							<a href="#/runs/{surveyRunId}" class="text-foreground underline underline-offset-2" onclick={close}>Open the task</a> to see what happened.
						{:else}
							You can close this or <a href="#/runs/{surveyRunId}" class="text-foreground underline underline-offset-2" onclick={close}>watch the task</a>. To answer its questions later, choose “Add agent files…” again.
						{/if}
					</p>
				</div>

				<Dialog.Footer>
					{#if error}
						<Button type="button" variant="outline" class="h-9 rounded-full" onclick={again}>Try again</Button>
					{/if}
					<Button type="button" variant="ghost" class="h-9 rounded-full" onclick={close}>Close</Button>
				</Dialog.Footer>
			{:else if step === 'gaps' && survey}
				<Dialog.Header>
					<Dialog.Title>Fill in the gaps for {title}</Dialog.Title>
					<Dialog.Description>
						Answer what applies and skip the rest. Every drafted line cites its source.
					</Dialog.Description>
				</Dialog.Header>

				<form onsubmit={writeFiles} class="flex min-h-0 flex-1 flex-col gap-4">
					<!-- Room for the boxes' focus rings, which the scroller would cut off. -->
					<div class="-m-1 flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto p-1 [scrollbar-width:thin]">
						{#if survey.summary}
							<p class="text-[13px] leading-relaxed text-foreground">{survey.summary}</p>
						{:else if survey.fallback}
							<p class="rounded-lg border bg-muted/40 px-3 py-2 text-xs leading-relaxed text-muted-foreground">
								The agent’s notes didn’t come back in a form Sidefleet can show, so here are four general questions. It still has what it read.
							</p>
						{/if}

						{#if survey.found.length}
							<div class="flex flex-col gap-1.5">
								<h3 class="text-xs font-medium text-muted-foreground">What it found</h3>
								<ul class="flex flex-col gap-1 pl-4 text-xs leading-relaxed text-foreground list-disc">
									{#each survey.found as item, i (i)}
										<li>{item}</li>
									{/each}
								</ul>
							</div>
						{/if}

						{#if survey.conflicts.length}
							<div class="rounded-lg border bg-muted/50 px-3.5 py-2.5 text-xs">
								<h3 class="font-medium text-foreground">Conflicts found</h3>
								<ul class="mt-1 flex flex-col gap-1 pl-4 leading-relaxed text-muted-foreground list-disc">
									{#each survey.conflicts as item, i (i)}
										<li>{item}</li>
									{/each}
								</ul>
								<p class="mt-1.5 text-[11.5px] text-muted-foreground">
									These stay listed under <code class="font-mono text-foreground">## Conflicts</code> in <code class="font-mono text-foreground">brain/decisions.md</code> for you to settle.
								</p>
							</div>
						{/if}

						<AgentFilesInterview questions={survey.questions} bind:answers disabled={busy} />
					</div>

					{#if error}
						<p class="rounded-lg bg-err-soft px-3 py-2 text-xs text-err-ink" role="alert">{error}</p>
					{/if}

					<Dialog.Footer>
						<Button type="button" variant="ghost" class="h-9 rounded-full" disabled={busy} onclick={again}>Start over</Button>
						<Button type="submit" class="h-9 rounded-full px-4" disabled={busy}>
							{#if busy}<LoaderCircle class="size-4 animate-spin" />{/if}
							{busy ? 'Sending…' : 'Write agent files'}
						</Button>
					</Dialog.Footer>
				</form>
			{/if}
		{/if}
	</Dialog.Content>
</Dialog.Root>
