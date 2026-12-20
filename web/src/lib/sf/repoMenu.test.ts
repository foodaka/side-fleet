import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { hiddenCount, labelParts, recentRepos, repoRows, type RepoMenuInput } from './repoMenu.ts';

const label = (r: string) => r.replace(/^github\.com\//, '');
const gh = (n: string) => `github.com/${n}`;
const repos = ['acme/api', 'acme/billing', 'acme/checkout-web', 'acme/web-checkout', 'jdoe/dotfiles', 'scratch'].map((n) =>
	n.includes('/') ? gh(n) : n
);
const input = (over: Partial<RepoMenuInput> = {}): RepoMenuInput => ({ repos, pinned: new Set(), recent: [], query: '', label, ...over });
const rows = (over: Partial<RepoMenuInput> = {}) => repoRows(input(over)).map((r) => `${r.section}:${label(r.repo)}`);

describe('recentRepos', () => {
	it('lists each repo once, newest first', () => {
		const runs = [
			{ repo: 'a', created_at: '2026-12-01T00:00:00Z' },
			{ repo: 'b', created_at: '2026-12-03T00:00:00Z' },
			{ repo: 'a', created_at: '2026-12-04T00:00:00Z' },
			{ repo: 'c', created_at: '2026-12-02T00:00:00Z' },
			{ repo: 'd', created_at: '2026-11-01T00:00:00Z' }
		];
		assert.deepEqual(recentRepos(runs), ['a', 'b', 'c']);
		assert.deepEqual(recentRepos(runs, 10), ['a', 'b', 'c', 'd']);
	});
});

describe('repoRows', () => {
	it('lists everything by name when nothing is pinned or recent', () => {
		assert.deepEqual(rows(), ['all:acme/api', 'all:acme/billing', 'all:acme/checkout-web', 'all:acme/web-checkout', 'all:jdoe/dotfiles', 'all:scratch']);
	});

	it('puts recent repos first and the rest after them when nothing is pinned', () => {
		assert.deepEqual(rows({ recent: [gh('jdoe/dotfiles')] }).slice(0, 3), ['recent:jdoe/dotfiles', 'other:acme/api', 'other:acme/billing']);
	});

	it('shows recent, then pinned, and leaves the rest to search', () => {
		const pinned = new Set([gh('acme/billing'), gh('acme/api')]);
		assert.deepEqual(rows({ pinned, recent: [gh('acme/checkout-web'), gh('acme/api')] }), [
			'recent:acme/checkout-web',
			'recent:acme/api',
			'pinned:acme/billing'
		]);
		assert.equal(hiddenCount(input({ pinned, recent: [gh('acme/checkout-web'), gh('acme/api')] })), 3);
	});

	it('lists the chosen repo even when it is neither pinned nor recent', () => {
		const pinned = new Set([gh('acme/billing')]);
		assert.deepEqual(rows({ pinned, current: 'scratch' }), ['recent:scratch', 'pinned:acme/billing']);
		assert.deepEqual(rows({ pinned, current: gh('acme/billing') }), ['pinned:acme/billing']);
		assert.deepEqual(rows({ current: 'scratch' }).length, repos.length);
	});

	it('keeps three recent repos and skips ones no machine has', () => {
		const recent = [gh('gone/repo'), gh('acme/api'), gh('acme/billing'), gh('jdoe/dotfiles'), 'scratch'];
		const pinned = new Set([gh('gone/pinned'), 'scratch']);
		assert.deepEqual(rows({ recent, pinned }), ['recent:acme/api', 'recent:acme/billing', 'pinned:scratch']);
	});

	it('searches every repo, names that start with the word first, then the ones you use', () => {
		const pinned = new Set([gh('acme/checkout-web')]);
		assert.deepEqual(rows({ query: 'web', pinned }), ['matches:acme/web-checkout', 'matches:acme/checkout-web']);
		assert.deepEqual(rows({ query: 'check', pinned }), ['matches:acme/checkout-web', 'matches:acme/web-checkout']);
		assert.deepEqual(rows({ query: 'acme web' }), ['matches:acme/web-checkout', 'matches:acme/checkout-web']);
		assert.deepEqual(rows({ query: 'nothing' }), []);
		assert.equal(hiddenCount(input({ query: 'web', pinned })), 0);
	});

	it('finds a repo by its folder name on a machine', () => {
		assert.deepEqual(rows({ query: 'old-name', aliases: (r) => (r === 'scratch' ? ['old-name'] : []) }), ['matches:scratch']);
	});
});

describe('labelParts', () => {
	it('dims the owner and marks what matched', () => {
		assert.deepEqual(labelParts('acme/checkout', ''), [
			{ t: 'acme/', mark: false, dim: true },
			{ t: 'checkout', mark: false, dim: false }
		]);
		assert.deepEqual(labelParts('acme/checkout', 'me/ch'), [
			{ t: 'ac', mark: false, dim: true },
			{ t: 'me/', mark: true, dim: true },
			{ t: 'ch', mark: true, dim: false },
			{ t: 'eckout', mark: false, dim: false }
		]);
		assert.deepEqual(labelParts('scratch', 'RAT'), [
			{ t: 'sc', mark: false, dim: false },
			{ t: 'rat', mark: true, dim: false },
			{ t: 'ch', mark: false, dim: false }
		]);
	});
});
