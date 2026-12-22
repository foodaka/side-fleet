// The agent, model and effort the New task composer remembers in this browser.
import type { AgentId } from './types';

// One remembered model per agent; the Claude one keeps its old key.
export const modelKey = (a: AgentId) => (a === 'claude' ? 'sidefleet_model' : `sidefleet_model_${a}`);
export const effortKey = (a: AgentId) => `sidefleet_effort_${a}`;

/** Start new tasks with this agent and model from now on. False when the browser blocks storage. */
export function rememberForNewTasks(t: { agent: AgentId; model: string; effort?: string }): boolean {
	try {
		localStorage.setItem('sidefleet_agent', t.agent);
		localStorage.setItem(modelKey(t.agent), t.model);
		localStorage.setItem(effortKey(t.agent), t.effort ?? '');
		return true;
	} catch {
		return false;
	}
}
