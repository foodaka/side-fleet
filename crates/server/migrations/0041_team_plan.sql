-- A third plan, `team`: what an org pays for to get Balanced and Strict enforcement,
-- its own policies and audit export (see tenancy::entitlements). Those are only
-- refused when SIDEFLEET_PLAN_GATES is set.
ALTER TABLE orgs DROP CONSTRAINT orgs_plan_check;
ALTER TABLE orgs ADD CONSTRAINT orgs_plan_check CHECK (plan IN ('free', 'pro', 'team'));
