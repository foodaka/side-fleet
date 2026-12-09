import { api } from './api';
import type { PriceOverride, UsageResponse } from './usageFormat';

export * from './usageFormat';

export interface UsageQueryParams {
	days: 1 | 7 | 30 | 90;
	machines?: string[];
	agents?: string[];
	repos?: string[];
}

export function getUsage(params: UsageQueryParams): Promise<UsageResponse> {
	const q = new URLSearchParams({ days: String(params.days) });
	if (params.machines?.length) q.set('machine', params.machines.join(','));
	if (params.agents?.length) q.set('agent', params.agents.join(','));
	if (params.repos?.length) q.set('repo', params.repos.join(','));
	return api<UsageResponse>(`/v1/usage?${q.toString()}`);
}

export function setUsagePrice(body: {
	model: string;
	input_per_m: number;
	output_per_m: number;
	cache_read_m?: number | null;
	cache_write_m?: number | null;
}): Promise<PriceOverride> {
	return api<PriceOverride>('/v1/usage/prices', {
		method: 'PUT',
		body: JSON.stringify(body)
	});
}

export function deleteUsagePrice(model?: string): Promise<null> {
	const q = model ? `?model=${encodeURIComponent(model)}` : '';
	return api<null>(`/v1/usage/prices${q}`, { method: 'DELETE' });
}
