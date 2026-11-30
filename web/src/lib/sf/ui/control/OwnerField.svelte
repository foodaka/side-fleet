<script lang="ts">
	// Who owns an agent: one of the org's members, or a name typed in for someone without an
	// account here (a single-user install has no members).
	import * as Select from '#lib/components/ui/select';
	import { Input } from '#lib/components/ui/input';
	import type { Member } from '../../types';

	let {
		value = $bindable(''),
		members,
		label = 'Owner',
		autofocus = false
	}: {
		/** A member's id, or a name. */
		value: string;
		members: Member[];
		label?: string;
		autofocus?: boolean;
	} = $props();

	const OTHER = '__other__';
	const isMember = $derived(members.some((m) => m.id === value));
	let other = $state(false);
	$effect.pre(() => {
		if (value && !members.some((m) => m.id === value)) other = true;
	});
	const choice = $derived(isMember ? value : other ? OTHER : '');
	function pick(v: string) {
		if (v === OTHER) {
			other = true;
			value = '';
		} else {
			other = false;
			value = v;
		}
	}
</script>

<div class="flex flex-col gap-1 text-[12px] text-muted-foreground">
	{label}
	{#if members.length}
		<Select.Root type="single" value={choice} onValueChange={pick}>
			<Select.Trigger class="h-9 w-full" aria-label={label}>{isMember ? members.find((m) => m.id === value)?.login : other ? 'Someone without an account' : 'Choose a member'}</Select.Trigger>
			<Select.Content>
				{#each members as m (m.id)}<Select.Item value={m.id} label={m.login}>{m.login}</Select.Item>{/each}
				<Select.Item value={OTHER} label="Someone without an account">Someone without an account</Select.Item>
			</Select.Content>
		</Select.Root>
	{/if}
	{#if !members.length || other}
		<!-- svelte-ignore a11y_autofocus -->
		<Input bind:value class="h-9" placeholder="Their name" maxlength={80} aria-label="{label}'s name" autofocus={autofocus || other} />
	{/if}
</div>
