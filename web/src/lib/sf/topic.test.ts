import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { foldable, topic, writesTitles } from './topic.ts';

describe('topic', () => {
	it('is the written topic, else the first line of the message', () => {
		const task = '\n  It sends me back to sign in. \nWhy?';
		assert.equal(topic({ title: 'Fix the login loop', task }), 'Fix the login loop');
		assert.equal(topic({ title: null, task }), 'It sends me back to sign in.');
		assert.equal(topic({ task }), 'It sends me back to sign in.');
		assert.equal(topic({ task: '' }), '');
	});

	it('folds only long first messages', () => {
		assert.equal(foldable('Fix the login loop\n'), false);
		assert.equal(foldable(Array(10).fill('a').join('\n')), false);
		assert.equal(foldable(Array(11).fill('a').join('\n')), true);
		assert.equal(foldable('a'.repeat(701)), true);
	});

	it('is written again by Claude Code or Codex, never another agent', () => {
		assert.equal(writesTitles({ agent: 'claude' }), true);
		assert.equal(writesTitles({ agent: 'opencode', latest_agent: 'codex' }), true);
		assert.equal(writesTitles({ agent: 'codex', latest_agent: 'opencode' }), true);
		assert.equal(writesTitles({ agent: 'opencode', latest_agent: 'opencode' }), false);
	});
});
