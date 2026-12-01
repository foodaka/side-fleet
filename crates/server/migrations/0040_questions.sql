-- Questions the agent asks the person on the page (Claude Code's AskUserQuestion). They
-- live with the approvals, so they expire, get cancelled when the run ends and reach the
-- worker the same way, but as kind 'question', with the answers given.
ALTER TABLE approvals DROP CONSTRAINT approvals_kind_check;
ALTER TABLE approvals ADD CONSTRAINT approvals_kind_check CHECK (kind IN ('ask', 'policy', 'question'));
ALTER TABLE approvals ADD COLUMN answers jsonb;
