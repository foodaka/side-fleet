// Why a benchmark entry's verdict might not compare with the others. Kept free
// of imports so `node --test` can load it directly.

export interface CaveatEntry {
	agent: string;
	is_baseline: boolean;
	review_agent?: string;
	review_model?: string;
	judge_matches?: boolean;
	self_judged?: boolean;
	same_start?: boolean;
}

export interface CaveatJudge {
	agent: string;
	model: string;
}

export interface Caveat {
	/** A couple of words for the row. */
	label: string;
	/** The whole reason, for a tooltip or a phone. */
	detail: string;
}

/**
 * The first reason `e` doesn't compare cleanly, or null: it started from
 * different files than the baseline, a reviewer other than the judge reviewed it
 * (its machine couldn't run the judge), or the judge graded its own work.
 * `label` names a reviewer, such as `Codex · default model`.
 */
export function caveatFor<A extends string>(
	e: CaveatEntry & { review_agent?: A },
	judge: (CaveatJudge & { agent: A }) | undefined,
	label: (agent: A | undefined, model?: string) => string
): Caveat | null {
	if (e.same_start === false && !e.is_baseline) {
		return { label: 'Different start', detail: "Started from different files than the baseline, so it didn't face the same code." };
	}
	if (e.judge_matches === false && judge) {
		return {
			label: 'Other reviewer',
			detail: `Reviewed by ${label(e.review_agent, e.review_model)}, not the judge (${label(judge.agent, judge.model)}), because its machine couldn't run the judge.`
		};
	}
	if (e.self_judged) {
		return { label: 'Reviewed itself', detail: 'The judge is the same agent and model that did this work.' };
	}
	return null;
}
