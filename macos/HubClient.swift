import Foundation

/// Keep opaque request identifiers attached to the exact card that was opened.
/// Distinct requests on the same thread never share a draft or an approval.
struct RequestKey: Hashable {
    let id: String
    let request: String
}

struct Session: Decodable, Identifiable {
    let id, agent, project, cwd, status, summary, detail, request: String
    let sourceId: String?
    let turnId, verifiedTurn: String?
    let liveHook: Bool?
    let relay, replyHint, verifyError, lastUser, lastAssistant: String?
    let verified: Bool?
    let options: [String]
    let canText, canReply, readonly: Bool
    let step, total: Int
    let tokens: UInt64
    let quota, updated: Double

    var key: RequestKey { RequestKey(id: id, request: request) }
    var pending: Bool { status == "question" || status == "approval" }
    var editable: Bool {
        guard !readonly, !request.isEmpty, relay != "queued" else { return false }
        return (status == "question" && canText) ||
            ((status == "done" || status == "running") && canReply)
    }
    var verifying: Bool { relay == "verifying" }
    var canVerify: Bool {
        agent == "Codex" && verified != true && !request.isEmpty &&
        (relay == "verify" || relay == "queue" || relay == "resume")
    }
    var channelBusy: Bool { verifying || relay == "sending" || relay == "queued" }
    var needsConfirmation: Bool { relay == "resume" || relay == "queue" || relay == "enqueue" }
    var removable: Bool { !channelBusy && ["done", "stale", "error"].contains(status) }
    var threadTag: String {
        String((sourceId.flatMap { $0.isEmpty ? nil : $0 } ?? id).suffix(8))
    }
    var knownTurn: String? {
        [verifiedTurn, turnId].compactMap { $0 }.first { !$0.isEmpty }
    }
    // Only the observer's own verified channel transitions may rotate a draft's
    // request key. A question, approval or new client request is never eligible.
    func follows(_ old: Session) -> Bool {
        if let turn = knownTurn, let prior = old.knownTurn, turn != prior { return false }
        let channels = ["queue", "resume", "verify", "verifying", "enqueue", "sending", "delivered"]
        return id == old.id && agent == "Codex" && old.agent == agent &&
            sourceId?.isEmpty == false && sourceId == old.sourceId && !cwd.isEmpty && cwd == old.cwd &&
            channels.contains(relay ?? "") && channels.contains(old.relay ?? "") &&
            !pending && !old.pending
    }
    var replyTitle: String {
        if relay == "verify" { return "连接原会话" }
        if verifying { return "连接中…" }
        if relay == "sending" { return "发送中…" }
        if relay == "delivered" { return "已交给 Codex" }
        if relay == "enqueue" { return "发到原会话" }
        if relay == "queued" { return "查看排队" }
        if readonly { return "查看详情" }
        if status == "approval" { return "查看请求" }
        if status == "question" { return "回答问题" }
        if editable {
            switch relay {
            case "queue": return "完成后发送"
            case "resume": return "继续会话"
            case "steer": return "补充指令"
            default: return "继续对话"
            }
        }
        return status == "done" ? "查看结果" : "查看详情"
    }
    var guidance: String {
        if let error = verifyError, !error.isEmpty { return error }
        if let hint = replyHint, !hint.isEmpty { return hint }
        if relay == "queued" { return "已排队，当前任务结束后将通过本机命令行继续会话。" }
        if relay == "queue" { return "等原任务结束后，再通过本机命令行继续会话，可能消耗额度。" }
        if relay == "resume" { return "使用本机命令行继续此会话，可能消耗额度。" }
        if relay == "steer" { return "发送给正在运行的任务。" }
        return readonly ? "此来源仅提供状态通知，请在原客户端处理。" : ""
    }
    var title: String {
        if relay == "sending" { return "发送中" }
        if relay == "delivered" { return "已交给 Codex" }
        if relay == "queued" { return "已排队" }
        switch status {
        case "question": return "待回复"
        case "approval": return "待审批"
        case "done": return "已完成"
        case "running": return "运行中"
        case "error": return "异常"
        default: return liveHook == true ? "通知" : "已断开"
        }
    }
    var lastUpdate: String {
        guard updated > 0 else { return "" }
        let date = Date(timeIntervalSince1970: updated)
        return DateFormatter.localizedString(from: date,
            dateStyle: Calendar.current.isDateInToday(date) ? .none : .short, timeStyle: .short)
    }

    // Notification identity includes only significant transitions, never streamed output.
    func deservesAlert(previous: Session?) -> Bool {
        guard pending || status == "done" || status == "error" || (status == "stale" && liveHook == true) else { return false }
        if let previous {
            return previous.status != status || (pending && previous.request != request)
        }
        return pending || liveHook == true || (!readonly && status == "error")
    }
}

