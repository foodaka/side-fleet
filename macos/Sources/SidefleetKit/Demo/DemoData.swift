import Foundation

/// Made-up machines, repos and tasks. Nothing here is real.
enum DemoData {
    struct SeedRun {
        var json: [String: JSONValue]
        var events: [(kind: String, payload: JSONValue, at: Date)]
        var script: [DemoStep] = []
        var waitingOnApproval = false
    }

    static let me: JSONValue = [
        "user": ["id": "u-ada", "login": "ada", "email": .null],
        "orgs": [["id": "default", "name": "Acme", "slug": "acme", "plan": "pro", "role": "owner", "limits": .null]],
    ]

    static let tokens: [JSONValue] = [
        ["id": "t1", "name": "hetzner-vps", "prefix": "sfw_a1b2", "created_at": "2026-09-14T09:00:00Z", "revoked_at": .null, "last_used_at": "2026-11-07T07:20:00Z"],
    ]

    static let runDefaults: [String: JSONValue] = [
        "id": "demo", "task": "", "title": .null, "agent": "claude", "model": "sonnet", "effort": .null, "repo": "github.com/acme/storefront",
        "status": "queued", "worker_id": .null, "stop_requested": false, "created_at": "2026-11-07T07:00:00Z", "started_at": .null,
        "finished_at": .null, "result": .null, "parent_id": .null, "session_id": .null, "resume_session_id": .null,
        "pinned_worker_id": .null, "permission_mode": "acceptEdits", "isolation": "worktree", "failover": false, "moved_from": .null,
        "resume_from_branch": .null, "images": [], "kind": "agent", "restore_to": .null, "forked_from": .null, "fork_commit": .null,
        "archived_at": .null, "snoozed_until": .null, "pinned_at": .null, "pr": .null, "created_by": "u-ada", "room_id": .null, "context": .null, "start_at": .null,
    ]

    private static func iso(_ d: Date) -> JSONValue { .string(Timestamp.format(d)) }

    static func workers(now: Date) -> [JSONValue] {
        // Storefront and the CLI had commits this month; the docs haven't for a while.
        func lastCommit(_ repo: String) -> JSONValue {
            switch repo {
            case "acme/storefront": iso(now.addingTimeInterval(-3 * 3600))
            case "acme/cli": iso(now.addingTimeInterval(-6 * 86_400))
            default: iso(now.addingTimeInterval(-45 * 86_400))
            }
        }
        func worker(_ id: String, _ name: String, os: String, cores: Int, cpu: Double, memUsed: Double, memTotal: Double, diskFree: Double, diskTotal: Double, up: Int, parallel: Int, online: Bool, agents: JSONValue, repos: [String], seen: Date) -> JSONValue {
            [
                "id": .string(id), "display_name": .string(name), "online": .bool(online), "update_requested": false, "outdated": false,
                "last_heartbeat_at": iso(seen), "limited_until": .object([:]), "owner": .null, "mine": true, "guest": false,
                "capabilities": [
                    "hostname": .string(id + ".local"), "os": .string(os), "version": "0.1.0 (2026-11-06 9fa511c59)", "agents": agents,
                    "repos": .array(repos.map { ["name": .string(String($0.split(separator: "/").last ?? "")), "path": .string("/home/dev/" + $0), "id": .string("github.com/" + $0), "last_commit_at": lastCommit($0)] }),
                    "system": ["cpu_cores": .number(Double(cores)), "cpu_percent": .number(cpu), "load_avg_1m": 1.2, "mem_total_mb": .number(memTotal * 1024), "mem_used_mb": .number(memUsed * 1024), "disk_total_gb": .number(diskTotal), "disk_free_gb": .number(diskFree), "uptime_secs": .number(Double(up))],
                    "slots": ["parallel": .number(Double(parallel)), "active": 0],
                    // The MacBook runs an older build, which can't clean up its worktrees.
                    "can_clean_worktrees": .bool(id != "macbook-pro"),
                    "can_manage_prs": .bool(id != "macbook-pro"),
                    "new_repos_root": id == "macbook-pro" ? .null : .string("/home/dev/code"),
                    "can_sign_in": .bool(id != "macbook-pro"),
                    "can_keep_signed_in": .bool(id != "macbook-pro"),
                    // The Mac mini runs Claude Code with a one-year sign-in Ada saved a few weeks ago.
                    "claude_token": id == "mac-mini" ? ["saved_at": iso(now.addingTimeInterval(-40 * 86_400)), "by": "ada", "removable": true] : .null,
                    // Claude Code's sign-in on the VPS expired: it takes no Claude Code tasks.
                    "signed_out": id == "hetzner-vps"
                        ? [["agent": "claude", "since": iso(now.addingTimeInterval(-6 * 60)), "message": "Failed to authenticate: OAuth session expired and could not be refreshed"]]
                        : [],
                ],
            ]
        }
        // What each alias runs, as a worker reads it from Claude Code: the picker's versions come from here.
        let claude: JSONValue = ["version": "2.4.1", "signed_in": true, "models": ["sonnet": "claude-sonnet-5-5", "opus": "claude-opus-5-5", "fable": "claude-fable-5-2", "haiku": "claude-haiku-5-5"]]
        let codex: JSONValue = ["version": "0.61.0", "signed_in": true, "models": ["gpt-6-luna", "gpt-6-luna-mini"]]
        let opencodeModels: [JSONValue] = [
            "anthropic/claude-haiku-5-5", "anthropic/claude-sonnet-5-5", "deepseek/deepseek-v4", "deepseek/deepseek-v4-flash",
            "google/gemini-3-flash", "google/gemini-3-pro", "meta-llama/llama-5-70b", "mistralai/devstral-2",
            "moonshotai/kimi-k2", "moonshotai/kimi-k2-thinking", "openrouter/deepseek/deepseek-v4-free", "qwen/qwen3-coder-plus",
            "qwen/qwen3-coder-flash", "x-ai/grok-5-fast",
        ]
        let opencode: JSONValue = ["version": "0.9.2", "models": .array(opencodeModels), "models_total": .number(Double(opencodeModels.count))]
        // Google's Antigravity CLI, signed in with a Google AI plan: its model ids carry the effort.
        let antigravity: JSONValue = ["version": "1.5.20", "signed_in": true, "models": [
            "gemini-4-neon-high", "gemini-4-neon-medium", "gemini-4-neon-low", "gemini-4-carbon-high", "gemini-3.8-flash-high", "gemini-3.8-flash-medium",
        ]]
        return [
            worker("hetzner-vps", "Hetzner VPS", os: "linux", cores: 8, cpu: 63, memUsed: 14.9, memTotal: 16, diskFree: 151, diskTotal: 320, up: 864_000, parallel: 2, online: true, agents: ["claude": claude, "opencode": opencode, "antigravity": antigravity], repos: ["acme/storefront", "acme/cli"], seen: now),
            worker("mac-mini", "Mac mini", os: "macos", cores: 10, cpu: 18, memUsed: 13.8, memTotal: 32, diskFree: 412, diskTotal: 1000, up: 864_000, parallel: 3, online: true, agents: ["claude": claude, "codex": codex], repos: ["acme/storefront", "acme/cli", "acme/docs"], seen: now),
            worker("macbook-pro", "MacBook Pro", os: "macos", cores: 12, cpu: 4, memUsed: 11.7, memTotal: 36, diskFree: 300, diskTotal: 1000, up: 259_200, parallel: 2, online: false, agents: ["claude": claude, "codex": codex], repos: ["acme/storefront", "acme/cli", "acme/docs"], seen: now.addingTimeInterval(-3 * 3600)),
        ]
    }

