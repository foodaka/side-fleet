-- An agent's owner named by hand, for a person without an account here (a single-user install
-- run with the developer key has no members). Set instead of owner_id, never with it.
ALTER TABLE agents ADD COLUMN owner_name text;