/// Values in the account strip are independent of the open task list. Missing
/// readings are distinct from a measured 0% or $0.00.
struct AgentInfo: Decodable, Identifiable {
    static let names = ["Codex", "Claude Code", "ZCode", "Antigravity"]
    let agent: String
    var available: Bool?
    var canStart: Bool?
    var detected: Bool?
    var quota, weekly, costUsd: Double?
    var quotaAt, weeklyAt, resetAt, weeklyResetAt: Double?
    var tokens: UInt64?
    var usageError, hint, source: String?

    var id: String { agent }
    var iconName: String { agent == "Claude Code" ? "claude" : agent.lowercased() }
    var primary: Int? { Self.percent(quota) }
    var secondary: Int? { Self.percent(weekly) }
    var leadingPercent: Int? { primary ?? secondary }
    var stripValue: String? {
        if let primary { return "\(primary)%" }
        if let secondary { return "周 \(secondary)%" }
        return price
    }
    var stripWidth: CGFloat {
        guard let text = stripValue else { return 30 }
        return text.count > 4 ? 88 : 73
    }
    var price: String? {
        guard let usd = costUsd, usd.isFinite, usd >= 0 else { return nil }
        return usd > 0 && usd < 0.01 ? "<$0.01" : String(format: "$%.2f", usd)
    }
    var subtitle: String {
        if available == true { return canStart == true ? "可新建" : "已检测到 CLI" }
        return detected == true ? "已发现记录" : "未检测到"
    }
    var summary: String {
        var labels = [agent]
        if let primary { labels.append("5 小时剩余 \(primary)%") }
        if let secondary { labels.append("周额度剩余 \(secondary)%") }
        if let price { labels.append("费用 \(price)") }
        if labels.count == 1 { labels.append("暂无额度或费用") }
        return labels.joined(separator: " · ")
    }
    private static func percent(_ number: Double?) -> Int? {
        guard let number, (0...100).contains(number) else { return nil }
        return Int(number.rounded(.down))
    }
    static func time(_ epoch: Double?) -> String? {
        guard let epoch, epoch > 0 else { return nil }
        let date = Date(timeIntervalSince1970: epoch)
        return DateFormatter.localizedString(from: date,
            dateStyle: Calendar.current.isDateInToday(date) ? .none : .short, timeStyle: .short)
    }
}

struct Snapshot: Decodable {
    let sessions: [Session]
    let notice: String
    let revision: UInt64
    let demo, watching: Bool
    var providers: [AgentInfo]?
    var refreshing: Bool?

    static let empty = Snapshot(sessions: [], notice: "", revision: 0, demo: false, watching: false)
    var pending: Int { sessions.filter(\.pending).count }
    var running: Int { sessions.filter { $0.status == "running" }.count }
    var sorted: [Session] {
        func rank(_ s: Session) -> Int { s.pending ? 0 : s.status == "running" ? 1 : 2 }
        return sessions.sorted { a, b in
            if rank(a) != rank(b) { return rank(a) < rank(b) }
            if a.updated != b.updated { return a.updated > b.updated }
            return a.id < b.id
        }
    }
    var agents: [AgentInfo] {
        AgentInfo.names.map { name in
            if let item = providers?.first(where: { $0.agent == name }) { return item }
            // Older demo snapshots only carried per-session readings.
            var item = AgentInfo(agent: name)
            if demo {
                item.quota = sessions.first { $0.agent == name && (0...100).contains($0.quota) }?.quota
            }
            return item
        }
    }
    var stripAgents: [AgentInfo] {
        let active = agents.filter { agent in
            agent.stripValue != nil || agent.detected == true || agent.canStart == true ||
            sessions.contains { $0.agent == agent.agent }
        }
        return active.isEmpty ? agents : active
    }
    func find(_ key: RequestKey) -> Session? {
        sessions.first { $0.key == key }
    }
}

enum HubClient {
    struct Failure: LocalizedError {
        let message: String
        var errorDescription: String? { message }
    }
    private struct Response: Decodable { let ok: Bool; let error: String? }

    @discardableResult
    static func call(_ op: String, _ fields: [String: Any] = [:]) throws -> Data {
        var object = fields
        object["op"] = op
        let bytes = try JSONSerialization.data(withJSONObject: object)
        let input = String(decoding: bytes, as: UTF8.self)
        guard let out = input.withCString({ hub_request($0) }) else {
            throw Failure(message: "未收到本机服务响应。")
        }
        defer { hub_free(out) }
        let data = Data(String(cString: out).utf8)
        let response = try JSONDecoder().decode(Response.self, from: data)
        if !response.ok { throw Failure(message: response.error ?? "本次操作未完成。") }
        return data
    }

    static func snapshot() throws -> Snapshot {
        try JSONDecoder().decode(Snapshot.self, from: call("snapshot"))
    }
}