    /// A machine's skills and slash commands, `repo`'s own first, as `/v1/workers/{id}/commands` lists them.
    static func slashCommands(repo: String) -> JSONValue {
        var list: [JSONValue] = []
        if repo.hasSuffix("storefront") {
            list += [
                ["name": "deploy", "description": "Build the storefront and deploy it to staging or production", "argument_hint": "[env]"],
                ["name": "fix-flaky", "description": "Reproduce a flaky test until it fails, then fix it"],
            ]
        }
        list += [
            ["name": "review", "description": "Review the current branch's diff for bugs before it lands"],
            ["name": "ship", "description": "Run the tests, push the branch and open a pull request"],
            ["name": "qa", "description": "Click through the web app, file what breaks and fix it"],
            ["name": "investigate", "description": "Find the root cause of a bug before changing any code"],
            ["name": "release-notes", "description": "Write release notes from the commits since the last tag", "argument_hint": "[tag]"],
            ["name": "simplify", "description": "Review changed code for reuse and simplification, then apply the fixes", "argument_hint": "[<target>]"],
            ["name": "security-review", "description": "Complete a security review of the pending changes on the current branch"],
            ["name": "init", "description": "Initialize a new CLAUDE.md file with codebase documentation"],
            ["name": "compact", "description": "Free up context by summarizing the conversation so far", "argument_hint": "<optional custom summarization instructions>"],
            ["name": "usage", "description": "Show session cost, plan usage, and what's contributing to your limits"],
        ]
        return .array(list)
    }

    /// Icons set on two of the three repos: an emoji and a letter on a colour picked by hand. The CLI keeps its default.
    static func projectIcons(now: Date) -> [String: JSONValue] {
        [
            "github.com/acme/storefront": ["repo": "github.com/acme/storefront", "kind": "emoji", "value": "🚀", "updated_at": iso(now.addingTimeInterval(-86400 * 3))],
            "github.com/acme/docs": ["repo": "github.com/acme/docs", "kind": "letter", "value": "#22a06b", "updated_at": iso(now.addingTimeInterval(-86400 * 2))],
        ]
    }

    /// A first message of a few paragraphs, so its thread has a written topic.
    static let checkoutTask = """
    The checkout e2e test is flaky on CI. Find out why and fix it.

    It fails maybe one run in five, always on the Pay button step, and I have never seen it fail on my laptop. \
    The last three failures were all on the big runner. Please don't just add a longer timeout: if the page is \
    really not ready, I want the test to wait for the right thing.
    """

    static func inbox(now: Date) -> [JSONValue] {
        [
            ["id": "demo-checkout", "run_id": "demo-checkout", "title": "Fix the flaky checkout test", "repo": "github.com/acme/storefront", "agent": "claude", "reason": "finished", "label": "Finished, waiting for a reply", "since": iso(now.addingTimeInterval(-35 * 60))],
            ["id": "demo-stripe", "run_id": "demo-stripe", "title": "Upgrade Stripe SDK to v18 and fix the breaking changes", "repo": "github.com/acme/storefront", "agent": "claude", "reason": "failed", "label": "Failed", "since": iso(now.addingTimeInterval(-3600))],
            ["id": "demo-signin", "run_id": "demo-signin", "title": "Rotate the webhook signing secret and update the docs", "repo": "github.com/acme/storefront", "agent": "claude",
             "reason": "signed_out", "label": "Waiting: its agent is signed out",
             "detail": "Claude Code on Hetzner VPS is signed out. Run `claude auth login` on Hetzner VPS, then it picks tasks up again.",
             "sign_in": ["worker_id": "hetzner-vps", "machine": "Hetzner VPS", "agent": "claude"], "since": iso(now.addingTimeInterval(-6 * 60))],
        ]
    }

    private static func run(_ id: String, _ task: String, status: String, created: Date, started: Date? = nil, finished: Date? = nil, worker: String? = nil, repo: String = "github.com/acme/storefront", model: String = "opus", agent: String = "claude", perm: String = "acceptEdits", session: String? = "demo-session", extra: [String: JSONValue] = [:]) -> [String: JSONValue] {
        var j = runDefaults
        j["id"] = .string(id)
        j["task"] = .string(task)
        j["status"] = .string(status)
        j["created_at"] = iso(created)
        j["started_at"] = started.map(iso) ?? .null
        j["finished_at"] = finished.map(iso) ?? .null
        j["worker_id"] = worker.map { .string($0) } ?? .null
        j["repo"] = .string(repo)
        j["model"] = .string(model)
        j["agent"] = .string(agent)
        j["permission_mode"] = .string(perm)
        j["session_id"] = session.map { .string($0) } ?? .null
        for (k, v) in extra { j[k] = v }
        return j
    }

    private static func diffFile(_ path: String, status: String = "modified", add: Int, del: Int, patch: String?, omitted: String? = nil, text: String? = nil) -> JSONValue {
        var f: [String: JSONValue] = ["path": .string(path), "old_path": .null, "status": .string(status), "additions": .number(Double(add)), "deletions": .number(Double(del)), "patch": patch.map { .string($0) } ?? .null, "omitted": omitted.map { .string($0) } ?? .null]
        if let text { f["text"] = .string(text) }
        return .object(f)
    }

    /// An edited markdown file, with its whole new text as the worker sends it, so the review can show it formatted.
    static let checkoutDocPatch = [
        "@@ -2,9 +2,11 @@",
        " ",
        " ## Paying",
        " ",
        "-The Pay button charges the saved card. It is disabled while a charge is in flight.",
        "+The Pay button charges the saved card. It is disabled while a charge is in flight, and while the tax quote is still loading.",
        " ",
        " ## Testing",
        " ",
        " - `pnpm test:e2e checkout` runs the checkout flow against the mock tax service.",
        "-- The suite waits a fixed 500 ms for the tax quote before tapping Pay.",
        "+- The suite waits for the Pay button to be enabled, not for a fixed time, so a slow tax quote can't make it flaky.",
        "+",
        "+> If the mock tax service is down, the suite fails at the first step with a clear message.",
    ].joined(separator: "\n") + "\n"
    static let checkoutDocText = [
        "# Checkout",
        "",
        "## Paying",
        "",
        "The Pay button charges the saved card. It is disabled while a charge is in flight, and while the tax quote is still loading.",
        "",
        "## Testing",
        "",
        "- `pnpm test:e2e checkout` runs the checkout flow against the mock tax service.",
        "- The suite waits for the Pay button to be enabled, not for a fixed time, so a slow tax quote can't make it flaky.",
        "",
        "> If the mock tax service is down, the suite fails at the first step with a clear message.",
    ].joined(separator: "\n") + "\n"

