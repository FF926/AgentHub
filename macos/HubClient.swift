import Foundation

/// Keep opaque request identifiers attached to the exact card that was opened.
/// Distinct requests on the same thread never share a draft or an approval.
struct RequestKey: Hashable {
    let id: String
    let request: String
}

struct HistoryMessage: Decodable, Equatable {
    struct Markdown: Decodable, Equatable {
        struct Run: Decodable, Equatable {
            let start, len, style: Int
        }
        struct Link: Decodable, Equatable {
            let start, len: Int
            let kind, target: String
        }
        let text: String
        let runs: [Run]
        // Shared parser supplies UTF-16 [start, end) pairs, excluding padding.
        let tables: [[[[Int]]]]?
        var links: [Link]? = nil
    }

    let role: String
    let text: String
    let at: Double
    var md: Markdown?
    var workSummary: String? = nil
    var workSeconds: UInt64? = nil

    var mine: Bool { role == "user" }
    var displayTime: String? { AgentInfo.time(at) }
}

struct Session: Decodable, Identifiable {
    let id, agent, project, cwd, status, summary, detail, request: String
    let sourceId, sessionId: String?
    let turnId, verifiedTurn: String?
    let liveHook, zLocalActivity, maintenance: Bool?
    let relay, replyHint, verifyError, lastUser, lastAssistant: String?
    let title, delivery, deliveryHint: String?
    let verified: Bool?
    let canOpen, nativePending: Bool?
    let nativeKey, nativeOpen, nativeHint: String?
    var canOpenOriginal: Bool {
        canOpen == true && nativeKey?.isEmpty == false && nativeOpen != "pending"
    }
    // A prompt can be delivered by a different adapter than the transcript.
    // Never infer identity from a title, a path or a short display suffix.
    func sameConversation(as prior: Session) -> Bool {
        guard !agent.isEmpty, agent == prior.agent else { return false }
        if sourceId?.isEmpty != false || prior.sourceId?.isEmpty != false {
            return !id.isEmpty && id == prior.id && sourceId == prior.sourceId && cwd == prior.cwd
        }
        return sourceId == prior.sourceId && agyOrigin == prior.agyOrigin &&
            (sessionId?.isEmpty != false || prior.sessionId?.isEmpty != false || sessionId == prior.sessionId) &&
            (cwd.isEmpty || prior.cwd.isEmpty || cwd == prior.cwd)
    }
    let agyOrigin: String?
    let hookAt: UInt64?
    let history: [HistoryMessage]?
    let historyMore, historyLoading: Bool?
    let historyLimit: Int?
    let historyHint: String?
    let options: [String]
    let optionDescriptions: [String]?
    let questionHeader, questionPreview: String?
    let questionIndex, questionCount: Int?
    let canSkip, canReturn: Bool?
    let queueOrder, deadlineMs: UInt64?
    let approvalTarget, skipHint: String?
    let highRisk: Bool?
    let risk, severity: String?
    let canText, canReply, readonly: Bool
    let step, total: Int
    let tokens: UInt64
    let costUsd: Double?
    let turnDurationSec: UInt64?
    let liveActivity: String?
    var reportedCost: String? { AgentInfo.usd(costUsd) }
    // A client can still report the previous turn's completion while
    // confirming delivery of a new prompt. Only change its presentation.
    var showsCompletion: Bool { status == "done" && liveActivity == nil && !sendingDesktop }
    var showsActivity: Bool { status == "running" || (status == "done" && !showsCompletion) }
    var turnDuration: String? {
        guard showsCompletion, let value = turnDurationSec, value > 0 else { return nil }
        return Self.formatDuration(value)
    }
    static func formatDuration(_ value: UInt64) -> String {
        return value < 60 ? "\(value)秒" : "\(value / 60)分钟 \(value % 60)秒"
    }
    let quota, updated: Double

