import Foundation

extension API {
    public func usage(
        days: Int = 30,
        machines: [String] = [],
        agents: [String] = [],
        repos: [String] = []
    ) async throws -> UsageResponse {
        var parts = ["days=\(days)"]
        let enc: (String) -> String = { $0.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? $0 }
        if !machines.isEmpty { parts.append("machine=\(enc(machines.joined(separator: ",")))") }
        if !agents.isEmpty { parts.append("agent=\(enc(agents.joined(separator: ",")))") }
        if !repos.isEmpty { parts.append("repo=\(enc(repos.joined(separator: ",")))") }
        return try await get("/v1/usage?\(parts.joined(separator: "&"))")
    }

    public func setUsagePrice(
        model: String,
        inputPerM: Double,
        outputPerM: Double,
        cacheReadM: Double? = nil,
        cacheWriteM: Double? = nil
    ) async throws -> PriceOverride {
        var obj: [String: JSONValue] = [
            "model": .string(model),
            "input_per_m": .number(inputPerM),
            "output_per_m": .number(outputPerM),
        ]
        if let cacheReadM { obj["cache_read_m"] = .number(cacheReadM) }
        if let cacheWriteM { obj["cache_write_m"] = .number(cacheWriteM) }
        let data = try await backend.send("PUT", "/v1/usage/prices", body: .object(obj))
        return try Self.decode(data)
    }

    public func deleteUsagePrice(model: String? = nil) async throws {
        let q = model.flatMap { m in
            m.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed).map { "?model=\($0)" }
        } ?? ""
        try await call("DELETE", "/v1/usage/prices\(q)")
    }
}
