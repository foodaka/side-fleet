-- Billing with Stripe. An org that pays has a Stripe customer and subscription, and `plan_source`
-- says who set its plan: an operator by hand, or Stripe's webhook. Stripe only ever lowers a plan
-- it set. `billing_events` holds the ids of webhook events already handled, so a repeat is skipped.
ALTER TABLE orgs
    ADD COLUMN stripe_customer_id text UNIQUE,
    ADD COLUMN stripe_subscription_id text,
    ADD COLUMN plan_source text NOT NULL DEFAULT 'operator' CHECK (plan_source IN ('operator', 'stripe'));

CREATE TABLE billing_events (
    id          text PRIMARY KEY,
    type        text NOT NULL,
    received_at timestamptz NOT NULL DEFAULT now()
);
