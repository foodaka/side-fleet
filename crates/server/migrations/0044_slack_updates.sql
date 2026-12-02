-- Slack as a fourth kind of updates in chat: approval requests arrive in a channel with
-- Approve and Deny buttons. `notify_url` is the Slack app's incoming webhook and
-- `notify_secret` its signing secret, which checks the button presses Slack sends back.
-- 0019 added the CHECK inline, so Postgres named it api_tokens_notify_kind_check.
ALTER TABLE api_tokens DROP CONSTRAINT api_tokens_notify_kind_check;
ALTER TABLE api_tokens ADD CONSTRAINT api_tokens_notify_kind_check
    CHECK (notify_kind IN ('hermes', 'openclaw', 'webhook', 'slack'));
