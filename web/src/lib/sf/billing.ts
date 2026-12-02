// Paying for Pro on a hosted control plane: Stripe Checkout to subscribe, Stripe's customer portal
// to manage or cancel. The control plane makes the sessions; the page only sends the browser there.
import { api, ApiError } from './api';

export interface Billing {
	/** Stripe is set up on this control plane and the org can pay (never the self-hosted default org). */
	enabled: boolean;
	plan: string;
	/** The org has a Stripe customer, so the portal can open. */
	managed: boolean;
}

/** What Stripe's return page shows while the payment is confirmed. */
export const THANKS = 'Thanks. Pro is on as soon as the payment clears.';

/** The org's billing; an older control plane without billing reads as not enabled. */
export async function getBilling(): Promise<Billing | null> {
	try {
		return await api<Billing>('/v1/billing');
	} catch (e) {
		if (e instanceof ApiError && e.status === 404) return null;
		throw e;
	}
}

/** A Checkout session for Pro (owners only). */
export const startCheckout = () => api<{ url: string }>('/v1/billing/checkout', { method: 'POST', body: JSON.stringify({ plan: 'pro' }) });

/** A customer portal session (owners only, once the org has paid). */
export const openPortal = () => api<{ url: string }>('/v1/billing/portal', { method: 'POST' });

/** Which buttons an owner sees after the plan sentence. Members see none. */
export function billingActions(b: Billing | null, owner: boolean): { upgrade: boolean; manage: boolean } {
	const on = owner && !!b?.enabled;
	return { upgrade: on && b!.plan === 'free', manage: on && b!.managed };
}

/** Whether this page was opened by Stripe's success return (`#/machines?billing=done`). */
export const returnedFromCheckout = (hash: string) => new URLSearchParams(hash.split('?')[1] ?? '').get('billing') === 'done';
