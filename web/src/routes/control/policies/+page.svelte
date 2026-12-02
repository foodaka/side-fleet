<script lang="ts">
	// What agents may do: policies checked at the tool-call boundary, lowest priority number first.
	import { onMount, untrack } from 'svelte';
	import { toast } from 'svelte-sonner';
	import { Button } from '#lib/components/ui/button';
	import { Input } from '#lib/components/ui/input';
	import { Textarea } from '#lib/components/ui/textarea';
	import * as Select from '#lib/components/ui/select';
	import Lock from '@lucide/svelte/icons/lock';
	import Plus from '@lucide/svelte/icons/plus';
	import Trash2 from '@lucide/svelte/icons/trash-2';
	import { fleet } from '#lib/sf/state.svelte';
	import { repoLabel } from '#lib/sf/format';
	import { policyExamples } from '#lib/sf/policyExamples';
	import {
		createPolicy,
		deletePolicy,
		evaluate,
		listAgents,
		listPolicies,
		updatePolicy,
		writeError,
		DECISION,
		SCOPE,
		type Agent,
		type Decision,
		type Evaluation,
		type Policy,
		type PolicyInput,
		type PolicyScope
	} from '#lib/sf/control';
	import Chip from '#lib/sf/ui/control/Chip.svelte';
	import PageHead from '#lib/sf/ui/control/PageHead.svelte';
	import Switch from '#lib/sf/ui/Switch.svelte';
	import PlanLine from '#lib/sf/ui/control/PlanLine.svelte';
	import { control } from '#lib/sf/control.svelte';
	import { leavingForGood, ENFORCEMENT_ON_TEAM, MODES, type Mode } from '#lib/sf/control';

	let policies = $state<Policy[] | null>(null);
	let agents = $state<Agent[]>([]);
	let error = $state('');
	/** The policy in the editor; '' is a new one. */
	let selected = $state<string | null>(null);
	/** A phone: the editor opens under the tapped row instead of after the whole list. */
	let narrow = $state(typeof matchMedia !== 'undefined' && matchMedia('(max-width: 767px)').matches);
	let editorEl = $state<HTMLFormElement | null>(null);
	$effect(() => {
		const m = matchMedia('(max-width: 767px)');
		const f = () => (narrow = m.matches);
		f();
		m.addEventListener('change', f);
		return () => m.removeEventListener('change', f);
	});
	// Bring the editor into view where it opened.
	$effect(() => {
		const el = editorEl;
		if (el && narrow && selected !== null) untrack(() => requestAnimationFrame(() => el.scrollIntoView({ behavior: 'smooth', block: 'nearest' })));
	});
	let draft = $state<PolicyInput & { tools_text: string; guidance: string }>(blank());
	let saving = $state(false);

	function blank(): PolicyInput & { tools_text: string; guidance: string } {
		return { name: '', description: '', scope: 'org', applies_to: '', tools: [], tools_text: '', category: '', decision: 'require_approval', priority: 50, active: true, guidance: '' };
	}
	function pick(p: Policy) {
		selected = p.id;
		draft = { name: p.name, description: p.description, scope: p.scope, applies_to: p.applies_to, tools: p.tools, tools_text: p.tools.join('\n'), category: p.category, decision: p.decision, priority: p.priority, active: p.active, guidance: p.guidance ?? '' };
	}

	// ---- the org's enforcement mode ----
	const MODE_ORDER: Mode[] = ['off', 'watch', 'balanced', 'strict'];
	let switching = $state<Mode | null>(null);
	async function changeMode(m: Mode) {
		if (m === control.mode || switching || control.locked.includes(m)) return;
		if (leavingForGood(control.entitlements, control.mode, m) && !confirm(`Switch to ${MODES[m].title}? This org's plan doesn't include Balanced or Strict, so you won't be able to switch back.`)) return;
		switching = m;
		try {
			const r = await control.set(m);
			const kept = r.skipped ?? [];
			toast.success(m === 'off' ? 'Control plane off: commands are no longer checked.' : `${MODES[m].title} is on from the next task.`, {
				description: kept.length ? `Left as you edited them: ${kept.map((k) => k.name).join(', ')}.` : undefined
			});
			await load();
		} catch (e) {
			toast.error('Could not change the mode', { description: writeError(e) });
		}
		switching = null;
	}
	function startNew() {
		selected = '';
		draft = blank();
	}

	async function load() {
		try {
			const ps = await listPolicies();
			policies = [...ps].sort((a, b) => a.priority - b.priority);
			error = '';
			// Beside the list there's room to show one at once; on a phone it waits for a tap.
			if (selected === null && !narrow) {
				const first = policies.find((p) => p.decision === 'require_approval') ?? policies[0];
				if (first) pick(first);
			}
		} catch (e) {
			error = (e as Error).message;
		}
	}
	onMount(() => {
		void load();
		void listAgents().then((a) => {
			agents = a;
			if (!tryAgent && a.length) tryAgent = a[0].id;
		}).catch(() => {});
	});

	const current = $derived(policies?.find((p) => p.id === selected) ?? null);
	const canWrite = $derived(fleet.isOwner);
	/** Adding a policy of its own isn't on the org's plan (editing the ones it has is). */
	const newLocked = $derived(!control.entitlements.custom_policies);
	const NEW_ON_TEAM = 'Adding your own policies is part of the Team plan.';
	const appliesLabel = (p: Pick<Policy, 'scope' | 'applies_to'>) =>
		p.scope === 'org' ? 'All agents'
		: p.scope === 'team' ? p.applies_to || 'No team chosen'
		: p.scope === 'repo' ? `Tasks in ${repoLabel(p.applies_to) || 'one repo'}`
		: (agents.find((a) => a.id === p.applies_to)?.name ?? 'One agent');
	const repoKeys = $derived([...new Set(fleet.workers.flatMap((w) => (w.capabilities.repos ?? []).map((r) => r.id || r.name)))].sort());

	async function toggle(p: Policy, on: boolean) {
		try {
			await updatePolicy(p.id, { active: on });
			toast.success(`${p.name} is ${on ? 'on' : 'off'}. Recorded in the audit log.`);
			await load();
			if (selected === p.id) draft.active = on;
		} catch (e) {
			toast.error('Could not change the policy', { description: writeError(e) });
		}
	}

	async function save(e: SubmitEvent) {
		e.preventDefault();
		const tools = draft.tools_text.split('\n').map((t) => t.trim()).filter(Boolean);
		if (!tools.length) {
			toast.error('Add at least one tool or action', { description: 'One per line, such as shell.exec: psql or git.push: main.' });
			return;
		}
		const body: PolicyInput = {
			name: draft.name.trim(),
			description: draft.description.trim(),
			scope: draft.scope,
			applies_to: draft.scope === 'org' ? '' : draft.applies_to.trim(),
			tools,
			category: draft.category.trim(),
			decision: draft.decision,
			priority: Math.max(1, Math.round(Number(draft.priority) || 1)),
			active: draft.active,
			guidance: draft.guidance.trim()
		};
		saving = true;
		try {
			const p = selected ? await updatePolicy(selected, body) : await createPolicy(body);
			toast.success(`Saved ${p.name}. Agents pick it up on their next tool call.`);
			selected = p.id;
			await load();
			pick(p);
		} catch (err) {
			toast.error('Could not save the policy', { description: writeError(err) });
		}
		saving = false;
	}

	async function remove() {
		if (!current || !confirm(`Delete ${current.name}? Agents fall back to the next matching policy.`)) return;
		try {
			await deletePolicy(current.id);
			toast.success(`Deleted ${current.name}. Recorded in the audit log.`);
			selected = null;
			await load();
		} catch (e) {
			toast.error('Could not delete the policy', { description: writeError(e) });
		}
	}

	// ---- try an action ----
	/** Example text for the empty fields, about the kind of rule being edited. */
	const examples = $derived(policyExamples(draft.decision));
	let tryAgent = $state('');
	let tryRepo = $state('');
	/** Repos a task could run in: the machines', and those repo rules name. */
	const tryRepos = $derived(
		[...new Set([...fleet.allRepos.keys(), ...(policies ?? []).filter((p) => p.scope === 'repo' && p.applies_to).map((p) => p.applies_to)])].sort()
	);
	let tryTool = $state('shell.exec');
	let tryAction = $state('psql "$PROD_DB" -c "SELECT count(*) FROM invoices"');
	let result = $state<Evaluation | null>(null);
	let trying = $state(false);
	async function tryIt(e: SubmitEvent) {
		e.preventDefault();
		trying = true;
		try {
			result = await evaluate({ agent_id: tryAgent || undefined, tool: tryTool.trim(), action: tryAction, repo: tryRepo || undefined });
		} catch (err) {
			toast.error('Could not evaluate', { description: (err as Error).message });
		}
		trying = false;
	}

	const DECISIONS: { id: Decision; label: string; on: string }[] = [
		{ id: 'allow', label: 'Allow', on: 'bg-ok-soft text-ok-ink font-semibold' },
		{ id: 'require_approval', label: 'Require approval', on: 'bg-queue-soft text-queue-ink font-semibold' },
		{ id: 'deny', label: 'Deny', on: 'bg-err-soft text-err-ink font-semibold' }
	];
	const teams = $derived([...new Set(agents.map((a) => a.team).filter(Boolean))].sort());
	const cols = 'grid grid-cols-[minmax(170px,2fr)_minmax(96px,.9fr)_minmax(128px,1fr)_48px_44px] items-center gap-3 min-w-[560px]';
