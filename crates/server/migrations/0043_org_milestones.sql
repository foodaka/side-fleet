-- The first time each org reached a step of getting started, kept here because the
-- rows it is worked out from can go (a forgotten machine is deleted). One row per
-- org and milestone; the default org (self-hosting) never gets one.
CREATE TABLE org_milestones (
    org_id    uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    milestone text NOT NULL CHECK (milestone IN ('machine_connected', 'task_started', 'task_finished')),
    at        timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (org_id, milestone)
);

-- Backfill from what is still there: the oldest machine, the first task and the
-- first task that succeeded. Only ordinary tasks count, not restores, pull
-- requests, merges, room integrations or fork handoffs.
INSERT INTO org_milestones (org_id, milestone, at)
SELECT org_id, 'machine_connected', min(created_at)
  FROM workers
 WHERE org_id <> '00000000-0000-0000-0000-000000000001'
 GROUP BY org_id
UNION ALL
SELECT org_id, 'task_started', min(created_at)
  FROM runs
 WHERE org_id <> '00000000-0000-0000-0000-000000000001' AND kind = 'agent'
 GROUP BY org_id
UNION ALL
SELECT org_id, 'task_finished', min(finished_at)
  FROM runs
 WHERE org_id <> '00000000-0000-0000-0000-000000000001' AND kind = 'agent'
   AND status = 'succeeded' AND finished_at IS NOT NULL
 GROUP BY org_id;

-- The funnel, one row per org (not the default one). Read it with SQL; see HOSTED.md.
CREATE VIEW org_activation AS
SELECT o.id         AS org_id,
       o.slug,
       o.plan,
       o.created_at AS signed_up_at,
       min(m.at) FILTER (WHERE m.milestone = 'machine_connected') AS machine_connected_at,
       min(m.at) FILTER (WHERE m.milestone = 'task_started')      AS task_started_at,
       min(m.at) FILTER (WHERE m.milestone = 'task_finished')     AS task_finished_at
  FROM orgs o
  LEFT JOIN org_milestones m ON m.org_id = o.id
 WHERE o.id <> '00000000-0000-0000-0000-000000000001'
 GROUP BY o.id;
