// Pure formatting, chart curve, and metric helpers for the Usage page.
// Plain TypeScript with no Svelte imports so `node --test` runs it directly.

export interface CategoryCost {
	input: number;
	cache_read: number;
	cache_write: number;
	output: number;
	unsplit: number;
}

export interface ResolvedRate {
	input_per_m: number;
	output_per_m: number;
	cache_read_m: number;
	cache_write_m: number;
	is_override: boolean;
}

export interface PriceOverride {
	model: string;
	input_per_m: number;
	output_per_m: number;
	cache_read_m?: number | null;
	cache_write_m?: number | null;
}

export interface UsageTotals {
	cost_usd: number;
	tokens: number;
	input_tokens: number;
	cache_read_tokens: number;
	cache_write_tokens: number;
	output_tokens: number;
	reasoning_tokens: number;
	cache_savings_usd: number;
	runs: number;
	threads: number;
	unpriced_tokens: number;
	category_cost: CategoryCost;
}

export interface AgentUsageRow {
	agent: string;
	cost_usd: number;
	tokens: number;
	runs: number;
	threads: number;
	cost_share: number;
	token_share: number;
}

export interface ModelUsageRow {
	agent: string;
	model: string;
	cost_usd: number;
	tokens: number;
	input_tokens: number;
	cache_read_tokens: number;
	cache_write_tokens: number;
	output_tokens: number;
	reasoning_tokens: number;
	cache_savings_usd: number;
	runs: number;
	unpriced: boolean;
	cost_source: 'openrouter_key' | 'provider_reported' | 'model_priced' | 'override' | 'unpriced';
	cost_share: number;
	token_share: number;
	category_cost: CategoryCost;
	rate: ResolvedRate | null;
}

export interface SeriesPoint {
	bucket: string;
	cost_usd: number;
	tokens: number;
	by_agent: Record<string, { cost_usd: number; tokens: number }>;
}

export interface ModelSeriesPoint {
	bucket: string;
	cost_usd: number;
	tokens: number;
}

export interface RepoUsageRow {
	repo: string;
	cost_usd: number;
	tokens: number;
	runs: number;
	models: number;
}

export interface MachineUsageRow {
	worker_id: string;
	display_name: string;
	online: boolean;
	cost_usd: number;
	tokens: number;
	runs: number;
	agents: string[];
}

export interface MachineFilterOption {
	worker_id: string;
	display_name: string;
	online: boolean;
}

export interface FleetLimitRow {
	worker_id: string;
	display_name: string;
	online: boolean;
	agent: string;
	limited_until: string | null;
	signed_out: boolean;
}

export interface UsageResponse {
	days: number;
	resolution: 'day' | 'hour';
	since: string;
	until: string;
	totals: UsageTotals;
	agents: AgentUsageRow[];
	models: ModelUsageRow[];
	series: SeriesPoint[];
	model_series: Record<string, ModelSeriesPoint[]>;
	repos: RepoUsageRow[];
	machines: MachineUsageRow[];
	filters: {
		machines: MachineFilterOption[];
		agents: string[];
		repos: string[];
	};
	limits: FleetLimitRow[];
	price_overrides: PriceOverride[];
}

export const AGENT_COLORS: Record<string, string> = {
	claude: '#d97757',
	codex: 'var(--foreground)',
	antigravity: 'var(--run)',
	opencode: '#3b82b6'
};

export function agentColor(agent: string): string {
	return AGENT_COLORS[agent] ?? 'var(--muted-foreground)';
}