    var key: RequestKey { RequestKey(id: id, request: request) }
    var pending: Bool { status == "question" || status == "approval" }
    // A passive notification or a continuation token is never itself an answer channel.
    var interactive: Bool {
        guard pending, !readonly, !request.isEmpty, !id.isEmpty, !channelBusy,
              !continuationRoute, !summary.isEmpty else { return false }
        if status == "approval" { return detail.contains { !$0.isWhitespace } }
        return !options.isEmpty || canText || canSkipQuestion || canReturn == true
    }
    var activeWaiting: Bool {
        pending && (interactive || nativePending == true) && remainingSeconds() != 0
    }
    var canSkipQuestion: Bool { status == "question" && canSkip == true }
    var skipExplanation: String {
        guard canSkipQuestion else { return "" }
        if let hint = skipHint, !hint.isEmpty { return hint }
        return "向原请求提交跳过"
    }
    // Wall time is only a UI limit. The originating adapter must independently
    // check identity and its monotonic deadline before accepting any decision.
    func remainingSeconds(at now: Date = Date()) -> Int? {
        guard let deadlineMs else { return nil }
        let deadline = Date(timeIntervalSince1970: Double(deadlineMs) / 1_000)
        return max(0, Int(ceil(deadline.timeIntervalSince(now))))
    }
    var answerCount: Int { options.count + (canText ? 1 : 0) }
    func explanation(_ index: Int) -> String {
        guard let lines = optionDescriptions, lines.indices.contains(index) else { return "" }
        return lines[index]
    }
    var originalDesktop: Bool {
        relay == "desktop" && (agent == "ZCode" || (agent == "Antigravity" && agyOrigin == "app"))
    }
    var localZCode: Bool {
        agent == "ZCode" && sourceId?.hasPrefix("zcode:") == true && !pending
    }
    var zSupplement: Bool { localZCode && relay == "zHook" }
    var zQueued: Bool { localZCode && relay == "zPending" }
    var sendingDesktop: Bool { delivery == "pending" }
    var conversationTitle: String {
        if let name = title?.trimmingCharacters(in: .whitespacesAndNewlines), !name.isEmpty, name != promptPreview, name != project { return name }
        return agent + " · #" + threadTag
    }
    var promptPreview: String {
        Self.preview(lastUser ?? "")
    }
    // The list only has one line. Bound string work during scrolling even
    // when a complete Markdown response is available in the conversation.
    private static func preview(_ text: String) -> String {
        let head = text.prefix(512)
        let value = head.split(whereSeparator: { $0.isWhitespace }).joined(separator: " ")
        return head.endIndex == text.endIndex ? value : value + "…"
    }
    // Progress messages can follow an asynchronous question. Keep its
    // redacted text separate from history and from live answer options.
    var nativeQuestion: String? {
        guard nativePending == true, readonly, status == "question", let questionPreview,
              !questionPreview.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
        return questionPreview
    }
    var updatePreview: String {
        if let nativeQuestion { return Self.preview(nativeQuestion) }
        if status == "done" || summary.isEmpty, let lastAssistant {
            let latest = lastAssistant.drop(while: { $0 == "#" || $0 == "*" || $0.isWhitespace })
            if !latest.isEmpty { return Self.preview(String(latest.prefix(513))) }
        }
        return Self.preview(summary)
    }
    var externalAgy: Bool {
        agent == "Antigravity" && agyOrigin?.isEmpty == false &&
            ["agyCheck", "agyChecking", "agyUnsupported", "agyResume"].contains(relay ?? "")
    }
    // Keep the native scroll view anchored when the same external row gains
    // a fresh request token. Sends still bind to the actual key, never this one.
    var panelIdentity: RequestKey {
        guard !pending, externalAgy || originalDesktop || agent == "ZCode" || agent == "Codex",
              let sourceId, !sourceId.isEmpty else { return key }
        return RequestKey(id: id, request: "history/" + (agyOrigin ?? agent) + "/" + sourceId)
    }
    var agyLabel: String? {
        guard agent == "Antigravity", externalAgy || originalDesktop else { return nil }
        switch agyOrigin {
        case "cli": return "CLI"
        case "app": return "App"
        case "ide": return "IDE"
        default: return "本机"
        }
    }
    var canCheckAgy: Bool {
        externalAgy && agyOrigin == "cli" && relay == "agyCheck" && !request.isEmpty
    }
    var editable: Bool {
        guard !readonly, !request.isEmpty, relay != "queued", !sendingDesktop else { return false }
        if relay == "zPending" || relay == "sending" || verifying { return false }
        if usesCodexWriter {
            return verified == true && !pending && canReply && canText && knownTurn != nil
        }
        if relay == "zHook" {
            guard zSupplement, let sid = sessionId, !sid.isEmpty, sourceId == "zcode:" + sid else { return false }
            return status == "running" && verified == true && canText && canReply && !cwd.isEmpty
        }
        if relay == "desktop" {
            return originalDesktop && sourceId?.isEmpty == false && canText && canReply && !pending
        }
        if externalAgy {
            return agyOrigin == "cli" && relay == "agyResume" && verified == true &&
                canReply && cwd.hasPrefix("/") && !cwd.hasPrefix("//") && !pending
        }
        return (status == "question" && canText) ||
            ((status == "done" || status == "running") && canReply)
    }
    var verifying: Bool { relay == "verifying" || relay == "agyChecking" }
    var canVerify: Bool {
        agent == "Codex" && verified != true && !request.isEmpty &&
        (relay == "verify" || relay == "queue" || relay == "resume")
    }
    var channelBusy: Bool { verifying || relay == "sending" || relay == "queued" || sendingDesktop }
    var continuationRoute: Bool {
        zSupplement || originalDesktop || ["resume", "queue", "enqueue", "delivered", "agyResume"].contains(relay ?? "")
    }
    var usesCodexWriter: Bool { agent == "Codex" && (relay == "enqueue" || relay == "delivered") }
    var checkingReply: Bool { canVerify || canCheckAgy || verifying }