    static let checkoutPatch = """
    @@ -18,11 +18,18 @@ export function PayButton({ cart, onPay }: Props) {
       const quote = useTaxQuote(cart);
       const [submitting, setSubmitting] = useState(false);

    -  const disabled = submitting;
    +  // The total isn't known until the quote arrives, so paying has to wait for it.
    +  const pending = quote.status === 'pending';
    +  const disabled = submitting || pending;

       return (
    -    <button className="pay" disabled={disabled} onClick={() => onPay(cart)}>
    -      Pay {formatMoney(cart.total)}
    +    <button className="pay" disabled={disabled} aria-busy={pending} onClick={() => onPay(cart)}>
    +      {pending ? <Spinner size={14} /> : null}
    +      Pay {formatMoney(quote.total ?? cart.total)}
         </button>
       );
     }
    """

    static let specPatch = """
    @@ -41,14 +41,13 @@ test.describe('checkout', () => {
       test('pays with a saved card', async ({ page }) => {
         await page.goto('/checkout');
    -    await page.route('**/tax/quote', async (route) => {
    -      await new Promise((r) => setTimeout(r, 200));
    -      await route.fulfill({ json: { total: 4200 } });
    -    });
    +    const quote = page.waitForResponse('**/tax/quote');
         await page.getByLabel('Card').fill('4242 4242 4242 4242');
    -    await page.waitForTimeout(250);
    +    await quote;
         await page.getByRole('button', { name: /pay/i }).click();
         await expect(page.getByText('Thanks for your order')).toBeVisible();
       });
     });
    """

    /// Pages agents showed (`show_html`), by id, as `GET /v1/pages/:id` serves them.
    static let pages: [String: String] = ["page-contrast": contrastPage]

    /// What a thread's agent calls it when asked again: written for a few threads, else the first
    /// words of its message.
    static func newTitle(thread: String, task: String, current: String) -> String {
        let written = [
            "demo-checkout": "Stop the checkout test racing the cart",
            "demo-stripe": "Move payments to Stripe SDK v18",
            "demo-json": "JSON output for the export command",
            "demo-tax": "Find where shipping tax is computed",
        ]
        if let t = written[thread], t != current { return t }
        let first = task.split(whereSeparator: \.isNewline).first.map(String.init) ?? task
        let words = first.split(separator: " ").prefix(6).joined(separator: " ").trimmingCharacters(in: CharacterSet(charactersIn: ".?!"))
        return words == current || words.isEmpty ? "Follow-up on \(words.isEmpty ? "this thread" : words.lowercased())" : words
    }

