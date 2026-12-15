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
    let liveHook: Bool?
    let options: [String]
    let canText, canReply, readonly: Bool
    let step, total: Int
    let tokens: UInt64
    let quota, updated: Double

    var key: RequestKey { RequestKey(id: id, request: request) }
    var pending: Bool { status == "question" || status == "approval" }
    var editable: Bool {
        !readonly && ((status == "question" && canText) || (status == "done" && canReply))
    }
    var removable: Bool { ["done", "stale", "error"].contains(status) }
    var title: String {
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

struct Snapshot: Decodable {
    let sessions: [Session]
    let notice: String
    let revision: UInt64
    let demo, watching: Bool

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
    var latestQuota: [Session] {
        var seen = Set<String>()
        return sessions.sorted { $0.updated > $1.updated }
            .filter { (0...100).contains($0.quota) && seen.insert($0.agent).inserted }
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
