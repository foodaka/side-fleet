-- iPhones that asked to be notified, by their Apple push token. The browsers are in push_subscriptions.
CREATE TABLE push_phones (
    token      text PRIMARY KEY,
    viewer_id  uuid NOT NULL,
    -- A development build, which only Apple's sandbox can reach.
    sandbox    boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX push_phones_viewer_idx ON push_phones (viewer_id);
