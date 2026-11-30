-- Inbox items that aren't tasks (a machine's agent whose sign-in expired, before any task
-- ran into it), marked seen by whoever dismissed them.
CREATE TABLE inbox_seen_items (
    viewer_id uuid NOT NULL,
    org_id    uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    item_id   uuid NOT NULL,
    seen_at   timestamptz NOT NULL,
    PRIMARY KEY (viewer_id, item_id)
);