</script>

{#snippet editor()}
			<form bind:this={editorEl} onsubmit={save} class="flex min-w-0 flex-[1_1_320px] flex-col gap-3.5 rounded-xl border bg-card px-5 py-4.5 {narrow ? 'my-2 scroll-mt-4' : ''}">
				<div class="flex items-center justify-between gap-2">
					<h2 class="text-[14px] font-semibold">{selected ? 'Edit policy' : 'New policy'}{#if current?.edited}<span class="ml-2 text-[11.5px] font-normal text-muted-foreground">Edited by hand, so modes leave it alone</span>{/if}</h2>
					<Chip tone={draft.active ? 'ok' : 'off'} dot={false}>{draft.active ? 'Active' : 'Inactive'}</Chip>
				</div>
				<fieldset disabled={!canWrite} class="m-0 flex flex-col gap-3.5 border-0 p-0">
					<label class="flex flex-col gap-1 text-[11.5px] text-muted-foreground">Name<Input bind:value={draft.name} required maxlength={120} class="h-8.5 text-[13px] text-foreground placeholder:text-faint" /></label>
					<label class="flex flex-col gap-1 text-[11.5px] text-muted-foreground">Description<Textarea bind:value={draft.description} rows={2} maxlength={500} class="text-[13px] text-foreground placeholder:text-faint" /></label>
					<div class="grid grid-cols-2 gap-2.5">
						<div class="flex flex-col gap-1 text-[11.5px] text-muted-foreground">Scope
							<Select.Root type="single" value={draft.scope} onValueChange={(v) => { draft.scope = v as PolicyScope; draft.applies_to = ''; }}>
								<Select.Trigger class="h-8.5 w-full text-[13px] text-foreground" aria-label="Scope">{SCOPE[draft.scope]}</Select.Trigger>
								<Select.Content>{#each Object.entries(SCOPE) as [id, label] (id)}<Select.Item value={id} {label}>{label}</Select.Item>{/each}</Select.Content>
							</Select.Root>
						</div>
						<label class="flex flex-col gap-1 text-[11.5px] text-muted-foreground">Priority<Input type="number" min={1} bind:value={draft.priority} class="tnum h-8.5 text-[13px] text-foreground placeholder:text-faint" /></label>
					</div>
					<div class="flex flex-col gap-1 text-[11.5px] text-muted-foreground">Applies to
						{#if draft.scope === 'org'}
							<div class="text-[13px] text-foreground">All agents</div>
						{:else if draft.scope === 'team'}
							<Input bind:value={draft.applies_to} list="policy-teams" placeholder={examples.team} class="h-8.5 text-[13px] text-foreground placeholder:text-faint" />
							<datalist id="policy-teams">{#each teams as t (t)}<option value={t}></option>{/each}</datalist>
						{:else if draft.scope === 'repo'}
							<Input bind:value={draft.applies_to} list="policy-repos" placeholder={examples.repo} class="h-8.5 font-mono text-[12.5px] text-foreground placeholder:text-faint" />
							<datalist id="policy-repos">{#each repoKeys as r (r)}<option value={r}></option>{/each}</datalist>
						{:else}
							<Select.Root type="single" bind:value={draft.applies_to}>
								<Select.Trigger class="h-8.5 w-full text-[13px] text-foreground" aria-label="Agent">{agents.find((a) => a.id === draft.applies_to)?.name ?? 'Choose an agent'}</Select.Trigger>
								<Select.Content>{#each agents as a (a.id)}<Select.Item value={a.id} label={a.name}>{a.name}</Select.Item>{/each}</Select.Content>
							</Select.Root>
						{/if}
					</div>
					<label class="flex flex-col gap-1 text-[11.5px] text-muted-foreground">Tools and actions, one per line
						<Textarea bind:value={draft.tools_text} rows={3} class="font-mono text-[12px] text-foreground placeholder:text-faint" placeholder={examples.tools} />
					</label>
					<label class="flex flex-col gap-1 text-[11.5px] text-muted-foreground">What to do instead, told to the agent when it holds or blocks a call
						<Input bind:value={draft.guidance} maxlength={300} class="h-8.5 text-[13px] text-foreground placeholder:text-faint" placeholder={examples.guidance} />
					</label>
					<label class="flex flex-col gap-1 text-[11.5px] text-muted-foreground">Action category<Input bind:value={draft.category} maxlength={120} class="h-8.5 text-[13px] text-foreground placeholder:text-faint" placeholder={examples.category} /></label>
					<fieldset class="m-0 flex flex-col gap-1 border-0 p-0">
						<legend class="mb-1 p-0 text-[11.5px] text-muted-foreground">Decision</legend>
						<div class="flex">
							{#each DECISIONS as d, i (d.id)}
								<button
									type="button"
									aria-pressed={draft.decision === d.id}
									class="h-8.5 flex-1 border border-input px-1 text-[12px] whitespace-nowrap {i === 0 ? 'rounded-l-lg' : ''} {i === DECISIONS.length - 1 ? 'rounded-r-lg' : ''} {i ? 'border-l-0' : ''} {draft.decision === d.id ? d.on : 'bg-card text-muted-foreground'}"
									onclick={() => (draft.decision = d.id)}
								>{d.label}</button>
							{/each}
						</div>
					</fieldset>
					<label class="flex items-center gap-2 text-[13px]"><Switch checked={draft.active} onchange={(v) => (draft.active = v)} aria-label="Active" />Active</label>
				</fieldset>
				<div class="flex flex-wrap items-center justify-between gap-2.5 border-t pt-3">
					<span class="flex-[1_1_180px] text-[12px] text-muted-foreground">
						{#if canWrite}Saving writes a <span class="font-mono">{selected ? 'policy.updated' : 'policy.created'}</span> record to the audit log.{:else}Only org owners can change policies.{/if}
					</span>
					<div class="flex gap-2">
						{#if current && !current.builtin}<Button type="button" variant="outline" size="sm" class="h-8 text-err-ink" disabled={!canWrite} onclick={remove} aria-label="Delete policy"><Trash2 class="size-3.5" /></Button>{/if}
						<Button type="submit" size="sm" class="h-8" disabled={!canWrite || saving || !draft.name.trim()}>{saving ? 'Saving…' : selected ? 'Save changes' : 'Create policy'}</Button>
					</div>
				</div>
			</form>
{/snippet}

<svelte:head><title>Policies · Sidefleet</title></svelte:head>

<section class="mx-auto flex w-full max-w-6xl flex-col gap-4.5 px-4 pt-8 pb-[calc(3rem+env(safe-area-inset-bottom))] md:px-8">
	<PageHead title="Policies" sub="Checked at the tool-call boundary before anything runs. Lowest priority number wins. If evaluation is unavailable, protected actions are denied.">
		{#snippet actions()}
			<Button class="h-8 text-[13px]" onclick={startNew} disabled={!canWrite || newLocked} title={!canWrite ? 'Only org owners can change policies' : newLocked ? NEW_ON_TEAM : undefined}
				>{#if newLocked}<Lock class="size-3.5" />{:else}<Plus class="size-3.5" />{/if}New policy{#if newLocked}<Chip class="ml-0.5 h-5" dot={false}>Team plan</Chip>{/if}</Button
			>
		{/snippet}
	</PageHead>

	{#if control.mode}
		<div class="flex flex-col gap-2.5 rounded-xl border bg-card px-5 py-4" id="mode">
			<div class="flex flex-wrap items-center justify-between gap-3">
				<div class="min-w-0">
					<h2 class="text-[14px] font-semibold">How careful agents are</h2>
					<p class="mt-0.5 text-[12.5px] text-muted-foreground">{control.mode === 'off' ? 'Off: commands are not checked and nothing is recorded.' : MODES[control.mode].desc}</p>
				</div>
				<div class="flex" role="radiogroup" aria-label="Enforcement mode">
					{#each MODE_ORDER as m, i (m)}
						{@const locked = control.locked.includes(m)}
						<button
							type="button"
							role="radio"
							aria-checked={control.mode === m}
							disabled={!canWrite || !!switching || locked}
							title={locked ? `${MODES[m].title} is part of the Team plan` : undefined}
							class="h-8.5 border border-input px-3 text-[12.5px] whitespace-nowrap disabled:cursor-default {i === 0 ? 'rounded-l-lg' : ''} {i === MODE_ORDER.length - 1 ? 'rounded-r-lg' : ''} {i ? 'border-l-0' : ''} {control.mode === m ? 'bg-foreground font-semibold text-background' : 'bg-card text-muted-foreground hover:text-foreground'}"
							onclick={() => changeMode(m)}
						>{#if locked}<Lock class="mr-1 inline size-3 align-[-1px]" aria-hidden="true" />{/if}{switching === m ? '…' : MODES[m].title}</button>
					{/each}
				</div>
			</div>
			{#if !canWrite}<p class="text-[12px] text-muted-foreground">Only org owners can change this.</p>{/if}
			{#if control.locked.length}<PlanLine>{ENFORCEMENT_ON_TEAM}</PlanLine>{/if}
		</div>
	{/if}

	{#if error && !policies}
		<p class="rounded-xl border border-dashed p-4 text-[13px] text-muted-foreground">Could not load policies: {error}</p>
	{:else if !policies}
		<p class="text-[13px] text-muted-foreground">Loading…</p>
	{:else}
		<div class="flex flex-wrap items-start gap-3">
			<div class="min-w-0 flex-[3_1_600px] overflow-x-auto rounded-xl border bg-card max-md:overflow-x-visible">
				<div class="{cols} px-4 py-2.5 text-[11.5px] font-medium text-muted-foreground max-md:hidden"><span>Policy</span><span>Scope</span><span>Decision</span><span>Priority</span><span>Active</span></div>
				{#if narrow && selected === ''}<div class="border-t px-2">{@render editor()}</div>{/if}
				{#each policies as p (p.id)}
					{@const d = DECISION[p.decision]}
					{#if narrow}
						<!-- A phone: the decision on every row, the rest under the name. -->
						<div class="flex items-start gap-3 border-t px-4 py-3 text-[13px] {p.id === selected ? 'bg-accent' : ''}">
							<div class="min-w-0 flex-1">
								<button type="button" class="text-left font-medium hover:underline" onclick={() => pick(p)} aria-expanded={p.id === selected}>{p.name}</button>{#if p.edited}<span class="ml-1.5 text-[11px] text-muted-foreground">edited</span>{/if}
								<div class="line-clamp-2 text-[12px] text-muted-foreground">{p.description}</div>
								<div class="mt-0.5 text-[12px] text-muted-foreground">{SCOPE[p.scope]}{#if appliesLabel(p) && p.scope !== 'org'} · {appliesLabel(p)}{/if} · priority <span class="tnum font-mono">{p.priority}</span></div>
							</div>
							<div class="flex shrink-0 flex-col items-end gap-2">
								<Chip tone={p.active ? d.tone : 'off'}>{d.label}</Chip>
								<Switch checked={p.active} onchange={(v) => toggle(p, v)} aria-label="{p.active ? 'Turn off' : 'Turn on'} {p.name}" />
							</div>
						</div>
						{#if p.id === selected}<div class="px-2">{@render editor()}</div>{/if}
					{:else}
					<div class="{cols} border-t px-4 py-2.5 text-[13px] {p.id === selected ? 'bg-accent' : ''}">
						<div class="min-w-0"><button type="button" class="text-left font-medium hover:underline" onclick={() => pick(p)}>{p.name}</button>{#if p.edited}<span class="ml-1.5 text-[11px] text-muted-foreground">edited</span>{/if}<div class="line-clamp-2 text-[12px] text-muted-foreground">{p.description}</div></div>
						<div class="min-w-0"><div>{SCOPE[p.scope]}</div><div class="text-[12px] break-words text-muted-foreground" title={p.scope === 'repo' ? p.applies_to : undefined}>{appliesLabel(p)}</div></div>
						<span><Chip tone={p.active ? d.tone : 'off'}>{d.label}</Chip></span>
						<span class="tnum font-mono">{p.priority}</span>
						<Switch checked={p.active} onchange={(v) => toggle(p, v)} aria-label="{p.active ? 'Turn off' : 'Turn on'} {p.name}" />
					</div>
					{/if}
				{/each}
				{#if !policies.length}<div class="border-t px-5 py-5 text-[13px] text-muted-foreground">{control.mode === 'off' ? 'No policies yet. Pick a mode above and Sidefleet sets up its defaults.' : 'No policies. Everything is denied.'}</div>{/if}
			</div>

			{#if selected !== null && !narrow}{@render editor()}{/if}
		</div>

		<form onsubmit={tryIt} class="flex flex-col gap-3 rounded-xl border bg-card px-5 py-4.5">
			<div class="flex flex-wrap items-center justify-between gap-2">
				<h2 class="text-[14px] font-semibold">Try an action against these policies</h2>
				<span class="text-[12px] text-muted-foreground">The gateway's own check, as a task of this agent in this repo would get it</span>
			</div>
			<div class="grid grid-cols-[repeat(auto-fit,minmax(200px,1fr))] gap-2.5">
				<div class="flex flex-col gap-1 text-[11.5px] text-muted-foreground">Agent
					<Select.Root type="single" bind:value={tryAgent}>
						<Select.Trigger class="h-8.5 w-full font-mono text-[12px] text-foreground" aria-label="Agent">{agents.find((a) => a.id === tryAgent)?.name ?? 'Any agent (organisation policies)'}</Select.Trigger>
						<Select.Content>
							<Select.Item value="" label="Any agent">Any agent (organisation policies)</Select.Item>
							{#each agents as a (a.id)}<Select.Item value={a.id} label={a.name}>{a.name}</Select.Item>{/each}
						</Select.Content>
					</Select.Root>
				</div>
				<div class="flex flex-col gap-1 text-[11.5px] text-muted-foreground">Repository
					<Select.Root type="single" bind:value={tryRepo}>
						<Select.Trigger class="h-8.5 w-full font-mono text-[12px] text-foreground" aria-label="Repository" title={tryRepo || undefined}>{tryRepo ? repoLabel(tryRepo) : 'No repository'}</Select.Trigger>
						<Select.Content>
							<Select.Item value="" label="No repository">No repository (skips repo rules)</Select.Item>
							{#each tryRepos as r (r)}<Select.Item value={r} label={repoLabel(r)}>{repoLabel(r)}</Select.Item>{/each}
						</Select.Content>
					</Select.Root>
				</div>
				<label class="flex flex-col gap-1 text-[11.5px] text-muted-foreground">Tool<Input bind:value={tryTool} class="h-8.5 font-mono text-[12px]" placeholder="shell.exec" /></label>
				<label class="flex flex-col gap-1 text-[11.5px] text-muted-foreground sm:col-span-2">Action<Input bind:value={tryAction} class="h-8.5 font-mono text-[12px]" placeholder="git push origin main" /></label>
			</div>
			<div class="flex justify-end"><Button type="submit" variant="outline" size="sm" class="h-8" disabled={trying || !tryTool.trim()}>{trying ? 'Checking…' : 'Check'}</Button></div>
			{#if result}
				{@const d = DECISION[result.decision]}
				<div class="flex flex-wrap items-center gap-3 rounded-[10px] bg-muted px-3.5 py-3">
					<Chip tone={d.tone}>{d.label}</Chip>
					<div class="flex-[1_1_300px] text-[13px]">
						<div>Matched <strong>{result.policy ? `${result.policy.name} (priority ${result.policy.priority})` : 'Default deny (nothing else matched)'}</strong></div>
						<div class="text-[12px] text-muted-foreground">
							{#if result.overridden.length}Also matched {result.overridden.map((o) => `${o.name} (priority ${o.priority}, ${DECISION[o.decision].label.toLowerCase()})`).join('; ')}. The lower number wins.{:else}{result.reason || 'No other policy matched.'}{/if}
						</div>
						{#if result.actions.length > 1}<div class="mt-1 font-mono text-[11.5px] text-muted-foreground">Checked as {result.actions.map((a) => a.tool).join(', ')}</div>{/if}
						{#if result.unchecked?.length}
							<div class="mt-1.5 text-[12px] text-queue-ink">
								Not checked: {result.unchecked.map((u) => `${u.name} (priority ${u.priority}, ${u.scope} ${u.scope === 'repo' ? repoLabel(u.applies_to) : u.applies_to})`).join('; ')}.
								Pick {result.unchecked.some((u) => u.scope === 'repo') ? 'a repository' : 'an agent'} to check as a task there would be.
							</div>
						{/if}
					</div>
					<span class="font-mono text-[12px] text-muted-foreground">{result.elapsed_ms} ms</span>
				</div>
			{/if}
		</form>
	{/if}
</section>