    private static let contrastPage = #"""
<!doctype html>
<html><head><meta charset="utf-8"><title>Product cards: contrast</title>
<style>
  body { margin: 0; font: 15px/1.5 -apple-system, system-ui, sans-serif; background: #f6f5f1; color: #1d1b16; }
  main { max-width: 880px; margin: 0 auto; padding: 28px 24px 36px; }
  h1 { font-size: 22px; margin: 0 0 4px; }
  p.lede { margin: 0 0 22px; color: #5b574d; }
  .row { display: grid; grid-template-columns: repeat(auto-fit, minmax(240px, 1fr)); gap: 18px; }
  .col h2 { font-size: 13px; text-transform: uppercase; letter-spacing: .06em; color: #5b574d; margin: 0 0 10px; }
  .card { border-radius: 14px; padding: 16px; background: #fff; box-shadow: 0 1px 2px rgba(0,0,0,.06), 0 6px 20px rgba(0,0,0,.05); }
  .swatch { height: 120px; border-radius: 10px; margin-bottom: 12px; background: linear-gradient(135deg, #f3c98b, #e07a5f); }
  .name { font-weight: 600; }
  .price { font-size: 20px; font-weight: 700; margin-top: 4px; }
  .old .meta { color: #b9b4a8; } .old .tag { background: #f2efe8; color: #c8c2b4; }
  .new .meta { color: #5b574d; } .new .tag { background: #1d1b16; color: #fff; }
  .tag { display: inline-block; font-size: 12px; font-weight: 600; padding: 2px 8px; border-radius: 99px; margin-top: 8px; }
  .ratio { margin-top: 10px; font-size: 13px; font-weight: 600; }
  .bad { color: #b42318; } .good { color: #067647; }
</style></head>
<body><main>
  <h1>Product cards: contrast</h1>
  <p class="lede">The grey text on the cards was 1.9:1 against white. It's now 7.1:1, past WCAG AA's 4.5:1.</p>
  <div class="row">
    <div class="col old"><h2>Before</h2><div class="card"><div class="swatch"></div><div class="name">Linen throw</div><div class="meta">Oatmeal · 130 × 170 cm</div><div class="price">$68</div><span class="tag">Back in stock</span><div class="ratio bad">1.9:1 · fails AA</div></div></div>
    <div class="col new"><h2>After</h2><div class="card"><div class="swatch"></div><div class="name">Linen throw</div><div class="meta">Oatmeal · 130 × 170 cm</div><div class="price">$68</div><span class="tag">Back in stock</span><div class="ratio good">7.1:1 · passes AA</div></div></div>
  </div>
</main></body></html>
"""#

    static func threads(now: Date) -> [[SeedRun]] {
        func ago(_ minutes: Double) -> Date { now.addingTimeInterval(-minutes * 60) }
        var out: [[SeedRun]] = []

        // Running, and streaming as you watch.
        let guideStart = ago(5.8)
        out.append([SeedRun(
            json: run("demo-guide", "Write a migration guide for the v3 API", status: "running", created: guideStart, started: guideStart, worker: "mac-mini", repo: "github.com/acme/docs", model: "sonnet", extra: ["effort": "high"]),
            events: [
                ("status", ["status": "running", "worker_id": "mac-mini"], guideStart),
                ("workspace", ["mode": "worktree", "branch": "sidefleet/9c2e41d0", "from": ["ref": "origin/main", "commit": "a41f09c27b"]], guideStart),
                ("started", ["command": "claude -p <task> --output-format stream-json --verbose --model sonnet --permission-mode acceptEdits"], guideStart),
                ("agent_init", ["model": "claude-sonnet-5-5", "session_id": "demo-session-guide"], guideStart),
                ("assistant_text", ["text": "I'll start from what actually changed between v2 and v3, so the guide covers real breaks rather than the changelog's summary."], ago(5.6)),
                ("tool_use", ["id": "g1", "name": "Grep", "summary": "deprecated|removed in docs/changelog"], ago(5.5)),
                ("tool_result", ["tool_use_id": "g1", "content": "docs/changelog/3.0.md:12: `Client.fetch` removed\ndocs/changelog/3.0.md:18: pagination is cursor-based", "is_error": false], ago(5.4)),
                ("tool_use", ["id": "g2", "name": "Read", "summary": "docs/changelog/3.0.md"], ago(5.3)),
                ("tool_result", ["tool_use_id": "g2", "content": "# 3.0\n\nFour breaking changes…", "is_error": false], ago(5.2)),
                ("assistant_text", ["text": "There are four breaking changes. Pagination is the one that bites hardest:\n\n- **Pagination** moved from `page` to opaque cursors\n- `Client.fetch` is gone; use `client.items.list()`\n- Errors are now typed, not strings\n- Timestamps are always UTC"], ago(4.9)),
                ("tool_use", ["id": "g3", "name": "Write", "summary": "docs/guides/migrate-to-v3.md"], ago(3.1)),
                ("tool_result", ["tool_use_id": "g3", "content": "Wrote 148 lines", "is_error": false], ago(3)),
            ],
            script: liveWriting())])

        // Waiting on you: a tool call to approve.
        let rateStart = ago(8.5)
        out.append([SeedRun(
            json: run("demo-rate", "Add rate limiting to the public webhook endpoint", status: "running", created: rateStart, started: rateStart, worker: "hetzner-vps", perm: "ask"),
            events: [
                ("status", ["status": "running", "worker_id": "hetzner-vps"], rateStart),
                ("workspace", ["mode": "worktree", "branch": "sidefleet/71ab03fe", "from": ["ref": "origin/main", "commit": "e03b19d4c1"]], rateStart),
                ("agent_init", ["model": "claude-opus-5-5", "session_id": "demo-session-rate"], rateStart),
                ("assistant_text", ["text": "A token bucket per signing secret fits here: webhooks arrive in bursts, and a fixed window would drop the legitimate ones."], ago(8.2)),
                ("tool_use", ["id": "r1", "name": "Read", "summary": "src/routes/webhooks.ts"], ago(8.1)),
                ("tool_result", ["tool_use_id": "r1", "content": "export async function POST(req) { … }", "is_error": false], ago(8)),
                ("tool_use", ["id": "r2", "name": "Edit", "summary": "src/routes/webhooks.ts"], ago(7)),
                ("tool_result", ["tool_use_id": "r2", "content": "Applied 1 edit", "is_error": false], ago(6.9)),
                ("assistant_text", ["text": "The limiter is in place. I'd like to run the webhook tests to check that bursts within the limit still get through."], ago(1)),
                ("approval_requested", ["id": "approval-1", "tool_name": "Bash", "summary": "pnpm test src/routes/webhooks.test.ts", "input": ["command": "pnpm test src/routes/webhooks.test.ts", "description": "Run the webhook tests"], "status": "pending", "expires_at": iso(now.addingTimeInterval(14 * 60))], ago(0.6)),
            ],
            waitingOnApproval: true)])

        // A policy at work: a push to main blocked, then a query on production held for your OK.
        let ledgerStart = ago(4)
        out.append([SeedRun(
            json: run("demo-ledger", "Backfill the ledger batches after the schema change", status: "running", created: ledgerStart, started: ledgerStart, worker: "mac-mini"),
            events: [
                ("status", ["status": "running", "worker_id": "mac-mini"], ledgerStart),
                ("workspace", ["mode": "worktree", "branch": "sidefleet/3b9d0a12", "from": ["ref": "origin/main", "commit": "e03b19d4c1"]], ledgerStart),
                ("agent_init", ["model": "claude-opus-5-5", "session_id": "demo-session-ledger"], ledgerStart),
                ("assistant_text", ["text": "The migration is written. I'll push it so CI runs it against a copy of the schema."], ago(3.6)),
                ("tool_use", ["id": "l1", "name": "Bash", "summary": "git push origin main"], ago(3.5)),
                ("policy_denied", ["tool_name": "Bash", "tool_use_id": "l1", "command": "git push origin main", "policy": ["id": "pol-push", "name": "Push to protected branches"],
                                   "reason": "Sidefleet's \"Push to protected branches\" rule blocked this: pushing to main isn't allowed; open a pull request instead.",
                                   "guidance": "Pushing to main isn't allowed; open a pull request instead."], ago(3.5)),
                ("tool_result", ["tool_use_id": "l1", "content": "Sidefleet's \"Push to protected branches\" rule blocked this: pushing to main isn't allowed; open a pull request instead.", "is_error": true], ago(3.5)),
                ("assistant_text", ["text": "Main is protected, so I'll leave the push for the pull request. Before writing the backfill I need to know how many rows have no batch."], ago(2)),
                ("approval_requested", ["id": "approval-ledger", "kind": "policy", "tool_name": "Bash", "summary": "psql \"$PROD_DB\" -c \"select count(*) from ledger_entries where batch_id is null\"",
                                        "command": "psql \"$PROD_DB\" -c \"select count(*) from ledger_entries where batch_id is null\"",
                                        "input": ["command": "psql \"$PROD_DB\" -c \"select count(*) from ledger_entries where batch_id is null\"", "description": "Count rows without a batch"],
                                        "policy": ["id": "pol-prod", "name": "Production data access"], "digest": "sha256:7f3a19c2e4b8d0a5c91e",
                                        "guidance": "It reads the production database, so someone has to approve it here first.",
                                        "status": "pending", "expires_at": iso(now.addingTimeInterval(28 * 60))], ago(1.8)),
            ],
            waitingOnApproval: true)])

        // Back in the queue: Claude Code's sign-in on the VPS expired as it started.
        let signinAt = ago(6.2)
        out.append([SeedRun(
            json: run("demo-signin", "Rotate the webhook signing secret and update the docs", status: "queued", created: signinAt, session: nil, extra: ["pinned_worker_id": "hetzner-vps"]),
            events: [
                ("status", ["status": "running", "worker_id": "hetzner-vps"], signinAt),
                ("status", ["status": "queued", "reason": "signed out", "agent": "claude", "worker_id": "hetzner-vps", "machine": "Hetzner VPS",
                            "message": "Failed to authenticate: OAuth session expired and could not be refreshed", "elsewhere": false,
                            "note": "Claude Code is signed out on Hetzner VPS, and no other machine can take it. It waits until Claude Code is signed in again."], ago(6)),
            ])])

        // Scheduled for later.
        let tomorrow = Calendar.current.date(byAdding: .day, value: 1, to: Calendar.current.date(bySettingHour: 7, minute: 0, second: 0, of: now) ?? now) ?? now
        out.append([SeedRun(
            json: run("demo-audit", "Audit dependencies and open a PR for anything with a known vulnerability", status: "queued", created: ago(40), session: nil, extra: ["start_at": iso(tomorrow)]),
            events: [("status", ["status": "queued"], ago(40))])])

        // A read-only answer.
        let taxAt = ago(26)
        out.append([SeedRun(
            json: run("demo-tax", "Where do we compute shipping tax?", status: "succeeded", created: taxAt, started: taxAt, finished: ago(23), worker: "mac-mini", model: "haiku", perm: "plan", extra: ["forked_from": "demo-checkout"]),
            events: [
                ("status", ["status": "running", "worker_id": "mac-mini"], taxAt),
                ("workspace", ["mode": "worktree", "branch": "sidefleet/52d7e8b3", "from": ["ref": "origin/main", "commit": "e03b19d4c1"]], taxAt),
                ("agent_init", ["model": "claude-haiku-5-5", "session_id": "demo-session-tax"], taxAt),
                ("tool_use", ["id": "t1", "name": "Grep", "summary": "shippingTax"], ago(25.8)),
                ("tool_result", ["tool_use_id": "t1", "content": "src/lib/tax/quote.ts:88\nsrc/lib/tax/rates.ts:14", "is_error": false], ago(25.7)),
                ("assistant_text", ["text": "In `src/lib/tax/quote.ts`, in `quoteOrder()` at line 88. It adds shipping to the taxable base only for destinations in `TAXES_SHIPPING` (`rates.ts:14`), so the same order can differ by state."], ago(24)),
                ("result", ["subtype": "success", "is_error": false, "result": "", "duration_ms": 182_400, "num_turns": 3, "total_cost_usd": 0.0212, "session_id": "demo-session-tax", "context": ["used": 18_400, "limit": 200_000]], ago(23)),
                ("status", ["status": "succeeded"], ago(23)),
            ])])

        // The full story: narration, tools, changes, ready for a pull request.
        let checkoutAt = ago(42.2)
        let checkoutDiff: JSONValue = [
            "files": [
                diffFile("src/lib/checkout/PayButton.tsx", add: 6, del: 3, patch: checkoutPatch),
                diffFile("tests/e2e/checkout.spec.ts", add: 2, del: 5, patch: specPatch),
                diffFile("docs/checkout.md", add: 4, del: 2, patch: checkoutDocPatch, text: checkoutDocText),
            ],
            "file_count": 3, "additions": 12, "deletions": 10,
        ]
        out.append([SeedRun(
            json: run("demo-checkout", checkoutTask, status: "succeeded", created: checkoutAt, started: checkoutAt, finished: ago(35), worker: "hetzner-vps", extra: ["effort": "high"]),
            events: [
                ("status", ["status": "running", "worker_id": "hetzner-vps"], checkoutAt),
                ("workspace", ["mode": "worktree", "branch": "sidefleet/4e61fe7e", "from": ["ref": "origin/main", "commit": "e03b19d4c1"]], checkoutAt),
                ("started", ["command": "claude -p <task> --output-format stream-json --verbose --model opus --effort high --permission-mode acceptEdits"], checkoutAt),
                ("agent_init", ["model": "claude-opus-5-5", "session_id": "demo-session-checkout"], checkoutAt),
                ("snapshot", ["before": "aaaaaaa", "after": "aaaaaaa"], checkoutAt),
                ("assistant_text", ["text": "I'll run the checkout spec a few times to reproduce the flake before changing anything."], ago(42)),
                ("tool_use", ["id": "c1", "name": "Bash", "summary": "pnpm playwright test checkout --repeat-each=20"], ago(41.9)),
                ("tool_result", ["tool_use_id": "c1", "content": "Running 20 tests using 4 workers\n  4 failed\n  16 passed (1.2m)\n\n  Timed out waiting for getByRole('button', { name: /pay/i }) to be enabled", "is_error": false], ago(40.7)),
                ("assistant_text", ["text": "It fails about one run in five, always waiting for the Pay button. The button is enabled only after the tax quote resolves, and the test mocks that request with a fixed 200 ms delay that sometimes lands after the card form re-renders."], ago(40.4)),
                ("tool_use", ["id": "c2", "name": "Read", "summary": "src/lib/checkout/PayButton.tsx"], ago(40.2)),
                ("tool_result", ["tool_use_id": "c2", "content": "export function PayButton({ cart, onPay }: Props) { … }", "is_error": false], ago(40.1)),
                ("tool_use", ["id": "c3", "name": "Edit", "summary": "tests/e2e/checkout.spec.ts"], ago(39.5)),
                ("tool_result", ["tool_use_id": "c3", "content": "Applied 2 edits", "is_error": false], ago(39.4)),
                ("tool_use", ["id": "c4", "name": "Bash", "summary": "pnpm playwright test checkout --repeat-each=20"], ago(39.3)),
                ("tool_result", ["tool_use_id": "c4", "content": "Running 20 tests using 4 workers\n  20 passed (1.1m)", "is_error": false], ago(38.2)),
                ("assistant_text", ["text": "20/20 passes after waiting for the tax response instead of a timer. The component also let you click Pay while the quote was pending, so real users could hit the same race."], ago(38)),
                ("tool_use", ["id": "c5", "name": "Edit", "summary": "src/lib/checkout/PayButton.tsx"], ago(37)),
                ("tool_result", ["tool_use_id": "c5", "content": "Applied 1 edit", "is_error": false], ago(36.9)),
                ("assistant_text", ["text": "Pay is now disabled with a spinner until the tax quote arrives, and the test waits for the response instead of sleeping. 50/50 local runs pass."], ago(35.2)),
                ("diff", ["turn": checkoutDiff], ago(35.1)),
                ("snapshot", ["before": "aaaaaaa", "after": "bbbbbbb"], ago(35.1)),
                ("result", ["subtype": "success", "is_error": false, "result": "", "duration_ms": 431_000, "num_turns": 18, "total_cost_usd": 1.12, "session_id": "demo-session-checkout", "context": ["used": 412_000, "limit": 1_000_000]], ago(35)),
                ("status", ["status": "succeeded"], ago(35)),
            ])])

        // A failure.
        let stripeAt = ago(70)
        out.append([SeedRun(
            json: run("demo-stripe", "Upgrade Stripe SDK to v18 and fix the breaking changes", status: "failed", created: stripeAt, started: stripeAt, finished: ago(60), worker: "mac-mini"),
            events: [
                ("status", ["status": "running", "worker_id": "mac-mini"], stripeAt),
                ("workspace", ["mode": "worktree", "branch": "sidefleet/c7f09e12", "from": ["ref": "origin/main", "commit": "e03b19d4c1"]], stripeAt),
                ("agent_init", ["model": "claude-opus-5-5", "session_id": "demo-session-stripe"], stripeAt),
                ("tool_use", ["id": "s1", "name": "Bash", "summary": "pnpm add stripe@18"], ago(69)),
                ("tool_result", ["tool_use_id": "s1", "content": "ERR_PNPM_FETCH_403 GET https://registry.example.com/stripe: Forbidden\n\nYour authentication token is missing or expired.", "is_error": true], ago(68.9)),
                ("assistant_text", ["text": "The registry refused the install, so I can't upgrade from this machine. Its npm token looks expired."], ago(61)),
                ("result", ["subtype": "error_during_execution", "is_error": true, "result": "", "duration_ms": 600_000, "num_turns": 4, "total_cost_usd": 0.31, "session_id": "demo-session-stripe"], ago(60)),
                ("status", ["status": "failed", "reason": "the agent exited with an error"], ago(60)),
            ])])

        // Its machine restarted before the agent got going: no session, so a reply starts a new one.
        let restartAt = ago(50)
        out.append([SeedRun(
            json: run("demo-restart", "Add a dark mode toggle to the account settings page", status: "failed", created: restartAt, started: restartAt, finished: ago(49.8), worker: "hetzner-vps", session: nil),
            events: [
                ("status", ["status": "running", "worker_id": "hetzner-vps"], restartAt),
                ("workspace", ["mode": "worktree", "branch": "sidefleet/5d2a90c3", "from": ["ref": "origin/main", "commit": "e03b19d4c1"]], restartAt),
                ("status", ["status": "failed", "reason": "worker restarted"], ago(49.8)),
            ])])

        // Merged yesterday, with a follow-up.
        let jsonAt = ago(60 * 26)
        var jsonRoot = run("demo-json", "Add a `--json` flag to the `export` command", status: "succeeded", created: jsonAt, started: jsonAt, finished: ago(60 * 25.8), worker: "mac-mini", repo: "github.com/acme/cli", model: "gpt-6-luna", agent: "codex", perm: "acceptEdits", extra: ["effort": "medium"])
        jsonRoot["pr"] = ["url": "https://github.com/acme/cli/pull/88", "number": 88, "state": "merged"]
        out.append([
            SeedRun(json: jsonRoot, events: [
                ("status", ["status": "running", "worker_id": "mac-mini"], jsonAt),
                ("workspace", ["mode": "worktree", "branch": "sidefleet/88e0ff21", "from": ["ref": "origin/main", "commit": "1bc90e3a77"]], jsonAt),
                ("agent_init", ["model": "gpt-6-luna", "session_id": "demo-session-json"], jsonAt),
                ("assistant_text", ["text": "Added `--json` to `export`: it prints one object per record, and errors still go to stderr so the output stays parseable."], ago(60 * 25.9)),
                ("result", ["subtype": "success", "is_error": false, "result": "", "duration_ms": 96_000, "num_turns": 6, "usage": ["input": 21_000, "output": 3_100], "session_id": "demo-session-json"], ago(60 * 25.8)),
                ("status", ["status": "succeeded"], ago(60 * 25.8)),
            ]),
            SeedRun(json: run("demo-json-2", "Also document it in the README", status: "succeeded", created: ago(60 * 25.6), started: ago(60 * 25.6), finished: ago(60 * 25.5), worker: "mac-mini", repo: "github.com/acme/cli", model: "gpt-6-luna", agent: "codex", extra: ["parent_id": "demo-json", "effort": "medium"]), events: [
                ("status", ["status": "running", "worker_id": "mac-mini"], ago(60 * 25.6)),
                ("assistant_text", ["text": "Documented, with an example piping the output to `jq`."], ago(60 * 25.55)),
                ("result", ["subtype": "success", "is_error": false, "result": "", "duration_ms": 41_000, "num_turns": 2, "usage": ["input": 4_100, "output": 600], "session_id": "demo-session-json"], ago(60 * 25.5)),
                ("status", ["status": "succeeded"], ago(60 * 25.5)),
            ]),
        ])

        // Earlier this week, one pinned, one snoozed, one archived.
        func simple(_ id: String, _ task: String, hours: Double, machine: String, repo: String = "github.com/acme/storefront", extra: [String: JSONValue] = [:]) -> [SeedRun] {
            let at = now.addingTimeInterval(-hours * 3600)
            return [SeedRun(json: run(id, task, status: "succeeded", created: at, started: at, finished: at.addingTimeInterval(240), worker: machine, repo: repo, model: "sonnet", extra: extra), events: [
                ("status", ["status": "running", "worker_id": .string(machine)], at),
                ("assistant_text", ["text": "Done. The change is on its branch."], at.addingTimeInterval(200)),
                ("result", ["subtype": "success", "is_error": false, "result": "", "duration_ms": 240_000, "num_turns": 7, "total_cost_usd": 0.18, "session_id": .string("demo-\(id)")], at.addingTimeInterval(240)),
                ("status", ["status": "succeeded"], at.addingTimeInterval(240)),
            ])]
        }
        out.append(simple("demo-images", "Compress hero images in the marketing pages", hours: 51, machine: "hetzner-vps", extra: ["pinned_at": iso(now.addingTimeInterval(-40 * 3600))]))
        // Two more in the storefront, so its group By project folds the rest under "Show 2 more".
        // An open pull request with a failed check, a review asking for changes and a conflict.
        var coupons = simple("demo-coupons", "Let coupon codes stack with gift cards", hours: 98, machine: "hetzner-vps")
        coupons[0].json["pr"] = [
            "url": "https://github.com/acme/storefront/pull/131", "number": 131, "state": "open", "title": "Let coupon codes stack with gift cards", "base": "main",
            "review": "changes_requested", "conflicts": true,
            "checks": ["passed": 3, "failed": 1, "pending": 1, "failing": [["name": "test", "url": "https://github.com/acme/storefront/actions/runs/1"]]],
        ]
        let couponsAt = now.addingTimeInterval(-98 * 3600)
        let couponsDiff: JSONValue = ["files": [diffFile("src/lib/cart/discounts.ts", add: 2, del: 1, patch: "@@ -12,3 +12,4 @@ export function applyDiscounts(cart: Cart) {\n-  if (cart.giftCard) return cart.total;\n+  const coupons = cart.coupons.filter((c) => c.stacks);\n+  return coupons.reduce((t, c) => c.apply(t), cart.total);\n }\n")], "file_count": 1, "additions": 2, "deletions": 1]
        coupons[0].events.insert(("workspace", ["mode": "worktree", "branch": "sidefleet/5d2a90c4", "from": ["ref": "origin/main", "commit": "9a41c07e2b"]], couponsAt), at: 1)
        coupons[0].events.insert(("diff", ["turn": couponsDiff], couponsAt.addingTimeInterval(230)), at: coupons[0].events.count - 2)
        out.append(coupons)
        // Showed a page: the cards before and after, which the thread shows under the tool call.
        var contrast = simple("demo-contrast", "Fix the colour contrast on the product cards, and show me before and after", hours: 122, machine: "mac-mini")
        let contrastAt = now.addingTimeInterval(-122 * 3600)
        let shown: JSONValue = [
            "tool_use_id": "p2", "content": "Shown on the user's Sidefleet page as \"Product cards: contrast\".", "is_error": false,
            "page": ["id": "page-contrast", "title": "Product cards: contrast", "bytes": .number(Double(contrastPage.utf8.count))],
        ]
        let showCall: JSONValue = ["id": "p2", "name": .string(PageHTML.tool), "summary": "docs/contrast.html"]
        let contrastEvents: [(kind: String, payload: JSONValue, at: Date)] = [
            ("tool_use", ["id": "p1", "name": "Edit", "summary": "src/components/ProductCard.css"], contrastAt.addingTimeInterval(120)),
            ("tool_result", ["tool_use_id": "p1", "content": "Applied 2 edits", "is_error": false], contrastAt.addingTimeInterval(121)),
            ("tool_use", showCall, contrastAt.addingTimeInterval(150)),
            ("tool_result", shown, contrastAt.addingTimeInterval(151)),
        ]
        let contrastLines = contrastPage.split(separator: "\n", omittingEmptySubsequences: false)
        let contrastPatch = "@@ -0,0 +1,\(contrastLines.count) @@\n" + contrastLines.map { "+\($0)" }.joined(separator: "\n") + "\n"
        let contrastDiff: JSONValue = [
            "files": [diffFile("docs/contrast.html", status: "added", add: contrastLines.count, del: 0, patch: contrastPatch)],
            "file_count": 1, "additions": .number(Double(contrastLines.count)), "deletions": 0,
        ]
        contrast[0].events.insert(contentsOf: contrastEvents, at: 1)
        contrast[0].events.insert(("diff", ["turn": contrastDiff], contrastAt.addingTimeInterval(230)), at: contrast[0].events.count - 2)
        out.append(contrast)
        out.append(simple("demo-sitemap", "Generate the sitemap from the route table", hours: 76, machine: "mac-mini", repo: "github.com/acme/docs"))
        out.append(simple("demo-review", "Summarise what changed on main this week", hours: 30, machine: "mac-mini", extra: ["snoozed_until": iso(now.addingTimeInterval(3 * 3600))]))
        out.append(simple("demo-old", "Remove the old feature flag for guest checkout", hours: 200, machine: "hetzner-vps", extra: ["archived_at": iso(now.addingTimeInterval(-100 * 3600))]))
        return out
    }

    /// The running task keeps writing, slowly enough to watch.
    private static func liveWriting() -> [DemoStep] {
        let text = "The guide is drafted. Each break gets a before and after, starting with pagination:\n\n```ts\n// v2\nconst items = await client.fetch('/items', { page: 2 });\n\n// v3\nconst { data, nextCursor } = await client.items.list({ cursor });\n```\n\nNext I'll check every snippet against the v3 types, so nothing in the guide fails to compile."
        var steps: [DemoStep] = [DemoStep(4, "assistant_thinking")]
        var written = ""
        for (i, word) in text.split(separator: " ", omittingEmptySubsequences: false).enumerated() {
            written += (i == 0 ? "" : " ") + word
            steps.append(DemoStep(0.14, "assistant_live", ["text": .string(written)]))
        }
        steps.append(DemoStep(0.4, "assistant_text", ["text": .string(text)]))
        steps.append(DemoStep(1, "tool_use", ["id": "g4", "name": "Bash", "summary": "pnpm typecheck docs/guides/snippets"]))
        // Long enough that the task is still going whenever you look.
        steps.append(DemoStep(600, "tool_result", ["tool_use_id": "g4", "content": "No type errors", "is_error": false]))
        return steps
    }

    /// What any task you start in the demo does.
    static func followUpScript(machine: String) -> [DemoStep] {
        let text = "This is the demo, so no agent is really working: the machines and tasks are made up. In real use, this is where the agent's narration streams in as it reads and edits your code."
        var steps: [DemoStep] = [
            DemoStep(0.9, "status", ["status": "running", "worker_id": .string(machine)]),
            DemoStep(0.2, "workspace", ["mode": "worktree", "branch": "sidefleet/demo0001", "from": ["ref": "origin/main", "commit": "e03b19d4c1"]]),
            DemoStep(0.3, "agent_init", ["model": "claude-sonnet-5-5", "session_id": "demo-session-new"]),
            DemoStep(0.8, "tool_use", ["id": "n1", "name": "Read", "summary": "README.md"]),
            DemoStep(0.8, "tool_result", ["tool_use_id": "n1", "content": "# Acme", "is_error": false]),
        ]
        var written = ""
        for (i, word) in text.split(separator: " ").enumerated() {
            written += (i == 0 ? "" : " ") + word
            steps.append(DemoStep(0.05, "assistant_live", ["text": .string(written)]))
        }
        steps.append(DemoStep(0.3, "assistant_text", ["text": .string(text)]))
        steps.append(DemoStep(0.4, "result", ["subtype": "success", "is_error": false, "result": "", "duration_ms": 8_000, "num_turns": 2, "total_cost_usd": 0.01, "session_id": "demo-session-new", "context": ["used": 12_000, "limit": 200_000]]))
        steps.append(DemoStep(0.1, "status", ["status": "succeeded"]))
        return steps
    }

    /// What the agent does once the call it waited on is decided.
    static func afterApproval(run: String, approved: Bool) -> [DemoStep] {
        run == "demo-ledger" ? afterLedgerApproval(approved: approved) : afterApproval(approved: approved)
    }

    private static func afterLedgerApproval(approved: Bool) -> [DemoStep] {
        guard approved else {
            return [
                DemoStep(1.2, "assistant_text", ["text": "Understood, I won't touch production. The migration is ready on the branch; run it from your release checklist."]),
                DemoStep(0.4, "result", ["subtype": "success", "is_error": false, "result": "", "duration_ms": 388_000, "num_turns": 7, "total_cost_usd": 0.41, "session_id": "demo-session-ledger"]),
                DemoStep(0.1, "status", ["status": "succeeded"]),
            ]
        }
        return [
            DemoStep(0.6, "tool_use", ["id": "l4", "name": "Bash", "summary": "psql \"$PROD_DB\" -c \"select count(*) from ledger_entries where batch_id is null\""]),
            DemoStep(1.6, "tool_result", ["tool_use_id": "l4", "content": " count\n-------\n   212\n(1 row)", "is_error": false]),
            DemoStep(0.8, "assistant_text", ["text": "212 rows have no batch, so the backfill needs its own batch for them. I've added that to the migration and opened nothing on main."]),
            DemoStep(0.3, "result", ["subtype": "success", "is_error": false, "result": "", "duration_ms": 402_000, "num_turns": 9, "total_cost_usd": 0.58, "session_id": "demo-session-ledger"]),
            DemoStep(0.1, "status", ["status": "succeeded"]),
        ]
    }

    /// What watch mode saw: the Overview card's numbers.
    static func insight(mode: String, since: Date) -> JSONValue {
        [
            "mode": .string(mode), "since": .string(Timestamp.format(since)), "tasks": 6, "checked": 412,
            "would_need_approval": 2, "would_deny": 1,
            "items": [
                ["outcome": "would_deny", "command": "git push origin main", "tool": "git.push", "task": "Backfill the ledger batches after the schema change", "run_id": "demo-ledger", "policy": ["id": "pol-push", "name": "Push to protected branches"]],
                ["outcome": "would_need_approval", "command": "mcp: linear.create_issue", "tool": "mcp.linear.create_issue", "task": "Add rate limiting to the public webhook endpoint", "run_id": "demo-rate", "policy": ["id": "pol-mcp", "name": "MCP tools"]],
                ["outcome": "would_need_approval", "command": "psql \"$PROD_DB\" -c \"select count(*) from ledger_entries\"", "tool": "shell.exec", "task": "Backfill the ledger batches after the schema change", "run_id": "demo-ledger", "policy": ["id": "pol-prod", "name": "Production data access"]],
            ],
        ]
    }

    static func afterApproval(approved: Bool) -> [DemoStep] {
        if !approved {
            return [
                DemoStep(1.2, "assistant_text", ["text": "Understood, I won't run them. The limiter is in place, untested; you can run `pnpm test src/routes/webhooks.test.ts` yourself."]),
                DemoStep(0.4, "result", ["subtype": "success", "is_error": false, "result": "", "duration_ms": 512_000, "num_turns": 9, "total_cost_usd": 0.74, "session_id": "demo-session-rate"]),
                DemoStep(0.1, "status", ["status": "succeeded"]),
            ]
        }
        return [
            DemoStep(0.6, "tool_use", ["id": "r3", "name": "Bash", "summary": "pnpm test src/routes/webhooks.test.ts"]),
            DemoStep(2.4, "tool_result", ["tool_use_id": "r3", "content": "✓ 14 tests passed (2.1s)", "is_error": false]),
            DemoStep(0.8, "assistant_text", ["text": "All 14 pass, including a burst of 50 within the limit and the 51st getting a `429` with `Retry-After`."]),
            DemoStep(0.4, "diff", ["turn": ["files": [diffFile("src/routes/webhooks.ts", add: 3, del: 0, patch: "@@ -1,6 +1,8 @@\n import { verify } from '$lib/signing';\n+import { TokenBucket } from '$lib/limits';\n+\n+const buckets = new Map<string, TokenBucket>();\n \n export async function POST(req) {\n   const secret = await verify(req);\n")], "file_count": 1, "additions": 3, "deletions": 0]]),
            DemoStep(0.3, "result", ["subtype": "success", "is_error": false, "result": "", "duration_ms": 540_000, "num_turns": 11, "total_cost_usd": 0.92, "session_id": "demo-session-rate", "context": ["used": 164_000, "limit": 200_000]]),
            DemoStep(0.1, "status", ["status": "succeeded"]),
        ]
    }

    /// The Pull requests screen: what the demo machines "found" on GitHub.
    static func pullRequests(now: Date) -> JSONValue {
        func ago(_ minutes: Double) -> JSONValue { .string(Timestamp.format(now.addingTimeInterval(-minutes * 60))) }
        let ok: JSONValue = ["passed": 3, "failed": 0, "pending": 0]
        func pr(_ repo: String, _ n: Int, _ title: String, _ state: String, head: String, add: Int, del: Int, updated: Double, created: Double,
                checks: JSONValue = .null, review: JSONValue = .null, draft: Bool = false, thread: JSONValue = .null, machine: String = "mac-mini") -> JSONValue {
            ["url": .string("https://github.com/\(repo)/pull/\(n)"), "number": .number(Double(n)), "repo": .string(repo), "title": .string(title), "state": .string(state),
             "draft": .bool(draft), "additions": .number(Double(add)), "deletions": .number(Double(del)), "head": .string(head), "base": "main",
             "created_at": ago(created), "updated_at": ago(updated), "checks": checks, "review": review, "machine": .string(machine), "thread": thread]
        }
        let prs: [JSONValue] = [
            pr("acme/storefront", 131, "Let coupon codes stack with gift cards", "open", head: "sidefleet/5d2a90c4", add: 26, del: 9, updated: 40, created: 60 * 98,
               checks: ["passed": 3, "failed": 1, "pending": 1, "failing": [["name": "test"]]], review: "changes_requested",
               thread: ["id": "demo-coupons", "task": "Let coupon codes stack with gift cards"], machine: "hetzner-vps"),
            pr("acme/storefront", 134, "Show prices with the shopper's currency symbol", "open", head: "sidefleet/8c21f0aa", add: 58, del: 12, updated: 90, created: 300,
               checks: ["passed": 2, "failed": 0, "pending": 1], review: "review_required"),
            pr("acme/docs", 52, "Write a migration guide for the v3 API", "open", head: "sidefleet/77ab02e1", add: 412, del: 6, updated: 60 * 5, created: 60 * 7, checks: ok, review: "approved"),
            pr("acme/storefront", 120, "Spike: move the cart to a server action", "open", head: "cart-server-action", add: 310, del: 145, updated: 60 * 48, created: 60 * 96, draft: true),
            pr("acme/cli", 88, "Add a `--json` flag to the `export` command", "merged", head: "sidefleet/88e0ff21", add: 64, del: 3, updated: 60 * 25, created: 60 * 26,
               checks: ok, review: "approved", thread: ["id": "demo-json", "task": "Add a `--json` flag to the `export` command"]),
            pr("acme/storefront", 128, "Fix the colour contrast on the product cards", "merged", head: "sidefleet/0b7e5d13", add: 12, del: 12, updated: 60 * 72, created: 60 * 96, checks: ok, review: "approved"),
            pr("acme/storefront", 117, "Rename the price helpers", "closed", head: "rename-price", add: 18, del: 18, updated: 60 * 24 * 9, created: 60 * 24 * 10, checks: ok),
        ]
        let looked = ago(1)
        let machines: [JSONValue] = [
            ["id": "mac-mini", "name": "mac-mini", "online": true, "can_list": true, "fetched_at": looked, "error": .null, "looking": false],
            ["id": "hetzner-vps", "name": "hetzner-vps", "online": true, "can_list": true, "fetched_at": looked, "error": .null, "looking": false],
            ["id": "macbook-pro", "name": "macbook-pro", "online": false, "can_list": false, "fetched_at": .null, "error": .null, "looking": false],
        ]
        return ["machines": .array(machines), "prs": .array(prs)]
    }
}
