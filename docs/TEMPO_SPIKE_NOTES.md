# Tempo Mainnet & OpenRouter Technical Spike Notes (PR 3)

> **Status:** `PENDING LIVE MAINNET RUN` — No live mainnet credentials were available during PR 3 authoring. Do **not** start PR 4 (`0052_budget_purchases.sql` or Tempo wallet/payment wiring) until all six questions below have been executed with real credentials and concrete wire-format evidence is recorded here.

## Purpose

Per the Budgets v2 plan, PR 3 eliminates every live protocol unknown before writing a single line of Tempo database schema or production payment code. This PR introduces **no schema migrations**, **no production runtime wiring**, and **no new crate dependencies**.

Deliverables:
- This runbook and evidence template: `docs/TEMPO_SPIKE_NOTES.md`
- Runnable `#[ignore]`d spike harness + offline unit tests: `crates/worker/tests/openrouter_tempo_spike.rs`

---

## Prerequisites & Safety Guardrails

1. **OpenRouter management key** — Provide via `OPENROUTER_MGMT_KEY_FILE=/path/to/openrouter-mgmt.key` (preferred, `0600`) or `OPENROUTER_MGMT_KEY=sk-or-v1-...`. The harness redacts keys in all printed output and never writes them to disk.
2. **No accidental spend** —
   - `spike_q1_openrouter_key_permissions` and `spike_q3_openrouter_402_challenge_probe` are **read-only / 402-quote probes only** and spend **$0.00**.
   - `spike_q2_key_limits_and_expiry` creates a temporary `$0.05` scoped key and verifies cleanup via `DELETE /api/v1/keys/{hash}` (with paginated name lookup fallback and retries); it only sends a tiny usage-reporting smoke completion if `TEMPO_SPIKE_TEST_MODEL` is explicitly set.
   - Live `$5.00` Tempo mainnet spend (Q3/Q4/Q5/Q6) requires explicit manual execution with a funded Tempo mainnet wallet and `TEMPO_SPIKE_STATUS_URL` for polling.
3. **HTTP hardening** — All spike HTTP requests disable redirects (`redirect::Policy::none()`) and strictly validate `202` `Location` URLs against `https://openrouter.ai/api/...` (rejecting foreign hosts, non-HTTPS, userinfo, ports, and raw or percent-encoded dot traversal segments) before polling.

## How to Run the Spike

### Offline unit tests (runs in normal CI)
```bash
cargo test -p sidefleet-worker --test openrouter_tempo_spike --locked
```

### Live probes (run each probe individually)
Run the non-destructive probes one at a time (do **not** run all `--ignored` tests at once unless `TEMPO_SPIKE_STATUS_URL` is also set):

```bash
# Q1: Key permissions probe ($0.00 — checks /credits, /keys, and unpaid POST /credits/purchases)
OPENROUTER_MGMT_KEY_FILE=~/.config/sidefleet/openrouter-mgmt.key \
  cargo test -p sidefleet-worker --test openrouter_tempo_spike --locked \
  spike_q1_openrouter_key_permissions -- --ignored --nocapture

# Q2: Scoped key expires_at & usage smoke probe (creates & revokes a $0.05 test key)
OPENROUTER_MGMT_KEY_FILE=~/.config/sidefleet/openrouter-mgmt.key \
  cargo test -p sidefleet-worker --test openrouter_tempo_spike --locked \
  spike_q2_key_limits_and_expiry -- --ignored --nocapture

# Q3 (quote only, $0.00): Capture two 402 WWW-Authenticate: Payment challenges with distinct Idempotency-Keys
OPENROUTER_MGMT_KEY_FILE=~/.config/sidefleet/openrouter-mgmt.key \
  cargo test -p sidefleet-worker --test openrouter_tempo_spike --locked \
  spike_q3_openrouter_402_challenge_probe -- --ignored --nocapture

# Q3/Q6 (settlement poll — run only after broadcasting a live $5.00 Tempo mainnet payment)
OPENROUTER_MGMT_KEY_FILE=~/.config/sidefleet/openrouter-mgmt.key \
TEMPO_SPIKE_STATUS_URL="https://openrouter.ai/api/v1/credits/purchases/<id>" \
  cargo test -p sidefleet-worker --test openrouter_tempo_spike --locked \
  spike_q3_q6_settlement_poll_probe -- --ignored --nocapture
```

