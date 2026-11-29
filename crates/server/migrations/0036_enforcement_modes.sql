-- The control plane is off until an org turns it on. `watch` checks and records every
-- tool call but enforces nothing; `balanced` and `strict` enforce their presets. Every
-- org that exists now stays `off`.
ALTER TABLE orgs
    ADD COLUMN enforcement text NOT NULL DEFAULT 'off' CHECK (enforcement IN ('off', 'watch', 'balanced', 'strict')),
    -- When someone went through the onboarding's safety step (or picked a mode): shown once.
    ADD COLUMN safety_chosen_at timestamptz;

-- A seeded policy someone changed by hand: presets leave it alone.
ALTER TABLE policies ADD COLUMN edited boolean NOT NULL DEFAULT false;
-- The one sentence an agent and the task thread get when the policy holds or blocks a call.
ALTER TABLE policies ADD COLUMN guidance text NOT NULL DEFAULT '';
-- `repo` policies apply to calls from tasks in one project (`applies_to` is its key).
ALTER TABLE policies DROP CONSTRAINT policies_scope_check;
ALTER TABLE policies ADD CONSTRAINT policies_scope_check CHECK (scope IN ('org', 'team', 'agent', 'repo'));
