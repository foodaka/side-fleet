<script lang="ts">
	// "Review settings…" for a project: default review mode and per-agent reviewer pairing, for everyone in the org.
	import { untrack } from 'svelte';
	import * as Dialog from '#lib/components/ui/dialog';
	import * as Select from '#lib/components/ui/select';
	import { Button } from '#lib/components/ui/button';
	import { toast } from 'svelte-sonner';
	import ProjectIcon from './ProjectIcon.svelte';
	import AgentIcon from './AgentIcon.svelte';
	import { AGENTS, agentName } from '../format';
	import { DEFAULT_PAIRING, defaultPairing, settingChoice, toApiReview } from '../review';
	import { projects, projectName } from '../projects.svelte';
	import type { AgentId, ReviewSetting } from '../types';

	const repo = $derived(projects.reviewEditing);
	let mode = $state<'off' | 'auto' | AgentId>('off');
	let pairing = $state<Record<AgentId, AgentId>>({ ...DEFAULT_PAIRING });
	let saving = $state(false);

	function validPair(work: AgentId, rev: AgentId | undefined): AgentId {
		return rev && rev !== work && AGENTS.some((a) => a.id === rev) ? rev : defaultPairing(work);
	}

	// Start from the project's saved settings each time the dialog opens.
	$effect(() => {
		const r = repo;
		if (!r) return;
		untrack(() => {
			const cur = projects.projectSettings(r);
			mode = settingChoice(cur?.review);
			pairing = {
				claude: validPair('claude', cur?.pairing?.claude),
				codex: validPair('codex', cur?.pairing?.codex),
				opencode: validPair('opencode', cur?.pairing?.opencode),
				antigravity: validPair('antigravity', cur?.pairing?.antigravity)
			};
			saving = false;
		});
	});

	const isDefault = $derived(
		mode === 'off' && AGENTS.every((a) => pairing[a.id] === defaultPairing(a.id))
	);

	function reset() {
		mode = 'off';
		pairing = { ...DEFAULT_PAIRING };
	}

	function setPair(work: AgentId, reviewer: string) {
		const next = reviewer as AgentId;
		if (next === work || !AGENTS.some((a) => a.id === next)) return;
		pairing = { ...pairing, [work]: next };
	}

	function buildSetting(r: string): ReviewSetting {
		if (mode === 'off') return 'off';
		if (mode === 'auto') return 'auto';
		const cur = projects.reviewSetting(r);
		if (cur && typeof cur === 'object' && cur.agent === mode) {
			return toApiReview(cur);
		}
		return { agent: mode, model: '', effort: null };
	}

	async function save(e: Event) {
		e.preventDefault();
		if (!repo || saving) return;
		saving = true;
		try {
			await projects.saveReviewSettings(repo, buildSetting(repo), { ...pairing });
			toast.success('Review settings saved');
			projects.reviewEditing = null;
		} catch {
			/* error toast already shown */
		} finally {
			saving = false;
		}
	}

	const modeLabel = $derived(
		mode === 'off' ? 'Off' : mode === 'auto' ? 'Auto' : agentName(mode)
	);
</script>

<Dialog.Root open={!!repo} onOpenChange={(o) => { if (!o) projects.reviewEditing = null; }}>
	<Dialog.Content class="sm:max-w-[26rem]">
		{#if repo}
			<Dialog.Header>
				<div class="flex items-center gap-3">
					<ProjectIcon {repo} size={36} />
					<div class="flex min-w-0 flex-col gap-0.5 text-left">
						<Dialog.Title class="truncate">Review settings</Dialog.Title>
						<Dialog.Description class="truncate text-xs">{projectName(repo)} · defaults for everyone in the org</Dialog.Description>
					</div>
				</div>
			</Dialog.Header>
			<form class="flex flex-col gap-4" onsubmit={save}>
				<div class="flex flex-col gap-1.5">
					<p id="review-default-label" class="text-[13px] font-medium">Default for new tasks</p>
					<p class="text-xs leading-relaxed text-muted-foreground">When a task finishes, another agent reviews it before notifying you.</p>
					<Select.Root type="single" value={mode} onValueChange={(v) => { if (v) mode = v as typeof mode; }}>
						<Select.Trigger class="mt-0.5 h-9 w-full rounded-lg text-[13px]" aria-labelledby="review-default-label">
							<span class="flex items-center gap-2">
								{#if mode !== 'off' && mode !== 'auto'}<AgentIcon agent={mode} class="size-3.5" />{/if}
								<span>{modeLabel}</span>
							</span>
						</Select.Trigger>
						<Select.Content class="w-[var(--bits-select-anchor-width)]">
							<Select.Item value="off" label="Off">
								<span class="flex flex-col"><span>Off</span><span class="text-xs text-muted-foreground">Don’t review tasks automatically</span></span>
							</Select.Item>
							<Select.Item value="auto" label="Auto">
								<span class="flex flex-col"><span>Auto</span><span class="text-xs text-muted-foreground">Use the pairing below</span></span>
							</Select.Item>
							<Select.Separator />
							{#each AGENTS as a (a.id)}
								<Select.Item value={a.id} label={a.name}>
									<AgentIcon agent={a.id} class="mt-0.5 self-start" />
									<span class="flex flex-col"><span>{a.name}</span><span class="text-xs text-muted-foreground">Falls back to Auto when {a.name} did the work</span></span>
								</Select.Item>
							{/each}
						</Select.Content>
					</Select.Root>
				</div>

				<div class="flex flex-col gap-2">
					<div>
						<p class="text-[13px] font-medium">Reviewer pairing</p>
						<p class="text-xs leading-relaxed text-muted-foreground">Which agent reviews each work agent when set to Auto.</p>
					</div>
					<div class="divide-y rounded-lg border bg-card">
						{#each AGENTS as work (work.id)}
							{@const rev = pairing[work.id]}
							<div class="flex items-center justify-between gap-3 px-3 py-2">
								<span id="pair-{work.id}" class="flex min-w-0 items-center gap-2 text-[13px]">
									<AgentIcon agent={work.id} class="size-3.5" />
									<span class="truncate">{work.name}</span>
								</span>
								<Select.Root type="single" value={rev} onValueChange={(v) => v && setPair(work.id, v)}>
									<Select.Trigger size="sm" class="h-8 w-40 shrink-0 rounded-md text-[12.5px]" aria-labelledby="pair-{work.id}">
										<span class="flex items-center gap-1.5">
											<AgentIcon agent={rev} class="size-3.5" />
											<span class="truncate">{agentName(rev)}</span>
										</span>
									</Select.Trigger>
									<Select.Content align="end">
										{#each AGENTS.filter((other) => other.id !== work.id) as other (other.id)}
											<Select.Item value={other.id} label={other.name}>
												<AgentIcon agent={other.id} class="size-3.5" />
												<span>{other.name}</span>
											</Select.Item>
										{/each}
									</Select.Content>
								</Select.Root>
							</div>
						{/each}
					</div>
				</div>

				<div class="flex items-center justify-between pt-1">
					<Button type="button" variant="ghost" size="sm" class="text-muted-foreground" disabled={isDefault || saving} onclick={reset}>Reset to defaults</Button>
					<Button type="submit" size="sm" class="rounded-full px-4" disabled={saving}>{saving ? 'Saving…' : 'Save'}</Button>
				</div>
			</form>
		{/if}
	</Dialog.Content>
</Dialog.Root>
