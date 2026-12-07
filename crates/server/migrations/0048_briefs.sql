-- The brief file a task came from (root runs only): {path, title, sha256}.
ALTER TABLE runs ADD COLUMN brief jsonb;
CREATE INDEX runs_brief ON runs (org_id, repo, (brief->>'path')) WHERE brief IS NOT NULL;
