<script lang="ts">
	// Renames a thread, from its menu in the sidebar or on its page.
	import * as Dialog from '#lib/components/ui/dialog';
	import { Button } from '#lib/components/ui/button';
	import { Input } from '#lib/components/ui/input';
	import { toast } from 'svelte-sonner';
	import { fleet } from '../state.svelte';

	/** As long as a title the control plane keeps. */
	const MAX = 80;

	let title = $state('');
	let busy = $state(false);
	const target = $derived(fleet.renamingThread);
	const typed = $derived(title.trim().split(/\s+/).join(' '));

	$effect(() => {
		if (target) title = target.title.slice(0, MAX);
	});

	async function save(e: SubmitEvent) {
		e.preventDefault();
		if (!target || !typed) return;
		busy = true;
		try {
			await fleet.renameThread(target.id, typed);
			fleet.renamingThread = null;
		} catch (err) {
			toast.error('Could not rename the thread', { description: (err as Error).message });
		} finally {
			busy = false;
		}
	}
</script>

<Dialog.Root open={!!target} onOpenChange={(open) => { if (!open) fleet.renamingThread = null; }}>
	<Dialog.Content class="sm:max-w-[28rem]">
		<Dialog.Header>
			<Dialog.Title>Rename thread</Dialog.Title>
			<Dialog.Description>Everyone who can see the thread sees the new name.</Dialog.Description>
		</Dialog.Header>
		<form onsubmit={save} class="flex flex-col gap-4">
			<!-- svelte-ignore a11y_autofocus -->
			<Input bind:value={title} maxlength={MAX} autofocus onfocus={(e) => e.currentTarget.select()} class="h-9" aria-label="Thread title" />
			<Button type="submit" class="h-9 rounded-full" disabled={busy || !typed || typed === target?.title}>{busy ? 'Saving…' : 'Save'}</Button>
		</form>
	</Dialog.Content>
</Dialog.Root>