    // A single explicit send may follow read-only verification of this exact
    // thread. Never let an interaction, different project or later turn inherit it.
    func acceptsVerifiedReply(from prior: Session) -> Bool {
        guard verified == true, editable, !request.isEmpty, request != prior.request,
              !pending, verifyError?.isEmpty != false, follows(prior), sameConversation(as: prior),
              let sid = sessionId, !sid.isEmpty else { return false }
        if agent == "Codex" {
            return sourceId == "codex:" + sid && knownTurn != nil &&
                (usesCodexWriter || relay == "resume" || relay == "queue")
        }
        return externalAgy && agyOrigin == "cli" && relay == "agyResume" && sourceId == "antigravity:" + sid
    }
    var removable: Bool { !channelBusy && ["done", "idle", "stale", "error"].contains(status) }
    var threadTag: String {
        String((sourceId.flatMap { $0.isEmpty ? nil : $0 } ?? id).suffix(8))
    }
    var knownTurn: String? {
        [verifiedTurn, turnId].compactMap { $0 }.first { !$0.isEmpty }
    }
    // A conversation can outlive its current turn. This only moves the
    // transcript and the unsent draft, never a send intent or a decision.
    func continuesTranscript(_ prior: Session) -> Bool {
        guard !pending, !prior.pending, !id.isEmpty, !prior.id.isEmpty,
              sameConversation(as: prior) else { return false }
        if id != prior.id {
            guard agent == "Codex", nativePending != true, prior.nativePending != true,
                  let sid = sessionId, !sid.isEmpty, sid == prior.sessionId,
                  sourceId == "codex:" + sid, !cwd.isEmpty, cwd == prior.cwd else { return false }
        } else if follows(prior) { return true }
        guard nativePending != true, prior.nativePending != true,
              cwd == prior.cwd, sourceId == prior.sourceId else { return false }
        return ["running", "done", "stale", "error"].contains(status)
            && ["running", "done", "stale", "error"].contains(prior.status)
    }

