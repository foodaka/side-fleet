import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { cacheHitRate, costPerMillion, fmtPct, fmtTokens, fmtUsd, niceMax, smoothCurve } from './usageFormat.ts';

describe('usageFormat', () => {
	it('formats USD cleanly across scales', () => {
		assert.equal(fmtUsd(0), '$0.00');
		assert.equal(fmtUsd(0.002), '<$0.01');
		assert.equal(fmtUsd(14.5), '$14.50');
		assert.equal(fmtUsd(1234.567), '$1,234.57');
		assert.equal(fmtUsd(null), '–');
	});

	it('formats token counts compactly', () => {
		assert.equal(fmtTokens(0), '0');
		assert.equal(fmtTokens(850), '850');
		assert.equal(fmtTokens(12_400), '12.4K');
		assert.equal(fmtTokens(2_500_000), '2.50M');
		assert.equal(fmtTokens(1_250_000_000), '1.25B');
	});

	it('computes cache hit rate and effective cost per million', () => {
		assert.equal(cacheHitRate(0, 0, 0), null);
		assert.equal(cacheHitRate(20, 80, 0), 0.8);
		assert.equal(fmtPct(0.002), '<1%');
		assert.equal(fmtPct(0.784), '78%');
		assert.equal(costPerMillion(2.5, 500_000, false), 5);
		assert.equal(costPerMillion(0, 500_000, true), null);
	});

	it('produces nice axis bounds and smooth cubic curves', () => {
		assert.equal(niceMax(0), 1);
		assert.equal(niceMax(13), 15);
		assert.equal(niceMax(62), 80);
		const d = smoothCurve([
			{ x: 0, y: 100 },
			{ x: 50, y: 20 },
			{ x: 100, y: 80 }
		]);
		assert.ok(d.startsWith('M0.00,100.00 C'));
		assert.ok(d.endsWith('100.00,80.00'));
	});
});