Optional environment variables:
- `TEMPO_SPIKE_PURCHASE_URL`: override purchase probe URL (default: `https://openrouter.ai/api/v1/credits/purchases`, must stay on `https://openrouter.ai/api/...`).
- `TEMPO_SPIKE_AMOUNT_USD`: positive integer USD amount for the 402 quote probe (default: `5`, serialized as `"5.00"` in `credit_amount_usd`).
- `TEMPO_SPIKE_TEST_MODEL`: optional cheap OpenRouter model slug (e.g. `openai/gpt-4o-mini`) for a minimal completion usage-reporting smoke test in Q2.
- `TEMPO_SPIKE_STATUS_URL`: `202` `Location` URL returned after broadcasting a live `$5.00` Tempo mainnet payment.
- `TEMPO_SPIKE_POLL_TIMEOUT_SECS`: override settlement poll timeout (default: `1800` seconds = 30 minutes, polling every 10 seconds per OpenRouter guidance).

---

## Six Questions to Verify Before PR 4

### Q1 — OpenRouter Management Key Permissions
- **Question:** Can a single Custom management key hold both `billing:write` and `/api/v1/keys` provisioning, or must the worker support a separate provisioning key?
- **Harness test:** `spike_q1_openrouter_key_permissions`
- **Note:** OpenRouter documents that `403` on `POST /api/v1/credits/purchases` can also occur for workspace keys or accounts ineligible for credit purchases; record the exact error body alongside the status code.
- **Status:** `PENDING LIVE MAINNET RUN`
- **Recorded evidence:**
  - `GET /api/v1/credits` status: _TBD_
  - `GET /api/v1/keys` status: _TBD_
  - Unpaid `POST /api/v1/credits/purchases` (`{"credit_amount_usd": "5.00"}` + `Idempotency-Key`) status (`402` = `billing:write` accepted; `403` = denied): _TBD_
- **PR 4 impact:** Single key file (`openrouter-mgmt.key`) vs dual key files.

### Q2 — OpenRouter Key Limits, Expiry, Streaming Overshoot & BYOK Usage
- **Question:** Does `POST /api/v1/keys` accept `expires_at` (RFC 3339 with `Z` suffix)? What is actual in-flight overshoot when a streaming completion crosses `limit`? How does BYOK affect `GET /api/v1/keys/{hash}` `usage` (`include_byok_in_limit` and `byok_usage`)?
- **Harness test:** `spike_q2_key_limits_and_expiry` (tests `expires_at` and optional minimal usage-reporting smoke check).
- **Manual streaming overshoot & BYOK procedure:**
  1. Mint a temporary scoped key with a small cap (e.g. `limit: 0.01`) and run a streaming `POST /api/v1/chat/completions` (`"stream": true`) with a long output prompt until OpenRouter halts or completes; poll `GET /api/v1/keys/{hash}` until `usage` settles and record overshoot (`usage - limit`).
  2. On an account with BYOK configured, test a scoped key with `include_byok_in_limit: true` vs `false` and record `usage` vs `byok_usage` on `GET /api/v1/keys/{hash}`.
  3. Revoke the temporary key via `DELETE /api/v1/keys/{hash}`.
- **Status:** `PENDING LIVE MAINNET RUN`
- **Recorded evidence:**
  - `POST /api/v1/keys` with `expires_at` (`Z` suffix) HTTP status & echoed field: _TBD_
  - Observed streaming overshoot above cap (USD & %): _TBD_
  - BYOK `usage` / `byok_usage` / `include_byok_in_limit` behavior: _TBD_
- **PR 4 impact:** Whether `expires_at` can be relied on as defense-in-depth alongside worker orphan sweeping, and safety margin for worker ceilings.

### Q3 — Live `$5.00` Tempo Mainnet Purchase Wire Format & Latency
- **Question:** What is the exact `402` `WWW-Authenticate: Payment` header format, recommended single mainnet asset (`USDC.e` vs `OUSD`), exact 5% fee rounding, `202` body & `Location` URL format, and real settlement latency (`awaiting_payment` → `processing` → `credited`)?
- **Documented (not yet verified live):** OpenRouter's setup docs list `POST /api/v1/credits/purchases` with `{"credit_amount_usd": "5.00"}` and `Idempotency-Key`, `OUSD` as the default Tempo asset, statuses `awaiting_payment` / `processing` / `credited`, and polling roughly every 10s for up to 30 minutes.
- **Harness tests:** `spike_q3_openrouter_402_challenge_probe`, `spike_q3_q6_settlement_poll_probe`
- **Status:** `PENDING LIVE MAINNET RUN`
- **Recorded evidence:**
  - Raw `402` status & `WWW-Authenticate` header (redacted): _TBD_
  - Pinned mainnet asset chosen (`USDC.e` or `OUSD`) & token contract/decimals: _TBD_
  - Quoted amount for `$5.00` credit (compare against floor/half-up/ceil 5% fee): _TBD_
  - `202` response JSON & `Location` URL format: _TBD_
  - Observed settlement timestamps & total latency: _TBD_