    // Only a verified channel transition on the same turn may complete
    // an explicitly initiated send. A new turn requires a fresh user action.
    func follows(_ old: Session) -> Bool {
        if localZCode || old.localZCode || originalDesktop || old.originalDesktop || sendingDesktop || old.sendingDesktop {
            return id == old.id && agent == old.agent && sourceId?.isEmpty == false &&
                sourceId == old.sourceId && agyOrigin == old.agyOrigin && !pending && !old.pending &&
                (cwd == old.cwd || cwd.isEmpty || old.cwd.isEmpty)
        }
        if let turn = knownTurn, let prior = old.knownTurn, turn != prior { return false }
        if externalAgy || old.externalAgy {
            // ACP can supply a verified directory that wasn't present in the log.
            return externalAgy && old.externalAgy && id == old.id &&
                agyOrigin == old.agyOrigin && sourceId?.isEmpty == false && sourceId == old.sourceId &&
                (cwd == old.cwd || (old.cwd.isEmpty && verified == true)) && !pending && !old.pending
        }
        let channels = ["queue", "resume", "verify", "verifying", "enqueue", "sending", "delivered"]
        return id == old.id && agent == "Codex" && old.agent == agent &&
            sourceId?.isEmpty == false && sourceId == old.sourceId && !cwd.isEmpty && cwd == old.cwd &&
            channels.contains(relay ?? "") && channels.contains(old.relay ?? "") &&
            !pending && !old.pending
    }
    var replyTitle: String {
        if nativePending == true { return "查看待办" }
        if zQueued { return "等待补充" }
        if zSupplement && editable { return "本轮结束时补充" }
        if sendingDesktop { return "发送中…" }
        if originalDesktop && editable { return "发到原会话" }
        if relay == "verify" || canCheckAgy { return "连接原会话" }
        if relay == "agyResume" && editable { return "继续原会话" }
        if relay == "agyUnsupported" { return "查看对话" }
        if verifying { return "连接中…" }
        if relay == "sending" { return "发送中…" }
        if usesCodexWriter { return status == "running" ? "补充指令" : "发到原会话" }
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
        if nativePending == true {
            return replyHint.flatMap { $0.isEmpty ? nil : $0 } ?? "原客户端正在等你回答。"
        }
        if let hint = deliveryHint, !hint.isEmpty { return hint }
        if sendingDesktop { return "正在等待 \(agent) 确认接收…" }
        if delivery == "accepted" { return "\(agent) 已接收，执行结果请看对话。" }
        if delivery == "rejected" { return "原会话未接收，草稿已保留。" }
        if delivery == "unknown" { return "未收到回执，请先检查原会话，避免重复发送。" }
        if originalDesktop {
            if let hint = replyHint, !hint.isEmpty { return hint }
            return "消息将直接发送到当前桌面会话。"
        }
        if let error = verifyError, !error.isEmpty { return error }
        if let hint = replyHint, !hint.isEmpty { return hint }
        if externalAgy {
            if verifying { return "正在核对原会话与工作目录…" }
            if canCheckAgy { return "发送时自动核对原会话。" }
            if editable { return "将继续已核对的 Antigravity CLI 会话。" }
            return "可复制草稿到原窗口，或另建独立会话。"
        }
        if relay == "queued" { return "已排队，当前任务结束后将在本机继续会话。" }
        if relay == "queue" { return "等原任务结束后，再通过本机命令行继续会话，可能消耗额度。" }
        if relay == "resume" { return "使用本机命令行继续此会话，可能消耗额度。" }
        if relay == "steer" { return "发送给正在运行的任务。" }
        return readonly ? "此来源仅提供状态通知，请在原客户端处理。" : ""
    }
    var statusTitle: String {
        if nativePending == true { return "原端待答" }
        if zQueued { return "等待补充" }
        if delivery == "handedOff" { return "已交给回调" }
        if sendingDesktop { return "发送中" }
        if delivery == "rejected" { return "未接收" }
        if delivery == "unknown" { return "未确认送达" }
        if relay == "sending" { return "发送中" }
        if relay == "delivered" { return "已交给 Codex" }
        if relay == "queued" { return "已排队" }
        switch status {
        case "question": return "待回答"
        case "approval": return AgentVisualState.from(session: self).palette.label
        case "done": return showsCompletion ? "已完成" : AgentVisualState.running.palette.label
        case "running": return AgentVisualState.running.palette.label
        case "error": return "异常"
        case "idle": return "近期"
        default: return liveHook == true ? "通知" : "已断开"
        }
    }
    var lastUpdate: String {
        guard updated > 0 else { return "" }
        let date = Date(timeIntervalSince1970: updated)
        return DateFormatter.localizedString(from: date,
            dateStyle: Calendar.current.isDateInToday(date) ? .none : .short, timeStyle: .short)
    }

}
struct NotificationOptions: Decodable, Equatable {
    var sound = true
    var effect = "breathe"
    var popup = true
    var banner = true
    var popupWaiting = true
    var popupDone = true
    var showCounts = true
    var showUsage = false
    var island = true

    // Older snapshots lack the motion and popup controls. Preserve the user's
    // existing per-event preferences instead of failing the whole snapshot.
    enum CodingKeys: String, CodingKey {
        case sound, effect, popup, banner, popupWaiting, popupDone, showCounts, showUsage, island
    }
    init() {}
    init(from decoder: Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        sound = try values.decodeIfPresent(Bool.self, forKey: .sound) ?? sound
        effect = try values.decodeIfPresent(String.self, forKey: .effect) ?? effect
        popup = try values.decodeIfPresent(Bool.self, forKey: .popup) ?? popup
        banner = try values.decodeIfPresent(Bool.self, forKey: .banner) ?? banner
        popupWaiting = try values.decodeIfPresent(Bool.self, forKey: .popupWaiting) ?? popupWaiting
        popupDone = try values.decodeIfPresent(Bool.self, forKey: .popupDone) ?? popupDone
        showCounts = try values.decodeIfPresent(Bool.self, forKey: .showCounts) ?? showCounts
        showUsage = try values.decodeIfPresent(Bool.self, forKey: .showUsage) ?? showUsage
        island = try values.decodeIfPresent(Bool.self, forKey: .island) ?? island
    }

