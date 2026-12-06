<script lang="ts">
	// "Notify me" in a menu: web push on this device, or why it can't be had here.
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu';
	import { inbox } from '../inbox.svelte';

	const hint: Record<string, string> = {
		unsupported: 'This browser can’t show notifications. On iPhone, add Sidefleet to the Home Screen first.',
		insecure: 'Notifications need the page on HTTPS (or localhost).',
		unavailable: 'This control plane has no push key set up.',
		denied: 'Notifications are blocked for this site in the browser’s settings.'
	};
</script>

{#if inbox.push === 'on' || inbox.push === 'off'}
	<DropdownMenu.CheckboxItem
		checked={inbox.push === 'on'}
		disabled={inbox.pushBusy}
		closeOnSelect={false}
		onCheckedChange={(v) => void inbox.setPush(v)}
		class="text-[13px]"
	>
		<span class="flex flex-col">
			<span>Notify me</span>
			<span class="text-xs text-muted-foreground">A push on this device when a task starts waiting</span>
		</span>
	</DropdownMenu.CheckboxItem>
{:else}
	<p class="px-2 py-1.5 text-xs text-muted-foreground">{hint[inbox.push]}</p>
{/if}
{#if inbox.pushError}<p class="px-2 pb-1.5 text-xs text-err-ink">{inbox.pushError}</p>{/if}
