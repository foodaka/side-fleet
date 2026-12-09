import Foundation

/// Demo backend support for `/v1/usage` and `/v1/usage/prices`.
struct DemoUsage: Sendable {
    struct OverrideRate: Sendable {
        var inputPerM: Double
        var outputPerM: Double
        var cacheReadM: Double?
        var cacheWriteM: Double?
    }

    private var overrides: [String: OverrideRate] = [:]

    mutating func handle(_ method: String, _ seg: [String], query: String, body: JSONValue?, now: Date) throws -> Data? {
        guard seg.count >= 2, seg[0] == "v1", seg[1] == "usage" else { return nil }
        let encode: (JSONValue) throws -> Data = { try JSONEncoder().encode($0) }

        if method == "PUT", seg.count == 3, seg[2] == "prices" {
            guard let model = body?["model"]?.string?.trimmingCharacters(in: .whitespacesAndNewlines), !model.isEmpty else {
                throw APIError.status(400, "model name required")
            }
            let inp = body?["input_per_m"]?.double ?? 0
            let out = body?["output_per_m"]?.double ?? 0
            let cr = body?["cache_read_m"]?.double
            let cw = body?["cache_write_m"]?.double
            overrides[model] = OverrideRate(inputPerM: inp, outputPerM: out, cacheReadM: cr, cacheWriteM: cw)
            return try encode([
                "model": .string(model),
                "input_per_m": .number(inp),
                "output_per_m": .number(out),
                "cache_read_m": cr.map(JSONValue.number) ?? .null,
                "cache_write_m": cw.map(JSONValue.number) ?? .null,
            ])
        }

        if method == "DELETE", seg.count == 3, seg[2] == "prices" {
            let params = parseQuery(query)
            if let model = params["model"], !model.isEmpty {
                overrides.removeValue(forKey: model)
            } else {
                overrides.removeAll()
            }
            return Data()
        }

        if method == "GET", seg.count == 2 {
            let params = parseQuery(query)
            let days = Int(params["days"] ?? "30") ?? 30
            let mFilter = csvSet(params["machine"])
            let aFilter = csvSet(params["agent"])
            let rFilter = csvSet(params["repo"])
            return try encode(buildSummary(days: days, machines: mFilter, agents: aFilter, repos: rFilter, now: now))
        }

        return nil
    }

    private func parseQuery(_ q: String) -> [String: String] {
        var out: [String: String] = [:]
        for part in q.split(separator: "&") {
            let kv = part.split(separator: "=", maxSplits: 1)
            if kv.count == 2 {
                let k = String(kv[0]).removingPercentEncoding ?? String(kv[0])
                let v = String(kv[1]).removingPercentEncoding ?? String(kv[1])
                out[k] = v
            }
        }
        return out
    }