    func expands(waiting: Bool) -> Bool { popup && (waiting ? popupWaiting : popupDone) }
}

/// Only the core issues notices. Resolve against a live row again on click.
struct HubAlert: Decodable, Equatable {
    let id, request, kind: String
    let seq: UInt64
    var key: RequestKey { RequestKey(id: id, request: request) }
    var waiting: Bool { kind == "waiting" }

    func resolve(_ snapshot: Snapshot) -> Session? {
        guard let row = snapshot.find(key), snapshot.visibleSession(row) else { return nil }
        if waiting { return row.activeWaiting ? row : nil }
        return kind == "done" && row.status == "done" && !row.sendingDesktop ? row : nil
    }
}

/// An amount has no denominator. It must never fill a percentage meter, even
/// when the number happens to be between zero and one hundred.
enum QuotaReading: Equatable {
    case percent(Int), amount(UInt64)

    // Apply alerts to the same integer the user sees. An absolute count
    // cannot be converted to a percentage, but zero still means exhausted.
    enum Level { case regular, low, critical }
    var lowRemaining: Int? {
        switch self {
        case .percent(let value) where (0...25).contains(value): return value
        case .amount(0): return 0
        default: return nil
        }
    }
    var level: Level {
        guard let lowRemaining else { return .regular }
        return lowRemaining <= 10 ? .critical : .low
    }

