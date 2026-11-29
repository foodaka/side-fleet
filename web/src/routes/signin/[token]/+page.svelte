<script lang="ts">
	// A one-time sign-in link from `sidefleet up` or `sidefleet open`: swap the token for the
	// developer key, then drop the link from history and go home.
	import { onMount } from 'svelte';
	import { page } from '$app/state';
	import { goto } from '$app/navigation';
	import { signinLink } from '#lib/sf/signin-link.svelte';
	import Logo from '#lib/sf/ui/Logo.svelte';

	onMount(() => {
		const token = page.params.token ?? '';
		signinLink.busy = true;
		// Off the address bar and out of history before anything else happens.
		void goto('#/', { replaceState: true }).then(() => void signinLink.redeem(token));
	});
</script>

<svelte:head><title>Signing in · Sidefleet</title></svelte:head>

<div class="fixed inset-0 z-50 grid place-items-center bg-background p-4">
	<p class="flex items-center gap-2 text-[13px] text-muted-foreground"><Logo />Signing you in…</p>
</div>
