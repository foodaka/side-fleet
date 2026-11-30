// Example text for the policy form's empty fields: marked "e.g.", and about the kind of rule
// being edited (an allow rule has nothing to tell the agent, so its "what to do instead" is
// left empty). The Mac app's PolicyExamples says the same.

import type { Decision } from './control';

export interface PolicyExamples {
	tools: string;
	guidance: string;
	category: string;
	team: string;
	repo: string;
}

const BY_DECISION: Record<Decision, Pick<PolicyExamples, 'tools' | 'guidance' | 'category'>> = {
	deny: { tools: 'e.g. git.push: main, release/*', guidance: 'e.g. Open a pull request instead of pushing to main.', category: 'e.g. Push to protected branches' },
	require_approval: { tools: 'e.g. shell.exec: psql, mysql', guidance: 'e.g. Use the staging database while you wait.', category: 'e.g. Access production database' },
	allow: { tools: 'e.g. shell.exec: pnpm test', guidance: '', category: 'e.g. Run the test suite' }
};

export function policyExamples(decision: Decision): PolicyExamples {
	return { ...BY_DECISION[decision], team: 'e.g. Platform', repo: 'e.g. github.com/acme/api' };
}
