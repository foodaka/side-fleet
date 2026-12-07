<script lang="ts" module>
	import { cn, type WithElementRef } from "#lib/utils";
	import type { HTMLAttributes } from "svelte/elements";
	import type { Snippet } from "svelte";

	export interface ConversationContentProps extends WithElementRef<
		HTMLAttributes<HTMLDivElement>
	> {
		children?: Snippet;
		/** Keep the scroller pinned to the bottom (default true). When false, start at the top. */
		follow?: boolean;
	}
</script>

<script lang="ts">
	import { getStickToBottomContext } from "./stick-to-bottom-context.svelte.js";
	import { watch } from "runed";

	let {
		class: className,
		children,
		ref = $bindable(null),
		follow = true,
		...restProps
	}: ConversationContentProps = $props();

	const context = getStickToBottomContext();
	let element: HTMLDivElement;

	watch(
		() => element,
		() => {
			if (element) {
				// Follow the element that actually scrolls: a [data-scroller] wrapper when there is one.
				context.setElement(element.closest<HTMLElement>("[data-scroller]") ?? element);
				if (follow) context.scrollToBottom("auto");
				else context.scrollToTop();
			}
		}
	);
	watch(
		() => follow,
		() => {
			if (!element) return;
			if (follow) context.scrollToBottom("auto");
			else context.scrollToTop();
		}
	);
</script>

<div
	bind:this={element}
	bind:this={ref}
	class={cn("flex flex-col gap-8 p-4", className)}
	{...restProps}
>
	{@render children?.()}
</div>
