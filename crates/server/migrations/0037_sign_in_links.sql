-- One-time sign-in links for `sidefleet up` and `sidefleet open`: a token the page swaps
-- for the developer key once, within a minute. Only its SHA-256 is kept.
CREATE TABLE sign_in_links (
    token_hash  text PRIMARY KEY,
    created_at  timestamptz NOT NULL DEFAULT now(),
    expires_at  timestamptz NOT NULL,
    used_at     timestamptz
);
