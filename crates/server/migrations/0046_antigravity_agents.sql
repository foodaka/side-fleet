-- Antigravity (Google's `agy` CLI) is a fourth agent kind, discovered on machines like the others.
ALTER TABLE agents DROP CONSTRAINT agents_kind_check;
ALTER TABLE agents ADD CONSTRAINT agents_kind_check CHECK (kind IN ('claude', 'codex', 'opencode', 'antigravity', 'custom'));