    private func csvSet(_ raw: String?) -> Set<String>? {
        guard let raw, !raw.isEmpty else { return nil }
        let s = Set(raw.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty })
        return s.isEmpty ? nil : s
    }

    private func buildSummary(days: Int, machines: Set<String>?, agents: Set<String>?, repos: Set<String>?, now: Date) -> JSONValue {
        let clamped = [1, 7, 30, 90].contains(days) ? days : 30
        let hourly = clamped == 1
        let scale = Double(clamped) / 30.0
        let cal = Calendar(identifier: .gregorian)
        let since = cal.date(byAdding: hourly ? .hour : .day, value: hourly ? -23 : -(clamped - 1), to: now) ?? now

        struct RowSpec {
            var agent: String
            var model: String
            var machine: String
            var repo: String
            var runs: Int
            var input: Int64
            var cacheRead: Int64
            var cacheWrite: Int64
            var output: Int64
            var reasoning: Int64
            var defaultRate: (Double, Double, Double, Double)?
            var providerReported: Bool
        }

        let catalog: [RowSpec] = [
            RowSpec(agent: "claude", model: "claude-opus-4-6", machine: "mac-studio", repo: "github.com/acme/storefront",
                    runs: max(1, Int((78 * scale).rounded())), input: Int64(2_800_000 * scale), cacheRead: Int64(36_000_000 * scale),
                    cacheWrite: Int64(2_400_000 * scale), output: Int64(640_000 * scale), reasoning: Int64(120_000 * scale),
                    defaultRate: (15.0, 75.0, 1.5, 18.75), providerReported: true),
            RowSpec(agent: "claude", model: "claude-sonnet-4-6", machine: "mac-studio", repo: "github.com/acme/cli",
                    runs: max(1, Int((64 * scale).rounded())), input: Int64(2_100_000 * scale), cacheRead: Int64(24_000_000 * scale),
                    cacheWrite: Int64(1_400_000 * scale), output: Int64(480_000 * scale), reasoning: Int64(50_000 * scale),
                    defaultRate: (3.0, 15.0, 0.3, 3.75), providerReported: true),
            RowSpec(agent: "codex", model: "gpt-5.4", machine: "hetzner-vps", repo: "github.com/acme/storefront",
                    runs: max(1, Int((46 * scale).rounded())), input: Int64(3_200_000 * scale), cacheRead: Int64(19_500_000 * scale),
                    cacheWrite: 0, output: Int64(520_000 * scale), reasoning: Int64(165_000 * scale),
                    defaultRate: (2.5, 10.0, 0.25, 2.5), providerReported: false),
            RowSpec(agent: "antigravity", model: "gemini-4-neon-high", machine: "hetzner-vps", repo: "github.com/acme/docs",
                    runs: max(1, Int((28 * scale).rounded())), input: Int64(2_400_000 * scale), cacheRead: Int64(11_000_000 * scale),
                    cacheWrite: 0, output: Int64(390_000 * scale), reasoning: Int64(110_000 * scale),
                    defaultRate: (2.0, 12.0, 0.2, 2.0), providerReported: false),
            RowSpec(agent: "opencode", model: "ollama/qwen3-coder:32b", machine: "mac-studio", repo: "github.com/acme/cli",
                    runs: max(1, Int((14 * scale).rounded())), input: Int64(1_400_000 * scale), cacheRead: Int64(1_200_000 * scale),
                    cacheWrite: 0, output: Int64(210_000 * scale), reasoning: Int64(35_000 * scale),
                    defaultRate: nil, providerReported: false),
        ]

        let filtered = catalog.filter { row in
            (machines == nil || machines!.contains(row.machine))
                && (agents == nil || agents!.contains(row.agent))
                && (repos == nil || repos!.contains(row.repo))
        }

        var totalCost = 0.0
        var totalTokens: Int64 = 0
        var totalIn: Int64 = 0
        var totalCR: Int64 = 0
        var totalCW: Int64 = 0
        var totalOut: Int64 = 0
        var totalReason: Int64 = 0
        var totalSav = 0.0
        var totalRuns = 0
        var unpricedTok: Int64 = 0
        var catIn = 0.0, catCR = 0.0, catCW = 0.0, catOut = 0.0

        var agentTotals: [String: (Double, Int64, Int)] = [:]
        var repoTotals: [String: (Double, Int64, Int, Set<String>)] = [:]
        var machineTotals: [String: (Double, Int64, Int, Set<String>)] = [:]

        struct ComputedModel {
            var spec: RowSpec
            var tokens: Int64
            var cost: Double
            var sav: Double
            var unpriced: Bool
            var source: String
            var ci: Double; var ccr: Double; var ccw: Double; var co: Double
            var rate: (Double, Double, Double, Double, Bool)?
        }
        var computed: [ComputedModel] = []

        for s in filtered {
            let tok = s.input + s.cacheRead + s.cacheWrite + s.output
            let ov = overrides[s.model]
            let resolved: (Double, Double, Double, Double, Bool)? = if let ov {
                (ov.inputPerM, ov.outputPerM, ov.cacheReadM ?? ov.inputPerM * 0.1, ov.cacheWriteM ?? ov.inputPerM * 1.25, true)
            } else if let d = s.defaultRate {
                (d.0, d.1, d.2, d.3, false)
            } else {
                nil
            }
            var cost = 0.0, ci = 0.0, ccr = 0.0, ccw = 0.0, co = 0.0, sav = 0.0
            let unpriced = resolved == nil
            if let r = resolved {
                ci = Double(s.input) / 1e6 * r.0
                co = Double(s.output) / 1e6 * r.1
                ccr = Double(s.cacheRead) / 1e6 * r.2
                ccw = Double(s.cacheWrite) / 1e6 * r.3
                cost = ci + co + ccr + ccw
                sav = max(0, Double(s.cacheRead) / 1e6 * (r.0 - r.2))
            } else {
                unpricedTok += tok
            }
            let src = unpriced ? "unpriced" : (resolved?.4 == true ? "override" : (s.providerReported ? "provider_reported" : "model_priced"))
            totalCost += cost; totalTokens += tok; totalIn += s.input; totalCR += s.cacheRead
            totalCW += s.cacheWrite; totalOut += s.output; totalReason += s.reasoning
            totalSav += sav; totalRuns += s.runs
            catIn += ci; catCR += ccr; catCW += ccw; catOut += co

            let prevA = agentTotals[s.agent] ?? (0, 0, 0)
            agentTotals[s.agent] = (prevA.0 + cost, prevA.1 + tok, prevA.2 + s.runs)

            var prevR = repoTotals[s.repo] ?? (0, 0, 0, [])
            prevR.0 += cost; prevR.1 += tok; prevR.2 += s.runs; prevR.3.insert(s.model)
            repoTotals[s.repo] = prevR

            var prevM = machineTotals[s.machine] ?? (0, 0, 0, [])
            prevM.0 += cost; prevM.1 += tok; prevM.2 += s.runs; prevM.3.insert(s.agent)
            machineTotals[s.machine] = prevM

            computed.append(ComputedModel(spec: s, tokens: tok, cost: cost, sav: sav, unpriced: unpriced, source: src, ci: ci, ccr: ccr, ccw: ccw, co: co, rate: resolved))
        }

        // Build time series buckets.
        let count = hourly ? 24 : clamped
        let df = DateFormatter()
        df.dateFormat = "yyyy-MM-dd"
        df.timeZone = TimeZone(secondsFromGMT: 0)
        var series: [JSONValue] = []
        var weights: [Double] = []
        weights.reserveCapacity(count)
        for i in 0..<count {
            let x = Double(i)
            let s: Double = Foundation.sin(x * 0.45)
            let c: Double = Foundation.cos(x * 0.8)
            weights.append(0.65 + 0.45 * s + 0.25 * c)
        }
        let wSum = max(0.001, weights.reduce(0, +))
        weights = weights.map { $0 / wSum }

        var modelSeries: [String: JSONValue] = [:]
        for cm in computed {
            var pts: [JSONValue] = []
            for i in 0..<count {
                let dt = cal.date(byAdding: hourly ? .hour : .day, value: i, to: since) ?? now
                let bk = hourly ? Timestamp.format(dt) : df.string(from: dt)
                pts.append(["bucket": .string(bk), "cost_usd": .number(cm.cost * weights[i]), "tokens": .number(Double(Int64(Double(cm.tokens) * weights[i])))])
            }
            modelSeries["\(cm.spec.agent):\(cm.spec.model)"] = .array(pts)
        }

        for i in 0..<count {
            let dt = cal.date(byAdding: hourly ? .hour : .day, value: i, to: since) ?? now
            let bk = hourly ? Timestamp.format(dt) : df.string(from: dt)
            var byA: [String: JSONValue] = [:]
            for (ag, v) in agentTotals {
                byA[ag] = ["cost_usd": .number(v.0 * weights[i]), "tokens": .number(Double(Int64(Double(v.1) * weights[i])))]
            }
            series.append([
                "bucket": .string(bk),
                "cost_usd": .number(totalCost * weights[i]),
                "tokens": .number(Double(Int64(Double(totalTokens) * weights[i]))),
                "by_agent": .object(byA),
            ])
        }

        let machineName: (String) -> String = { $0 == "mac-studio" ? "Mac Studio" : "Hetzner VPS" }
        let agentsJSON = agentTotals.sorted { $0.value.0 > $1.value.0 }.map { (ag, v) -> JSONValue in
            [
                "agent": .string(ag), "cost_usd": .number(v.0), "tokens": .number(Double(v.1)),
                "runs": .number(Double(v.2)), "threads": .number(Double(max(1, v.2 / 2))),
                "cost_share": .number(totalCost > 0 ? v.0 / totalCost : 0),
                "token_share": .number(totalTokens > 0 ? Double(v.1) / Double(totalTokens) : 0),
            ]
        }
        let modelsJSON = computed.sorted { $0.cost > $1.cost }.map { cm -> JSONValue in
            [
                "agent": .string(cm.spec.agent), "model": .string(cm.spec.model),
                "cost_usd": .number(cm.cost), "tokens": .number(Double(cm.tokens)),
                "input_tokens": .number(Double(cm.spec.input)), "cache_read_tokens": .number(Double(cm.spec.cacheRead)),
                "cache_write_tokens": .number(Double(cm.spec.cacheWrite)), "output_tokens": .number(Double(cm.spec.output)),
                "reasoning_tokens": .number(Double(cm.spec.reasoning)), "cache_savings_usd": .number(cm.sav),
                "runs": .number(Double(cm.spec.runs)), "unpriced": .bool(cm.unpriced), "cost_source": .string(cm.source),
                "cost_share": .number(!cm.unpriced && totalCost > 0 ? cm.cost / totalCost : 0),
                "token_share": .number(totalTokens > 0 ? Double(cm.tokens) / Double(totalTokens) : 0),
                "category_cost": ["input": .number(cm.ci), "cache_read": .number(cm.ccr), "cache_write": .number(cm.ccw), "output": .number(cm.co), "unsplit": .number(0)],
                "rate": cm.rate.map { r in
                    JSONValue.object(["input_per_m": .number(r.0), "output_per_m": .number(r.1), "cache_read_m": .number(r.2), "cache_write_m": .number(r.3), "is_override": .bool(r.4)])
                } ?? .null,
            ]
        }
        let reposJSON = repoTotals.sorted { $0.value.0 > $1.value.0 }.map { (rp, v) -> JSONValue in
            ["repo": .string(rp), "cost_usd": .number(v.0), "tokens": .number(Double(v.1)), "runs": .number(Double(v.2)), "models": .number(Double(v.3.count))]
        }
        let machinesJSON = machineTotals.sorted { $0.value.0 > $1.value.0 }.map { (id, v) -> JSONValue in
            ["worker_id": .string(id), "display_name": .string(machineName(id)), "online": .bool(true), "cost_usd": .number(v.0), "tokens": .number(Double(v.1)), "runs": .number(Double(v.2)), "agents": .array(v.3.sorted().map(JSONValue.string))]
        }
        let ovJSON = overrides.keys.sorted().compactMap { k -> JSONValue? in
            guard let o = overrides[k] else { return nil }
            return ["model": .string(k), "input_per_m": .number(o.inputPerM), "output_per_m": .number(o.outputPerM), "cache_read_m": o.cacheReadM.map(JSONValue.number) ?? .null, "cache_write_m": o.cacheWriteM.map(JSONValue.number) ?? .null]
        }

        return [
            "days": .number(Double(clamped)),
            "resolution": .string(hourly ? "hour" : "day"),
            "since": .string(Timestamp.format(since)),
            "until": .string(Timestamp.format(now)),
            "totals": [
                "cost_usd": .number(totalCost), "tokens": .number(Double(totalTokens)),
                "input_tokens": .number(Double(totalIn)), "cache_read_tokens": .number(Double(totalCR)),
                "cache_write_tokens": .number(Double(totalCW)), "output_tokens": .number(Double(totalOut)),
                "reasoning_tokens": .number(Double(totalReason)), "cache_savings_usd": .number(totalSav),
                "runs": .number(Double(totalRuns)), "threads": .number(Double(max(1, totalRuns / 2))),
                "unpriced_tokens": .number(Double(unpricedTok)),
                "category_cost": ["input": .number(catIn), "cache_read": .number(catCR), "cache_write": .number(catCW), "output": .number(catOut), "unsplit": .number(0)],
            ],
            "agents": .array(agentsJSON),
            "models": .array(modelsJSON),
            "series": .array(series),
            "model_series": .object(modelSeries),
            "repos": .array(reposJSON),
            "machines": .array(machinesJSON),
            "filters": [
                "machines": .array([
                    ["worker_id": "mac-studio", "display_name": "Mac Studio", "online": .bool(true)],
                    ["worker_id": "hetzner-vps", "display_name": "Hetzner VPS", "online": .bool(true)],
                ]),
                "agents": .array(["antigravity", "claude", "codex", "opencode"].map(JSONValue.string)),
                "repos": .array(["github.com/acme/cli", "github.com/acme/docs", "github.com/acme/storefront"].map(JSONValue.string)),
            ],
            "limits": .array([
                ["worker_id": "mac-studio", "display_name": "Mac Studio", "online": .bool(true), "agent": "claude", "limited_until": .null, "signed_out": .bool(false)],
                ["worker_id": "mac-studio", "display_name": "Mac Studio", "online": .bool(true), "agent": "opencode", "limited_until": .null, "signed_out": .bool(false)],
                ["worker_id": "hetzner-vps", "display_name": "Hetzner VPS", "online": .bool(true), "agent": "codex", "limited_until": .string(Timestamp.format(now.addingTimeInterval(4800))), "signed_out": .bool(false)],
                ["worker_id": "hetzner-vps", "display_name": "Hetzner VPS", "online": .bool(true), "agent": "antigravity", "limited_until": .null, "signed_out": .bool(false)],
            ]),
            "price_overrides": .array(ovJSON),
        ]
    }
}