export function fmtUsd(v: number | null | undefined): string {
	if (v == null || !Number.isFinite(v)) return '–';
	if (v === 0) return '$0.00';
	if (v < 0.01) return '<$0.01';
	return '$' + v.toLocaleString('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
}

export function fmtTokens(n: number | null | undefined): string {
	if (n == null || !Number.isFinite(n) || n <= 0) return '0';
	if (n >= 1e9) return (n / 1e9).toFixed(2).replace(/\.00$/, '') + 'B';
	if (n >= 1e6) return (n / 1e6).toFixed(n >= 1e8 ? 1 : 2).replace(/\.00$/, '') + 'M';
	if (n >= 1e3) return (n / 1e3).toFixed(n >= 1e5 ? 0 : 1).replace(/\.0$/, '') + 'K';
	return Math.round(n).toLocaleString('en-US');
}

export function fmtPct(ratio: number | null | undefined): string {
	if (ratio == null || !Number.isFinite(ratio) || ratio <= 0) return '0%';
	if (ratio < 0.005) return '<1%';
	return Math.round(ratio * 100) + '%';
}

export function cacheHitRate(input: number, cacheRead: number, cacheWrite: number): number | null {
	const totalInput = input + cacheRead + cacheWrite;
	return totalInput <= 0 ? null : cacheRead / totalInput;
}

export function costPerMillion(costUsd: number, tokens: number, unpriced: boolean): number | null {
	if (unpriced || tokens <= 0) return null;
	return (costUsd / tokens) * 1_000_000;
}

export function fmtBucketShort(bucket: string, hourly: boolean): string {
	if (!bucket) return '';
	if (hourly) {
		const d = new Date(bucket);
		return Number.isNaN(d.getTime())
			? bucket
			: d.toLocaleTimeString(undefined, { hour: 'numeric', hour12: true });
	}
	const d = new Date(bucket + 'T12:00:00Z');
	return Number.isNaN(d.getTime())
		? bucket
		: d.toLocaleDateString(undefined, { month: 'short', day: 'numeric', timeZone: 'UTC' });
}

export function niceMax(v: number): number {
	if (!Number.isFinite(v) || v <= 0) return 1;
	const exp = Math.pow(10, Math.floor(Math.log10(v)));
	const frac = v / exp;
	const step = frac <= 1.2 ? 1.2 : frac <= 1.5 ? 1.5 : frac <= 2 ? 2 : frac <= 3 ? 3 : frac <= 5 ? 5 : frac <= 8 ? 8 : 10;
	return step * exp;
}

export interface Point {
	x: number;
	y: number;
}

/** Monotone cubic Hermite spline path so charts never overshoot below zero. */
export function smoothCurve(pts: readonly Point[]): string {
	const n = pts.length;
	if (n < 2) return '';
	const slopes: number[] = [];
	for (let i = 0; i < n - 1; i++) {
		const dx = pts[i + 1].x - pts[i].x;
		slopes.push(dx === 0 ? 0 : (pts[i + 1].y - pts[i].y) / dx);
	}
	const tangents = new Array<number>(n).fill(0);
	tangents[0] = slopes[0];
	tangents[n - 1] = slopes[n - 2];
	for (let i = 1; i < n - 1; i++) {
		tangents[i] = slopes[i - 1] * slopes[i] <= 0 ? 0 : (slopes[i - 1] + slopes[i]) / 2;
	}
	for (let i = 0; i < n - 1; i++) {
		const s = slopes[i];
		if (s === 0) {
			tangents[i] = 0;
			tangents[i + 1] = 0;
			continue;
		}
		const a = tangents[i] / s;
		const b = tangents[i + 1] / s;
		const mag = a * a + b * b;
		if (mag > 9) {
			const scale = 3 / Math.sqrt(mag);
			tangents[i] = scale * a * s;
			tangents[i + 1] = scale * b * s;
		}
	}
	let d = `M${pts[0].x.toFixed(2)},${pts[0].y.toFixed(2)}`;
	for (let i = 0; i < n - 1; i++) {
		const p0 = pts[i];
		const p1 = pts[i + 1];
		const dx = p1.x - p0.x;
		const c1x = p0.x + dx / 3;
		const c1y = p0.y + (tangents[i] * dx) / 3;
		const c2x = p1.x - dx / 3;
		const c2y = p1.y - (tangents[i + 1] * dx) / 3;
		d += ` C${c1x.toFixed(2)},${c1y.toFixed(2)} ${c2x.toFixed(2)},${c2y.toFixed(2)} ${p1.x.toFixed(2)},${p1.y.toFixed(2)}`;
	}
	return d;
}