    var percent: Int? {
        if case .percent(let value) = self { return value }
        return nil
    }
    var usageText: String {
        if let p = percent { return "已用 \(100 - p)% · 剩余 \(p)%" }
        return "剩余 \(text)"
    }
    var text: String {
        switch self {
        case .percent(let value): return "\(value)%"
        case .amount(let value): return String(value)
        }
    }
    var compact: String {
        if case .amount(let value) = self { return value >= 10_000 ? "余 9999+" : "余 \(value)" }
        return text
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
    var quotaAmount, weeklyAmount: UInt64?
    var quotaAt, weeklyAt, resetAt, weeklyResetAt: Double?
    var tokens: UInt64?
    var usageError, hint, source: String?
    var quotaLabel, weeklyLabel, usageDetail: String?
    var expiresAt, detailAt, detailExpiresAt: Double?
    var shortPeriod: String { quotaLabel.flatMap { $0.isEmpty ? nil : $0 } ?? "5 小时" }
    var longPeriod: String { weeklyLabel.flatMap { $0.isEmpty ? nil : $0 } ?? "每周" }
    var shortCaption: String { shortPeriod == "5 小时" ? "5h" : shortPeriod }
    var longCaption: String { ["每周", "本周"].contains(longPeriod) ? "周" : longPeriod }
    private func current(_ value: Double?, _ amount: UInt64?, _ reset: Double?) -> QuotaReading? {
        let now = Date().timeIntervalSince1970
        if let end = expiresAt, end > 0, end <= now { return nil }
        if let end = reset, end > 0, end <= now { return nil }
        if let amount {
            guard agent == "Antigravity", Self.percent(value) == nil else { return nil }
            return .amount(amount)
        }
        return Self.percent(value).map(QuotaReading.percent)
    }
    var detail: String? {
        let now = Date().timeIntervalSince1970
        if let end = expiresAt, end > 0, end <= now { return nil }
        if let end = detailExpiresAt, end > 0, end <= now { return nil }
        guard let detail = usageDetail?.trimmingCharacters(in: .whitespacesAndNewlines),
              !detail.isEmpty else { return nil }
        return detail
    }
    var updatedAt: Double? {
        [primary != nil ? quotaAt : nil, secondary != nil ? weeklyAt : nil,
         detail != nil ? detailAt : nil].compactMap { $0 }.max()
    }

    var id: String { agent }
    var primary: QuotaReading? { current(quota, quotaAmount, resetAt) }
    var secondary: QuotaReading? { current(weekly, weeklyAmount, weeklyResetAt) }
    // Keep a healthy pair on the normal short-period view, but never hide a
    // tighter weekly limit. Keep the caption, arc and text on the same period.
    private var stripReading: (value: QuotaReading, weekly: Bool)? {
        let first = primary, second = secondary
        guard let first else { return second.map { ($0, true) } }
        if let second, let remaining = second.lowRemaining, remaining < (first.lowRemaining ?? Int.max) {
            return (second, true)
        }
        return (first, false)
    }
    var leading: QuotaReading? { stripReading?.value }
    var stripValue: String? {
        guard let reading = stripReading else { return price }
        return reading.weekly ? "\(longCaption) \(reading.value.compact)" : reading.value.compact
    }
    var price: String? { Self.usd(costUsd) }
    static func usd(_ amount: Double?) -> String? {
        guard let usd = amount, usd.isFinite, usd >= 0 else { return nil }
        return usd > 0 && usd < 0.01 ? "<$0.01" : String(format: "$%.2f", usd)
    }
    var subtitle: String {
        if available == true { return canStart == true ? "可新建" : "已检测到 CLI" }
        if leading != nil { return "已读额度" }
        if detail != nil { return "已读明细" }
        return detected == true ? "已发现记录" : "未检测到"
    }
    var summary: String {
        var labels = [agent]
        if let primary { labels.append("\(shortPeriod)剩余 \(primary.text)") }
        if let secondary { labels.append("\(longPeriod)剩余 \(secondary.text)") }
        if leading == nil, let detail { labels.append(detail) }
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

/// Stable core projection. It contains no task text or message history.
struct PetStatus: Decodable, Equatable {
    var display: [String:Int]? = nil
    let pose: UInt8
    let cue: String
    let count, running: Int
    let theme, mode, name: String
    let revision: UInt64
    let hasCustom: Bool
    var state, id, request: String?
    var mood: Int? = nil
}

/// The shared core selects one activity, including the short-lived completion.
/// Do not promote old transcript rows when nothing is currently active.
struct IslandActivity: Equatable {
    enum Phase: String {
        case running, question, approval, done

        var label: String {
            switch self {
            case .running: return visualState.palette.label
            case .question: return "待回答"
            case .approval: return "待审批"
            case .done: return "已完成"
            }
        }
    }
    let key: RequestKey
    let phase: Phase
    let agent: String
    let progress: Double?
    let fraction: String?

    init?(_ snapshot: Snapshot) {
        guard let pet = snapshot.pet,
              let state = pet.state, let phase = Phase(rawValue: state),
              let id = pet.id, !id.isEmpty, let request = pet.request,
              let row = snapshot.find(RequestKey(id: id, request: request)),
              snapshot.visibleSession(row), row.status == state, !row.pending || row.activeWaiting else { return nil }
        self.key = row.key
        self.agent = row.agent
        self.phase = phase
        if phase == .running, row.total > 0, (0...row.total).contains(row.step) {
            progress = Double(row.step) / Double(row.total)
            fraction = snapshot.options.showCounts ? "\(row.step)/\(row.total)" : nil
        } else {
            progress = nil
            fraction = nil
        }
    }
}

/// Select and label the actual buttons once. Drawing, hit targets and the
/// window's compact endpoint must agree even when a badge replaces a value.
struct StripMetrics {
    struct Slot: Identifiable {
        enum ID: Hashable { case session(RequestKey), agent(String) }
        let row: Session?
        let item: AgentInfo
        let badge: Snapshot.Badge
        let value: String?
        var id: ID {
            if let row { return .session(row.key) }
            return .agent(item.agent)
        }

        init(row: Session?, item: AgentInfo, badge: Snapshot.Badge, numbers: Bool) {
            self.row = row
            self.item = item
            self.badge = badge
            value = numbers && badge.count == 0 ? item.stripValue : nil
        }
    }
    let slots: [Slot]
    let sessions: [Session]
    let agents: [AgentInfo]
    let quotaOnly: Bool
    let activity: IslandActivity?
    let showUsage: Bool

    init(_ snapshot: Snapshot, unread: [RequestKey] = []) {
        // Pick live turns before applying the six-slot limit. Read history
        // stays in the list, but must not mask another account's quota.
        let unseen = Set(unread)
        let live = snapshot.sorted.lazy.filter { row in
            row.pending || row.showsActivity || row.sendingDesktop || row.status == "error" ||
            row.delivery == "unknown" || row.delivery == "rejected" || unseen.contains(row.key)
        }
        quotaOnly = live.isEmpty
        sessions = snapshot.options.island ? Array(live.prefix(6)) : []
        agents = quotaOnly ? snapshot.idleMeters : snapshot.stripAgents
        activity = snapshot.options.island ? IslandActivity(snapshot) : nil
        let numbers = snapshot.options.showUsage
        showUsage = numbers
        if !sessions.isEmpty {
            var items = sessions.map { row in
                let count = row.pending || unseen.contains(row.key) ? 1 : 0
                return Slot(row: row, item: snapshot.account(for: row),
                            badge: .init(count: count, waiting: row.pending), numbers: numbers)
            }
            if items.count < 6, !items.contains(where: { $0.item.agent == "ZCode" }),
               let z = snapshot.idleZCode {
                items.append(Slot(row: nil, item: z, badge: .init(count: 0, waiting: false), numbers: numbers))
            }
            slots = items
        } else {
            let marked = snapshot.sessions.filter {
                ($0.pending || unseen.contains($0.key)) && snapshot.visibleSession($0)
            }
            slots = agents.map { item in
                let rows = marked.filter { $0.agent == item.agent }
                return Slot(row: nil, item: item,
                            badge: .init(count: rows.count, waiting: rows.contains(where: \.pending)), numbers: numbers)
            }
        }
    }
}

struct Snapshot: Decodable {
    func account(for row: Session) -> AgentInfo {
        if let item = providers?.first(where: { $0.agent == row.agent }) { return item }
        return AgentInfo(agent: row.agent, quota: (0...100).contains(row.quota) ? row.quota : nil)
    }
    struct Desktop: Decodable {
        let agyInstalled, agyConnected, zcodeConnected: Bool
        let zcodePath, version, agyHint, zcodeHint, diagnosis: String?
        let zcodeWritable: Int?
        let agyReviewInstalled, zReviewInstalled: Bool?
        let zcodeInline, zReplyInstalled, zReviewLegacy: Bool?
        let codexHookInstalled: Bool?
        let codexHookConfig, codexLive: String?
    }
    let sessions: [Session]
    let notice: String
    let revision: UInt64
    let demo, watching: Bool
    var providers: [AgentInfo]?
    var refreshing: Bool?
    var refreshingAgent: String?
    var refreshingAll: Bool?
    var desktop: Desktop?
    var pet: PetStatus?
    var notifications: NotificationOptions?
    var alerts: [HubAlert]?
    var alertSeq: UInt64?
    var options: NotificationOptions { notifications ?? NotificationOptions() }

    static let empty = Snapshot(sessions: [], notice: "", revision: 0, demo: false, watching: false)
    var pending: Int { sessions.filter(\.pending).count }
    // Use the same arrival order as Windows. Stable sorting keeps the core's
    // order for an older snapshot with missing or tied sequence numbers.
    private func earlierRequest(_ a: Session, _ b: Session) -> Bool {
        (a.queueOrder ?? .max) < (b.queueOrder ?? .max)
    }
    var requests: [Session] {
        sessions.filter(\.interactive).sorted(by: earlierRequest)
    }
    var nextWaiting: Session? {
        requests.first(where: { $0.activeWaiting }) ??
            sessions.first(where: { $0.activeWaiting && $0.nativePending == true })
    }
    var running: Int { sessions.filter { $0.showsActivity && visibleSession($0) }.count }
    var sorted: [Session] {
        func rank(_ s: Session) -> Int {
            if s.pending { return s.interactive ? 0 : 1 }
            return s.showsActivity ? 2 : 3
        }
        return sessions.filter(visibleSession).sorted { a, b in
            let left = rank(a), right = rank(b)
            if left != right { return left < right }
            if left == 0 { return earlierRequest(a, b) }
            if a.updated != b.updated { return a.updated > b.updated }
            return a.id < b.id
        }
    }
    func nextExpiry(after now: TimeInterval) -> TimeInterval? {
        let quotas = (providers ?? []).flatMap { [$0.expiresAt, $0.resetAt, $0.weeklyResetAt, $0.detailExpiresAt] }
            .compactMap { $0 }
        let deadlines = sessions.filter(\.pending).compactMap(\.deadlineMs).map { Double($0) / 1_000 }
        return (quotas + deadlines).filter { $0 > now }.min()
    }
    struct Badge: Equatable {
        let count: Int
        let waiting: Bool
    }
    var companionBadge: Badge {
        let due = pet?.count ?? requests.count
        return Badge(count: due, waiting: due > 0)
    }
    var refreshTitle: String? {
        guard refreshing == true else { return nil }
        if let name = refreshingAgent, AgentInfo.names.contains(name) { return "正在刷新 \(name)…" }
        return "正在刷新用量…"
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
    private func online(_ name: String) -> Bool {
        switch name {
        case "ZCode": return desktop?.zcodeConnected == true
        case "Antigravity": return desktop?.agyConnected == true
        default: return false
        }
    }
    // Keep the raw snapshot for draft reconciliation if a transport drops.
    // The launcher can still use CLI detection independently of this list.
    func visibleSession(_ row: Session) -> Bool {
        if demo || row.pending || row.sendingDesktop { return true }
        if row.status == "stale" { return false }
        if row.originalDesktop && row.verified == true { return true }
        if row.liveHook == true || row.zSupplement || row.delivery == "handedOff" { return true }
        // A desktop database may outlive the signed-in app. A managed CLI
        // task and an observed Codex/Claude log do not require that bridge.
        if (row.agent == "ZCode" && row.sourceId?.hasPrefix("zcode:") == true) ||
            (row.agent == "Antigravity" && row.agyOrigin == "app") {
            return online(row.agent) || (row.localZCode && watching &&
                (row.zLocalActivity == true || desktop?.zReplyInstalled == true))
        }
        return true
    }
    var visibleAgents: [AgentInfo] {
        var seen = Set(AgentInfo.names)
        let observed = (providers ?? []).filter { seen.insert($0.agent).inserted }
        return (agents + observed).filter { item in
            demo || online(item.agent) ||
            sessions.contains { $0.agent == item.agent && visibleSession($0) }
        }
    }
    // A valid reading is useful even before a conversation has been opened.
    // It never makes an offline session visible or enables a reply.
    var idleZCode: AgentInfo? {
        guard !demo, desktop?.zcodeConnected == true ||
            (watching && (desktop?.zReplyInstalled == true || desktop?.zReviewLegacy == true || desktop?.zcodeInline == true))
        else { return nil }
        return (agents + (providers ?? [])).first { $0.agent == "ZCode" }
    }
    var idleMeters: [AgentInfo] {
        var seen = Set<String>()
        let candidates = (agents + (providers ?? [])).filter { seen.insert($0.agent).inserted }
        var readings = candidates.filter { $0.leading != nil }
        if let z = idleZCode, !readings.prefix(6).contains(where: { $0.agent == "ZCode" }) {
            readings = Array((readings.isEmpty ? stripAgents : readings).filter { $0.agent != "ZCode" }.prefix(5)) + [z]
        }
        if !readings.isEmpty { return Array(readings.prefix(6)) }
        let visible = stripAgents
        if !visible.isEmpty { return visible }
        return Array(candidates.filter { $0.available == true || $0.detected == true }.prefix(6))
    }
    func hasMeter(_ name: String) -> Bool {
        stripAgents.contains { $0.agent == name } || idleMeters.contains { $0.agent == name }
    }
    var stripAgents: [AgentInfo] {
        let items = visibleAgents
        guard items.count > AgentInfo.names.count else { return items }
        // Prioritize live work when observed clients share the six shortcuts.
        // The full list and usage page remain unbounded.
        let order = sorted.map { $0.agent }
        let ranked = items.sorted { lhs, rhs in
            let a = order.firstIndex(of: lhs.agent) ?? Int.max
            let b = order.firstIndex(of: rhs.agent) ?? Int.max
            return a < b
        }
        return Array(ranked.prefix(6))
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
    private struct Response: Decodable {
        let ok: Bool
        let error: String?
        let unchanged: Bool?
    }
    struct SetupResponse: Decodable {
        let message: String
        let path: String?
    }

    static func desktopSetup(_ action: String) throws -> SetupResponse {
        let data = try call("desktopSetup", ["action": action])
        return try JSONDecoder().decode(SetupResponse.self, from: data)
    }

    @discardableResult
    static func call(_ op: String, _ fields: [String: Any] = [:]) throws -> Data {
        try exchange(op, fields).data
    }

    private static func exchange(_ op: String, _ fields: [String: Any]) throws -> (data: Data, response: Response) {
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
        return (data, response)
    }

    /// Fetch a read-only context copy only after an explicit user choice.
    static func historyDraft(_ id: String) throws -> String {
        struct Preview: Decodable { let draft: String }
        let data = try call("historyDraft", ["id": id])
        let snippet = try JSONDecoder().decode(Preview.self, from: data).draft
        guard !snippet.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw Failure(message: "没有可带入的对话内容。")
        }
        return snippet
    }

    static func snapshot() throws -> Snapshot {
        try JSONDecoder().decode(Snapshot.self, from: call("snapshot"))
    }

    static func snapshot(ifRevision revision: UInt64) throws -> Snapshot? {
        let reply = try exchange("snapshot", ["ifRevision": revision])
        guard reply.response.unchanged != true else { return nil }
        return try JSONDecoder().decode(Snapshot.self, from: reply.data)
    }
}
