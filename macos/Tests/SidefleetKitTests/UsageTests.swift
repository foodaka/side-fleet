import Foundation
import Testing
@testable import SidefleetKit

@Suite("Usage")
struct UsageTests {
    @Test("UsageFormat formats USD, tokens, percent, and nice bounds")
    func formatting() {
        #expect(UsageFormat.usd(0) == "$0.00")
        #expect(UsageFormat.usd(0.003) == "<$0.01")
        #expect(UsageFormat.usd(14.5) == "$14.50")
        #expect(UsageFormat.usd(1234.567) == "$1,234.57")
        #expect(UsageFormat.tokens(0) == "0")
        #expect(UsageFormat.tokens(12_400) == "12.4K")
        #expect(UsageFormat.tokens(2_500_000) == "2.5M")
        #expect(UsageFormat.tokens(1_250_000_000) == "1.25B")
        #expect(UsageFormat.percent(0.002) == "<1%")
        #expect(UsageFormat.percent(0.784) == "78%")
        #expect(UsageFormat.cacheHitRate(input: 20, cacheRead: 80, cacheWrite: 0) == 0.8)
        #expect(UsageFormat.costPerMillion(costUsd: 2.5, tokens: 500_000, unpriced: false) == 5.0)
        #expect(UsageFormat.costPerMillion(costUsd: 0, tokens: 500_000, unpriced: true) == nil)
        #expect(UsageFormat.niceMax(13) == 15)
    }

    @Test("UsageStore loads, filters, and updates custom prices via DemoBackend")
    @MainActor
    func demoUsageFlow() async throws {
        let api = API(backend: DemoBackend(speed: 100))
        let store = UsageStore(api: api)

        await store.load()
        let first = try #require(store.data)
        #expect(first.days == 30)
        #expect(first.resolution == "day")
        #expect(first.models.count == 5)
        #expect(first.totals.unpricedTokens > 0)
        #expect(first.limits.contains { $0.limitedUntil != nil })

        // Filter to a single agent.
        store.focusedAgent = "codex"
        await store.load()
        let codexOnly = try #require(store.data)
        #expect(codexOnly.models.count == 1)
        #expect(codexOnly.models[0].agent == "codex")

        // Reset filter and set a custom price for the unpriced Ollama model.
        store.resetFilters()
        try await store.savePrice(model: "ollama/qwen3-coder:32b", inputPerM: 0.5, outputPerM: 1.5, cacheReadM: 0.05)
        let priced = try #require(store.data)
        #expect(priced.totals.unpricedTokens == 0)
        let ollama = try #require(priced.models.first { $0.model == "ollama/qwen3-coder:32b" })
        #expect(ollama.unpriced == false)
        #expect(ollama.costSource == "override")
        #expect(ollama.costUsd > 0)

        // Reset prices back to defaults.
        try await store.deletePrice()
        let reset = try #require(store.data)
        #expect(reset.totals.unpricedTokens > 0)
    }
}
