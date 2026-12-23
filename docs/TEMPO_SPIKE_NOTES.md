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
   - `spike_q1_openrouter_key_permissions` and `spike_q3_openrouter_402_challenge_probe` are **read-only / 402-probe only** and spend **$0.00**.
   - `spike_q2_key_limits_and_expiry` creates a temporary `$0.05` scoped key and always revokes it via `DELETE /api/v1/keys/{hash}` before exiting; it only sends an inference request if `TEMPO_SPIKE_TEST_MODEL` is explicitly set.
   - Live `$5.00` Tempo mainnet spend (Q3/Q4/Q5/Q6) requires explicit manual execution with a funded Tempo mainnet wallet and `TEMPO_SPIKE_STATUS_URL` for polling.
3. **HTTP hardening** — All spike HTTP requests disable redirects (`redirect::Policy::none()`) and validate `202` `Location` URLs against `https://openrouter.ai/api/...` before polling.

## How to Run the Spike

### Offline unit tests (runs in normal CI)
```bash
cargo test -p sidefleet-worker --test openrouter_tempo_spike --locked
```

### Live non-destructive OpenRouter probes (Q1, Q2, Q3 402 challenge)
```bash
OPENROUTER_MGMT_KEY_FILE=~/.config/sidefleet/openrouter-mgmt.key \
  cargo test -p sidefleet-worker --test openrouter_tempo_spike --locked -- --ignored --nocapture
```

Optional environment variables:
- `TEMPO_SPIKE_PURCHASE_URL`: override purchase probe URL (default: `https://openrouter.ai/api/v1/credits/purchase`, must stay on `https://openrouter.ai/api/...`).
- `TEMPO_SPIKE_AMOUNT_USD`: integer USD amount for the 402 quote probe (default: `5`).
- `TEMPO_SPIKE_TEST_MODEL`: optional cheap OpenRouter model slug (e.g. `openai/gpt-4o-mini`) to test streaming overshoot in Q2.
- `TEMPO_SPIKE_STATUS_URL`: `202` `Location` URL returned after broadcasting a live `$5.00` Tempo mainnet payment, to time `awaiting_payment` → `processing` → `credited` in `spike_q3_q6_settlement_poll_probe`.

---

## Six Questions to Verify Before PR 4

### Q1 — OpenRouter Management Key Permissions
- **Question:** Can a single Custom management key hold both `billing:write` and `/api/v1/keys` provisioning, or must the worker support a separate provisioning key?
- **Harness test:** `spike_q1_openrouter_key_permissions`
- **Status:** `PENDING LIVE MAINNET RUN`
- **Recorded evidence:**
  - `GET /api/v1/credits` status: _TBD_
  - `GET /api/v1/keys` status: _TBD_
  - Unpaid `POST` purchase probe status (`402` = `billing:write` accepted; `403` = insufficient scope): _TBD_
- **PR 4 impact:** Single key file (`openrouter-mgmt.key`) vs dual key files.

### Q2 — OpenRouter Key Limits, Expiry & BYOK Usage
- **Question:** Does `POST /api/v1/keys` accept `expires_at`? What is actual in-flight overshoot when a streaming completion crosses `limit`? How does BYOK affect `GET /api/v1/keys/{hash}` `usage`?
- **Harness test:** `spike_q2_key_limits_and_expiry`
- **Status:** `PENDING LIVE MAINNET RUN`
- **Recorded evidence:**
  - `POST /api/v1/keys` with `expires_at` HTTP status & echoed field: _TBD_
  - Observed streaming overshoot above `$0.05` cap (USD & %): _TBD_
  - BYOK `usage` reporting behavior: _TBD_
- **PR 4 impact:** Whether `expires_at` can be relied on as defense-in-depth alongside worker orphan sweeping, and safety margin for worker ceilings.

### Q3 — Live `$5.00` Tempo Mainnet Purchase Wire Format & Latency
- **Question:** What is the exact `402` `WWW-Authenticate: Payment` header format, recommended single mainnet asset (`USDC.e` vs `OUSD`), exact 5% fee rounding, `202` body & `Location` URL format, and real settlement latency (`awaiting_payment` → `processing` → `credited`)?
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
- **Status:** `PENDING LIVE MAINNET RUN`
- **Recorded evidence:**
  - Access key limit configured vs amount charged + gas deducted: _TBD_
  - Margin formula (if gas counts against limit): _TBD_
- **PR 4 impact:** Exact `KeyAuthorization` spend limit passed during WebAuthn passkey authorization in `BudgetCard.svelte`.

### Q5 — `mpp` + `tempo-alloy` Capabilities & Pre-Broadcast WAL Extraction
- **Question:** Do `mpp` and `tempo-alloy` support Tempo mainnet chain ID, sending `X-Api-Key` alongside `Authorization: Payment ...`, and extracting deterministic `signed_tx_hash` + `sender_nonce` **before** HTTP broadcast for the crash-recovery WAL?
- **Status:** `PENDING LIVE MAINNET RUN`
- **Recorded evidence:**
  - Crate versions tested (`mpp`, `tempo-alloy`, `alloy`): _TBD_
  - Mainnet chain ID support: _TBD_
  - Dual header (`X-Api-Key` + `Authorization: Payment`) support: _TBD_
  - Pre-broadcast `signed_tx_hash` + `sender_nonce` API: _TBD_
- **PR 4 impact:** Determines whether `mpp` can be used directly or needs a thin signing/WAL wrapper in `crates/worker/src/pay.rs`.

### Q6 — Tempo TIP-1011 Call Scopes on Mainnet
- **Question:** Are TIP-1011 call scopes active on Tempo mainnet, and is OpenRouter's deposit recipient static/scoping-compatible?
- **Status:** `PENDING LIVE MAINNET RUN`
- **Recorded evidence:**
  - TIP-1011 active on Tempo mainnet (yes/no + tx/RPC evidence): _TBD_
  - OpenRouter deposit recipient address(es) across >=2 `402` challenges: _TBD_
- **PR 4 impact:** Determines whether TIP-1011 call scopes are a hard PR 4 launch gate.

---

## PR 4 Go / No-Go Gate Checklist

Before opening PR 4 (`budgets-v2-pr4`):
- [ ] All 6 sections above populated with real mainnet evidence (no `TBD` entries left).
- [ ] Single pinned mainnet `payment_asset` selected and recorded in Q3.
- [ ] Exact 5% fee rounding rule verified against a real `402` quote.
- [ ] Pre-broadcast `signed_tx_hash` + `sender_nonce` extraction verified for WAL crash recovery (Q5).
- [ ] TIP-1011 call scope requirement decided (Q6).