- **PR 4 impact:** Finalizes `0052_budget_purchases.sql` column types, pinned `payment_asset` constant, exact fee formula, and polling timeout defaults.

### Q4 — Tempo `KeyAuthorization` Limit Semantics
- **Question:** Do Tempo protocol/gas fees count against the access key's token spend limit? If yes, what is the exact margin formula so the first payment never fails?
- **Procedure:**
  1. Authorize an ephemeral Tempo mainnet access key with a spend limit equal to the exact `402` quoted token amount (`5.25` for a `$5.00` credit purchase).
  2. Attempt the live `$5.00` broadcast; if it reverts or rejects for insufficient key allowance, re-test with a small fee margin and record the exact gas/protocol fee deducted on-chain.
- **Status:** `PENDING LIVE MAINNET RUN`
- **Recorded evidence:**
  - Access key limit configured vs amount charged + gas deducted: _TBD_
  - Margin formula (if gas counts against limit): _TBD_
- **PR 4 impact:** Exact `KeyAuthorization` spend limit passed during WebAuthn passkey authorization in `BudgetCard.svelte`.

### Q5 — `mpp` + `tempo-alloy` Capabilities & Pre-Broadcast WAL Extraction
- **Question:** Do `mpp` and `tempo-alloy` support Tempo mainnet chain ID, sending `X-Api-Key` alongside `Authorization: Payment ...`, and extracting deterministic `signed_tx_hash` + `sender_nonce` **before** HTTP broadcast for the crash-recovery WAL?
- **Procedure:**
  1. In a throwaway local branch or scratch crate (not committed to PR 3), add `mpp`, `tempo-alloy`, and `alloy` and inspect their APIs against the live `402` challenge captured in Q3.
  2. Verify mainnet chain ID configuration, attaching both `X-Api-Key` and `Authorization: Payment ...` on the purchase POST, and signing the Tempo tx before HTTP submission so `signed_tx_hash` and `sender_nonce` can be fsynced to the WAL prior to network broadcast.
- **Status:** `PENDING LIVE MAINNET RUN`
- **Recorded evidence:**
  - Crate versions tested (`mpp`, `tempo-alloy`, `alloy`): _TBD_
  - Mainnet chain ID support: _TBD_
  - Dual header (`X-Api-Key` + `Authorization: Payment`) support: _TBD_
  - Pre-broadcast `signed_tx_hash` + `sender_nonce` API: _TBD_
- **PR 4 impact:** Determines whether `mpp` can be used directly or needs a thin signing/WAL wrapper in `crates/worker/src/pay.rs`.

### Q6 — Tempo TIP-1011 Call Scopes on Mainnet
- **Question:** Are TIP-1011 call scopes active on Tempo mainnet, and is OpenRouter's deposit recipient static/scoping-compatible?
- **Documented (not yet verified live):** OpenRouter documents a separate deposit address per purchase, which implies the deposit recipient may not be static across purchases.
- **Procedure:**
  1. Run `spike_q3_openrouter_402_challenge_probe` (which issues two `402` quote requests with distinct `Idempotency-Key` values) and compare the decoded deposit recipient address(es).
  2. Verify via Tempo mainnet RPC/chain spec whether TIP-1011 call scopes are active and whether token-contract-level or recipient-level scoping is compatible with OpenRouter's per-purchase deposit address model.
- **Status:** `PENDING LIVE MAINNET RUN`
- **Recorded evidence:**
  - TIP-1011 active on Tempo mainnet (yes/no + tx/RPC evidence): _TBD_
  - OpenRouter deposit recipient address(es) across 2+ distinct `Idempotency-Key` `402` challenges: _TBD_
- **PR 4 impact:** Determines whether TIP-1011 call scopes are a hard PR 4 launch gate.

---

## PR 4 Go / No-Go Gate Checklist

Before opening PR 4 (`budgets-v2-pr4`):
- [ ] All 6 sections above populated with real mainnet evidence (no `TBD` entries left).
- [ ] Single pinned mainnet `payment_asset` selected and recorded in Q3.
- [ ] Exact 5% fee rounding rule verified against a real `402` quote.
- [ ] Pre-broadcast `signed_tx_hash` + `sender_nonce` extraction verified for WAL crash recovery (Q5).
- [ ] TIP-1011 call scope requirement decided (Q6).
