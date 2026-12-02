<script lang="ts">
	// opencode can offer hundreds of models (OpenRouter alone): a pill that opens a search box over
	// the list. Any other id can be typed and used as it is.
	import { Popover } from 'bits-ui';
	import { tick } from 'svelte';
	import ChevronDown from '@lucide/svelte/icons/chevron-down';
	import Search from '@lucide/svelte/icons/search';
	import CheckIcon from '@lucide/svelte/icons/check';
	import { agentName, modelValid, plural, searchModels, searchTerms } from '../format';
	import type { AgentId } from '../types';

	let {
		agent,
		model,
		models,
		onpick,
		id,
		pill,
		text,
		mono
	}: {
		agent: AgentId;
		model: string;
		models: string[];
		onpick: (m: string) => void;
		id?: string;
		/** The trigger's classes and type sizes, shared with the other pickers. */
		pill: string;
		text: string;
		mono: string;
	} = $props();

	let open = $state(false);
	let q = $state('');
	let act = $state(0);
	let search: HTMLInputElement | undefined = $state();
	let list: HTMLDivElement | undefined = $state();

	type Row = { kind: 'default' } | { kind: 'model'; id: string } | { kind: 'custom'; id: string };
	const typed = $derived(q.trim());
	const matches = $derived(searchModels(models, q));
	const rows = $derived<Row[]>([
		...(typed ? [] : [{ kind: 'default' } as const]),
		...matches.map((m) => ({ kind: 'model', id: m }) as const),
		// A model the machines didn't list (a new one, a local server): use it as typed.
		...(typed && !models.includes(typed) && modelValid(agent, typed) ? [{ kind: 'custom', id: typed } as const] : [])
	]);
	const ok = $derived(modelValid(agent, model));

	function opened(on: boolean) {
		if (!on) return;
		q = '';
		const i = model ? models.indexOf(model) : -1;
		act = i >= 0 ? i + 1 : 0;
		void tick().then(() => list?.querySelector(`[data-i="${act}"]`)?.scrollIntoView({ block: 'center' }));
	}
	function pick(r: Row | undefined) {
		if (!r) return;
		open = false;
		onpick(r.kind === 'default' ? '' : r.id);
	}
	function move(d: number) {
		if (!rows.length) return;
		act = (act + d + rows.length) % rows.length;
		list?.querySelector(`[data-i="${act}"]`)?.scrollIntoView({ block: 'nearest' });
	}
	function onkey(e: KeyboardEvent) {
		if (e.key === 'ArrowDown') { e.preventDefault(); move(1); }
		else if (e.key === 'ArrowUp') { e.preventDefault(); move(-1); }
		else if (e.key === 'Enter') { e.preventDefault(); pick(rows[act]); }
	}
	/** `name` split into runs, marking where the search words are. */
	function parts(name: string) {
		const lower = name.toLowerCase();
		const marks = new Array(name.length).fill(false);
		searchTerms(q).forEach((t) => {
			const i = lower.indexOf(t);
			if (i >= 0) for (let k = i; k < i + t.length; k++) marks[k] = true;
		});
		const out: { t: string; m: boolean }[] = [];
		for (let i = 0; i < name.length; i++) {
			if (out.length && out[out.length - 1].m === marks[i]) out[out.length - 1].t += name[i];
			else out.push({ t: name[i], m: marks[i] });
		}
		return out;
	}
</script>

<Popover.Root bind:open onOpenChange={opened}>
	<Popover.Trigger {id} aria-label="Model" class="flex w-fit min-w-0 items-center gap-1.5 border py-2 whitespace-nowrap outline-none transition-[color,box-shadow] focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 [&_svg]:pointer-events-none [&_svg]:shrink-0 {pill}">
		{#if model}<span class="max-w-[14rem] truncate font-mono {mono} {ok ? '' : 'text-err-ink'}">{model}</span>{:else}<span class={text}>Default model</span>{/if}
		<ChevronDown class="text-muted-foreground" />
	</Popover.Trigger>
	<Popover.Portal>
		<Popover.Content
			align="start"
			sideOffset={4}
			collisionPadding={8}
			class="z-50 flex w-[min(24rem,calc(100vw-1rem))] flex-col overflow-hidden rounded-md bg-popover text-popover-foreground shadow-md ring-1 ring-foreground/10"
			onOpenAutoFocus={(e) => { e.preventDefault(); search?.focus(); }}
		>
			<div class="relative border-b">
				<Search class="pointer-events-none absolute top-1/2 left-3 size-3.5 -translate-y-1/2 text-muted-foreground" />
				<input
					bind:this={search}
					bind:value={q}
					oninput={() => (act = 0)}
					onkeydown={onkey}
					class="h-10 w-full bg-transparent pr-16 pl-8 font-mono text-[12.5px] outline-none placeholder:font-sans placeholder:text-[13px] placeholder:text-muted-foreground"
					placeholder={models.length ? `Search ${plural(models.length, 'model')}` : 'Type a model id'}
					autocomplete="off"
					spellcheck="false"
					role="combobox"
					aria-expanded="true"
					aria-controls="{id ?? 'model'}-list"
					aria-activedescendant="{id ?? 'model'}-row-{act}"
					aria-label="Search models"
				/>
				{#if typed && models.length}<span class="tnum pointer-events-none absolute top-1/2 right-3 -translate-y-1/2 text-xs text-muted-foreground">{matches.length} of {models.length}</span>{/if}
			</div>
			<div bind:this={list} id="{id ?? 'model'}-list" role="listbox" aria-label="Models" class="max-h-[min(20rem,50vh)] overflow-y-auto p-1">
				{#each rows as r, i (r.kind === 'default' ? '' : r.kind + r.id)}
					{@const chosen = r.kind === 'default' ? !model : r.id === model}
					<div
						id="{id ?? 'model'}-row-{i}"
						data-i={i}
						role="option"
						aria-selected={chosen}
						tabindex="-1"
						class="relative flex cursor-default items-center gap-2 rounded-sm py-1.5 pr-8 pl-2 select-none {i === act ? 'bg-accent text-accent-foreground' : ''}"
						onmousemove={() => (act = i)}
						onclick={() => pick(r)}
						onkeydown={() => {}}
					>
						{#if r.kind === 'default'}
							<span class="flex flex-col text-sm"><span>Default model</span><span class="text-xs text-muted-foreground">Whatever {agentName(agent)} uses on that machine</span></span>
						{:else if r.kind === 'custom'}
							<span class="flex min-w-0 flex-col text-sm"><span class="truncate">Use <span class="font-mono text-[12.5px]">{r.id}</span></span><span class="text-xs text-muted-foreground">{models.length ? 'Not one the machines listed' : 'Any model the machine is set up for'}</span></span>
						{:else}
							<span class="min-w-0 truncate font-mono text-[12.5px]">{#each parts(r.id) as p}{#if p.m}<mark class="rounded-sm bg-queue-soft text-inherit">{p.t}</mark>{:else}{p.t}{/if}{/each}</span>
						{/if}
						{#if chosen}<CheckIcon class="absolute right-2 size-4" />{/if}
					</div>
				{:else}
					<p class="px-2 py-6 text-center text-sm text-muted-foreground">No model matches “{typed}”.</p>
				{/each}
			</div>
		</Popover.Content>
	</Popover.Portal>
</Popover.Root>
