<script lang="ts">
	// One page in a sandboxed frame. `fit` grows the frame to the page's reported
	// height, between `min` and `max`; otherwise it fills its box.
	import { HEIGHT_MESSAGE } from '../page';

	let {
		html,
		title,
		fit = false,
		min = 160,
		max = 560,
		class: className = ''
	}: { html: string; title: string; fit?: boolean; min?: number; max?: number; class?: string } = $props();

	let frame = $state<HTMLIFrameElement>();
	let height = $state<number | null>(null);

	$effect(() => {
		if (!fit) return;
		const onMessage = (e: MessageEvent) => {
			// Only this frame's page, and only a number: the page's script can post anything.
			if (!frame || e.source !== frame.contentWindow) return;
			const d = e.data;
			if (d?.type === HEIGHT_MESSAGE && typeof d.height === 'number' && Number.isFinite(d.height)) height = d.height;
		};
		window.addEventListener('message', onMessage);
		return () => window.removeEventListener('message', onMessage);
	});

	const style = $derived(fit ? `height:${Math.min(max, Math.max(min, height ?? max))}px` : '');
</script>

<iframe
	bind:this={frame}
	{title}
	srcdoc={html}
	sandbox="allow-scripts"
	referrerpolicy="no-referrer"
	loading="lazy"
	class="block w-full border-0 bg-white {className}"
	{style}
></iframe>
