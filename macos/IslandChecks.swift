import Foundation
import AppKit

/// Exercises the same projections and navigation paths as the live bar.
/// Only --smoke-test calls this, with in-memory demonstration sessions.
@MainActor
enum IslandChecks {
    // Mirror tests/agent_state_matrix.rs. These are synthetic capabilities,
    // not a claim that every adapter actually emits every request type.
    private static let sources = [
        "Codex", "Claude Code", "Antigravity", "ZCode", "OpenCode",
        "Gemini CLI", "Qwen Code", "CodeBuddy", "TRAE CLI", "Kiro CLI",
        "Devin CLI", "Cursor", "Copilot CLI", "Kimi Code", "Mistral Vibe",
        "Cline", "Qoder", "Qoder CN", "CodeWhale", "Droid",
        "Oh My Pi", "Gajae Code", "DeepSeek Harness", "Grok Build", "Kilo Code",
        "Auggie", "MiniMax Code", "MiMo Code", "Goose", "Hermes",
        "Pi", "Step Code", "WorkBuddy", "WorkBuddy AI", "OpenClaw",
        "Raft", "Cindy", "Roo Code", "Amp", "TRAE",
        "TRAE CN", "QoderWork", "QwenWork", "iFlow CLI",
    ]

    static func session(_ agent: String, _ status: String, request: String = "q",
                        fields: [String: Any] = [:]) throws -> Session {
        var values: [String: Any] = [
            "id": "s", "sourceId": agent + ":same", "agent": agent, "project": "same",
            "cwd": "/Projects/Example", "request": request, "status": status, "readonly": true,
            "liveHook": true, "summary": "确认目标", "detail": "map", "options": ["是", "否"],
            "canText": true, "canReply": true, "step": 1, "total": 3,
            "quota": 63, "tokens": 0, "updated": 1
        ]
        values.merge(fields) { _, replacement in replacement }
        return try JSONDecoder().decode(Session.self, from: JSONSerialization.data(withJSONObject: values))
    }

    private static func frame(_ agent: String, _ rows: [Session], events: [HubAlert] = [],
                              sequence: UInt64 = 0) -> Snapshot {
        Snapshot(sessions: rows, notice: "", revision: sequence, demo: false, watching: true,
                 providers: [AgentInfo(agent: agent, quota: 63)], alerts: events, alertSeq: sequence)
    }

    private static func checkReadOnly(_ agent: String) throws {
        let hub = HubState(muted: true)
        let states: [(String, AgentVisualState)] = [
            ("idle", .idle), ("running", .running), ("question", .question), ("approval", .pending),
            ("done", .done), ("error", .error), ("stale", .idle)
        ]
        for (status, state) in states {
            let fail = HubClient.Failure(message: "\(agent) 只读会话的筛选或状态错误 \(status)")
            let row = try session(agent, status)
            let visible = status != "stale"
            let waiting = status == "approval" || status == "question"
            hub.receive(frame(agent, [row]), alert: false)
            hub.filter = 0
            let expected: [RequestKey] = visible ? [row.key] : []
            guard hub.listRows.map(\.key) == expected,
                  hub.sections(for: hub.listRows).flatMap(\.rows).map(\.key) == expected,
                  hub.snapshot.stripAgents.contains(where: { $0.agent == agent }) == visible,
                  hub.visualState(for: row) == state, !row.editable, !row.interactive,
                  hub.snapshot.requests.isEmpty, hub.snapshot.nextWaiting == nil else { throw fail }
            hub.choices[row.key] = 0
            hub.drafts[row.key] = "只读草稿"
            guard hub.answer(for: row) == nil else { throw fail }
            hub.filter = 1
            guard hub.listRows.count == (waiting ? 1 : 0) else { throw fail }
            hub.filter = 2
            guard hub.listRows.count == (status == "running" ? 1 : 0) else { throw fail }
            let idle = ["done", "idle", "stale"].contains(status)
            guard hub.strip.sessions.map(\.key) == (idle ? [] : expected),
                  hub.strip.quotaOnly == idle,
                  !idle || (hub.strip.agents.map(\.agent) == [agent] &&
                            hub.strip.agents.first?.leading?.percent == 63 && hub.strip.notchWidths == [30])
            else { throw fail }
            if !visible {
                hub.openSlot(row)
                guard !hub.expanded else { throw fail }
            }
        }
        let offline = try session(agent, "stale", fields: ["liveHook": false])
        guard AgentVisualState.from(session: offline) == .error else {
            throw HubClient.Failure(message: "\(agent) 断开状态错误")
        }
    }

    private static func checkRequests(_ agent: String) throws {
        let hub = HubState(muted: true)
        for status in ["approval", "question"] {
            let fail = HubClient.Failure(message: "\(agent) 原端或可交互请求分派错误 \(status)")
            let native = try session(agent, status, fields: ["nativePending": true, "canOpen": true, "nativeKey": "origin"])
            hub.receive(frame(agent, [native]), alert: false)
            guard native.canOpenOriginal, !native.interactive, native.activeWaiting,
                  hub.snapshot.requests.isEmpty, hub.snapshot.nextWaiting?.key == native.key,
                  hub.badge.count == 1, hub.badge.waiting else { throw fail }
            let live = try session(agent, status, request: "live", fields: ["readonly": false])
            hub.receive(frame(agent, [live]), alert: false)
            hub.openSlot(native)
            guard !hub.expanded, live.interactive, hub.snapshot.requests.map(\.key) == [live.key] else { throw fail }
            hub.openSlot(live)
            guard hub.page == .interaction(live.key), hub.expanded,
                  hub.preferredPanelSize == CGSize(width: 690, height: status == "question" ? 515 : 480)
            else { throw fail }
            if status == "question" {
                hub.selectInteraction(live.key, choice: 1)
                guard hub.answer(for: live) == "否", hub.foregroundVisualState == .question else { throw fail }
                hub.selectInteraction(live.key, choice: live.options.count)
                hub.drafts[live.key] = "自定义"
                guard hub.answer(for: live) == "自定义" else { throw fail }
            } else {
                guard hub.foregroundVisualState == .pending, hub.answer(for: live) == nil else { throw fail }
                let high = try session(agent, status, request: "live", fields: ["readonly": false, "highRisk": true])
                let changed = try session(agent, status, request: "live",
                                          fields: ["readonly": false, "highRisk": true, "detail": "map --changed"])
                hub.receive(frame(agent, [high]), alert: false)
                guard hub.foregroundVisualState == .highRisk, high.matchesHighRiskApproval(high),
                      !changed.matchesHighRiskApproval(high), !live.matchesHighRiskApproval(high) else { throw fail }
            }
            hub.openAllSessions()
            hub.collapse()
        }
    }

    private static func checkReadReceipts(_ agent: String) throws {
        let fail = HubClient.Failure(message: "\(agent) 通知去重、未读或重连错误")
        let hub = HubState(muted: true)
        let done = try session(agent, "done")
        let event = HubAlert(id: done.id, request: done.request, kind: "done", seq: 1)
        let original = frame(agent, [done], events: [event], sequence: 1)
        hub.receive(frame(agent, []), alert: false)
        hub.receive(original, alert: false)
        hub.receive(original, alert: false)
        hub.filter = 1
        guard hub.unread == [done.key], hub.visualState(for: done) == .unread,
              !hub.strip.quotaOnly, hub.strip.sessions.map(\.key) == [done.key],
              hub.listRows.map(\.key) == [done.key], hub.badge.count == 1, !hub.badge.waiting else { throw fail }
        hub.receive(frame(agent, [], sequence: 1), alert: false)
        guard hub.unread.isEmpty, hub.strip.sessions.isEmpty else { throw fail }
        hub.receive(original, alert: false)
        guard hub.unread.isEmpty else { throw fail }
        let fresh = try session(agent, "done", request: "new")
        let stale = HubAlert(id: done.id, request: done.request, kind: "done", seq: 2)
        hub.receive(frame(agent, [fresh], events: [stale], sequence: 2), alert: false)
        guard stale.resolve(hub.snapshot) == nil, hub.unread.isEmpty else { throw fail }
        let next = HubAlert(id: fresh.id, request: fresh.request, kind: "done", seq: 3)
        hub.receive(frame(agent, [fresh], events: [next], sequence: 3), alert: false)
        guard hub.unread == [fresh.key] else { throw fail }
        hub.markViewed(fresh.key)
        guard hub.visualState(for: fresh) == .done, hub.unread.isEmpty, hub.listRows.isEmpty else { throw fail }
    }

    static func checkNativeQuestion(in panel: FloatingPanel) throws {
        let question = "要导出哪种格式？\n- PDF\n- HTML"
        let progress = "正在检查地图。"
        let history: [[String: Any]] = [
            ["role": "assistant", "text": question, "at": 1],
            ["role": "assistant", "text": progress, "at": 2]
        ]
        var fields: [String: Any] = [
            "nativePending": true, "canOpen": true, "nativeKey": "codex:example",
            "title": "导出湖区变化分析报告", "project": "湖区变化监测", "cwd": "/Users/demo/Projects/Lake",
            "summary": "Codex 有提问，请在原会话确认",
            "replyHint": "尚未接到实时问卷，请回 Codex 确认。",
            "liveHook": false, "canReply": false, "canText": false, "options": [String](),
            "lastAssistant": progress, "history": history
        ]
        let legacy = try session("Codex", "question", request: "", fields: fields)
        fields["questionPreview"] = question
        let row = try session("Codex", "question", request: "", fields: fields)
        fields["nativePending"] = false
        let resolved = try session("Codex", "running", request: "", fields: fields)
        let hub = HubState(previewing: row.key, in: frame("Codex", [row]))
        hub.sessionQuery = "PDF"
        guard hub.expanded, hub.page == .detail(row.key), hub.listRows.map(\.key) == [row.key],
              row.nativeQuestion == question, row.updatePreview == "要导出哪种格式？ - PDF - HTML",
              row.history?.last?.text == progress, row.lastAssistant == progress,
              row.canOpenOriginal, row.activeWaiting, !row.interactive, !row.editable,
              legacy.nativeQuestion == nil, legacy.updatePreview == legacy.summary,
              resolved.nativeQuestion == nil, resolved.updatePreview == resolved.summary else {
            throw HubClient.Failure(message: "原端待答题目、历史消息或回复权限异常。")
        }
        hub.sessionQuery = ""
        try ScreenChecks.card(hub, in: panel, name: "14-codex-notice")
    }

    private static func checkSources() throws {
        guard sources.count == 44, Set(sources).count == 44,
              Set(AgentInfo.names).isSubset(of: Set(sources)) else {
            throw HubClient.Failure(message: "智能体来源清单缺少条目或存在重复。")
        }
        for agent in sources {
            try checkReadOnly(agent)
            try checkRequests(agent)
            try checkReadReceipts(agent)
        }
        print("AgentHub macOS verified 44 synthetic sources, routing, read-only states, high-risk changes and unread replay")
    }

    static func run(_ demo: Snapshot) throws {
        try checkSources()
        try checkNextTurn()
        let fail = HubClient.Failure(message: "灵动岛状态、点击目标或移入预览异常。")
        guard demo.demo, let question = demo.nextWaiting,
              let first = IslandActivity(demo), first.phase == .question,
              first.key == question.key, let initialPet = demo.pet else { throw fail }
        let mixed = HubState(muted: true)
        let work = try session("Codex", "running", fields: ["id": "active"])
        let approval = try session("Codex", "approval", fields: ["id": "review"])
        let danger = try session("Codex", "approval", fields: ["id": "danger", "highRisk": true])
        mixed.receive(frame("Codex", [work, question, approval]), alert: false)
        guard mixed.foregroundVisualState == .pending else { throw fail }
        mixed.receive(frame("Codex", [work, question, approval, danger]), alert: false)
        guard mixed.foregroundVisualState == .highRisk else { throw fail }
        mixed.filter = 2
        mixed.open(.list)
        guard mixed.foregroundVisualState == .running else { throw fail }
        mixed.filter = 0
        guard mixed.rimController.state == .highRisk else { throw fail }
        mixed.filter = 2
        guard mixed.rimController.state == .running else { throw fail }
        mixed.sessionQuery = "not-a-visible-project"
        guard mixed.rimController.state == .idle else { throw fail }
        mixed.sessionQuery = ""
        guard mixed.rimController.state == .running else { throw fail }
        mixed.collapse()
        guard mixed.foregroundVisualState == .highRisk else { throw fail }
        let historical = try session("Codex", "done", fields: ["id": "history"])
        let past = HubState(muted: true)
        past.receive(frame("Codex", [historical]), alert: false)
        guard past.foregroundVisualState == .idle else { throw fail }
        let motion = HubState(muted: false)
        motion.rimMotionAllowed = true
        motion.receive(demo, alert: false)
        let rim = motion.rimController
        motion.open(.start)
        guard rim.active, rim.mode == .expand, rim.state == .running else { throw fail }
        rim.stop()
        motion.open(.usage)
        guard rim.active, rim.mode == .expand, rim.state == .done else { throw fail }
        rim.stop()
        motion.open(.interaction(question.key))
        guard rim.active, rim.state == .question else { throw fail }
        motion.open(.start)
        rim.stop()
        motion.filter = 2
        motion.open(.list)
        guard rim.active, rim.state == .running else { throw fail }
        motion.open(.usage)
        rim.stop()
        var refreshing = demo
        refreshing.refreshing = true
        motion.receive(refreshing, alert: false)
        refreshing.refreshing = false
        motion.receive(refreshing, alert: false)
        guard rim.active, rim.state == .done else { throw fail }
        motion.collapse()
        motion.receive(demo, alert: false)
        guard rim.active, rim.mode == .collapse, rim.state == .done else { throw fail }
        rim.stop()
        guard !rim.active, rim.state == motion.foregroundVisualState else { throw fail }
        motion.open(.start)
        motion.rimMotionAllowed = false
        motion.open(.usage)
        guard !rim.active, rim.state == .done else { throw fail }
        motion.rimMotionAllowed = true
        motion.open(.start)
        motion.panelAsleep = true
        guard !rim.active else { throw fail }
        let check = HubState(muted: true)
        check.receive(demo, alert: false)
        check.preferList(question.agent)
        guard check.filter == 1, !check.listRows.isEmpty,
              check.listRows.allSatisfy({ $0.agent == question.agent && $0.pending }) else { throw fail }
        check.preferList("Unavailable")
        guard check.filter == 0, check.listRows.isEmpty else { throw fail }
        let probe = HubState(muted: true)
        var labelled = demo
        labelled.notifications?.showUsage = true
        let shown = StripMetrics(labelled)
        var many = labelled
        let extra = ["Cursor", "OpenCode", "Cursor", "Gemini CLI"].map { AgentInfo(agent: $0, quota: 66) }
        many.providers = labelled.agents + extra
        let crowded = StripMetrics(many)
        guard crowded.agents.count == 6, Set(crowded.agents.map(\.agent)).count == 6,
              crowded.sessions.count <= 6, many.visibleAgents.count == 7,
              crowded.agents.contains(where: { $0.agent == question.agent }) else { throw fail }
        var disabled = labelled
        disabled.notifications?.island = false
        let classic = StripMetrics(disabled)
        guard classic.activity == nil, classic.sessions.isEmpty,
              classic.notchWidths.count == classic.agents.count,
              shown.agents.count == 4, !shown.sessions.isEmpty,
              shown.sessions.map(\.key) == labelled.sorted.filter({
                  $0.pending || $0.showsActivity || $0.status == "error"
              }).prefix(6).map(\.key),
              shown.slots.count == shown.sessions.count,
              shown.slots.allSatisfy({ $0.cameraWidth >= 34 }) else { throw fail }
        try checkStripSizes()

        for (state, expectedPose) in [("running", 1), ("approval", 7), ("question", 4), ("done", 5)] {
            guard let row = demo.sessions.first(where: { $0.status == state }) else { throw fail }
            var data = demo
            data.notifications?.showUsage = true
            data.pet = PetStatus(pose: UInt8(expectedPose), cue: row.request, count: row.pending ? 1 : 0,
                                 running: state == "running" ? 1 : 0, theme: initialPet.theme,
                                 mode: initialPet.mode, name: initialPet.name, revision: initialPet.revision,
                                 hasCustom: initialPet.hasCustom, state: state, id: row.id, request: row.request)
            let metrics = StripMetrics(data)
            guard let activity = metrics.activity, activity.key == row.key,
                  activity.phase.rawValue == state, activity.agent == row.agent,
                  metrics.sessions.map(\.key) == shown.sessions.map(\.key),
                  metrics.notchWidths == shown.notchWidths else { throw fail }
            for mode in 0...3 {
                let active = (state == "running" && [2, 3].contains(mode)) ||
                    (["question", "approval"].contains(state) && [1, 3].contains(mode))
                for (size, width) in [4, 8, 13].enumerated() {
                    let radius = activity.phase.breathRadius(when: mode, size: size)
                    guard radius == (active ? CGFloat(width) : nil) else { throw fail }
                }
            }
            if state == "running" {
                guard activity.fraction == "3/5", activity.progress == 0.6 else { throw fail }
            } else if activity.fraction != nil || activity.progress != nil { throw fail }
            var tiny = data
            tiny.notifications?.showUsage = false
            tiny.notifications?.showCounts = false
            let compact = StripMetrics(tiny)
            guard !compact.showUsage, metrics.showUsage,
                  compact.notchWidths == Array(repeating: CGFloat(34), count: compact.sessions.count),
                  compact.size(for: .left).height <= metrics.size(for: .left).height,
                  compact.activity?.fraction == nil, compact.activity?.progress == activity.progress,
                  compact.agents.count == metrics.agents.count else { throw fail }
            var stale = data
            stale.pet?.request = "replaced-request"
            probe.receive(stale, alert: false)
            probe.openIsland(activity)
            guard !probe.expanded, probe.strip.activity == nil else { throw fail }
            probe.receive(data, alert: false)
            probe.openIsland(activity)
            let expected: Page = row.interactive ? .interaction(row.key) : .detail(row.key)
            guard probe.expanded, probe.page == expected, probe.drafts.isEmpty, probe.choices.isEmpty,
                  try HubClient.snapshot().pending == demo.pending else { throw fail }
            probe.collapse()
        }

        guard Palette.isLight(.white), !Palette.isLight(.black),
              Palette.isLight(NSColor(srgbRed:1,green:0.9,blue:0.3,alpha:1)) else { throw fail }
        // Older unread completions must not steal a click on a working pet.
        guard let running = demo.sessions.first(where: { $0.status == "running" }),
              let done = demo.sessions.first(where: { $0.status == "done" }) else { throw fail }
        let pet = HubState(muted: true)
        let event = HubAlert(id: done.id, request: done.request, kind: "done", seq: 1)
        var sample = Snapshot(sessions: [running, done], notice: "", revision: 1, demo: false,
                              watching: true, pet: disabled.pet, notifications: disabled.notifications,
                              alerts: [], alertSeq: 0)
        guard event.resolve(sample)==nil else {throw HubClient.Failure(message:"断开的桌面会话仍可触发完成通知。")}
        sample.desktop = try JSONDecoder().decode(Snapshot.Desktop.self, from:
            Data(#"{"agyInstalled":true,"agyConnected":true,"zcodeConnected":true}"#.utf8))
        let intermediate = HubAlert(id:running.id,request:running.request,kind:"done",seq:2)
        guard intermediate.resolve(sample) == nil, event.resolve(sample) != nil else { throw fail }
        sample.pet?.id = running.id
        sample.pet?.request = running.request
        sample.pet?.state = running.status
        pet.receive(sample, alert: false)
        sample.alerts = [event]
        sample.alertSeq = 1
        pet.receive(sample, alert: true)
        guard pet.unread == [done.key], pet.strip.activity == nil,
              let activity = IslandActivity(sample) else { throw fail }
        pet.preferList(done.agent)
        guard pet.filter == 1, pet.listRows.contains(where: { $0.key == done.key }),
              pet.visualState(for: done) == .unread,
              pet.sections(for: pet.listRows).flatMap(\.rows).map(\.key) == [done.key] else { throw fail }
        pet.open(.start)
        pet.prompts[pet.selectedAgent] = "草稿"
        pet.openCompanion(activity)
        guard pet.page == .start, pet.prompt == "草稿" else { throw fail }
        pet.collapse()
        pet.openIsland(activity)
        guard !pet.expanded else { throw fail }
        pet.openCompanion(activity)
        guard pet.page == .detail(running.key), pet.prompt == "草稿" else { throw fail }
        pet.collapse()
        pet.markViewed(done.key)
        guard pet.visualState(for: done) == .done, !pet.needsAttention(done),
              pet.unread.isEmpty else { throw fail }
        probe.receive(demo, alert: false)
        probe.open(.usage)
        probe.collapse()
        var updates = 0, activations = 0
        probe.layout = { updates += 1 }
        probe.activateEditor = { activations += 1 }
        for _ in 0..<100 {
            probe.hover(true)
            probe.hoverSlot(.session(running.key), inside: true)
            probe.hoverSlot(.session(running.key), inside: false)
            probe.hover(false)
        }
        probe.settleHover()
        guard updates == 0, !probe.expanded else { throw fail }
        probe.hover(true)
        probe.settleHover()
        guard probe.page == .list, probe.expanded, !probe.pinned, probe.scope == nil else { throw fail }
        probe.hover(false)
        probe.finishHoverExit()
        guard !probe.expanded else { throw fail }

        probe.hover(true)
        probe.hoverSlot(.session(question.key), inside: true)
        probe.settleHover()
        guard probe.page == .interaction(question.key), activations == 0 else { throw fail }
        probe.hover(false)
        probe.finishHoverExit()
        guard !probe.expanded else { throw fail }

        let replaced = RequestKey(id: running.id, request: "replaced-request")
        probe.hover(true)
        probe.hoverSlot(.session(replaced), inside: true)
        probe.settleHover()
        guard !probe.expanded else { throw fail }
        probe.hoverSlot(.session(running.key), inside: true)
        probe.hoverSlot(.session(replaced), inside: false)
        probe.settleHover()
        guard probe.expanded, !probe.pinned, probe.page == .detail(running.key) else { throw fail }
        probe.hover(false)
        probe.finishHoverExit()
        guard !probe.expanded else { throw fail }

        let single = Snapshot(sessions: [running], notice: "", revision: 1, demo: true, watching: false)
        probe.receive(single, alert: false)
        probe.hoverSlot(.agent(running.agent), inside: true)
        probe.hover(true)
        probe.settleHover()
        guard probe.page == .detail(running.key), probe.scope == running.agent, !probe.pinned else { throw fail }
        probe.collapse()
        let second = try session(running.agent, "running", fields: ["id": running.id + "-other"])
        let multiple = Snapshot(sessions: [running, second], notice: "", revision: 2, demo: true, watching: false)
        probe.receive(multiple, alert: false)
        probe.hover(true)
        probe.hoverSlot(.agent(running.agent), inside: true)
        probe.settleHover()
        guard probe.expanded, probe.page == .list, probe.scope == running.agent, probe.listRows.count == 2,
              !probe.pinned, activations == 0 else { throw fail }
        probe.collapse()
        print("AgentHub macOS island states, progress, camera filtering and conversation hover passed")
    }

    private static func checkStripSizes() throws {
        let fail = HubClient.Failure(message: "悬浮条和实际图标、用量或未读角标宽高不一致。")
        let empty = StripMetrics(.empty)
        guard empty.size(for: .right) == CGSize(width: 64, height: 88),
              empty.size(for: .notch) == CGSize(width: 88, height: 62),
              empty.size(for: .freeFloat) == CGSize(width: 64, height: 62) else { throw fail }
        var data = Snapshot.empty
        data.notifications = NotificationOptions()
        for n in 1...7 {
            data.providers = (0..<n).map { AgentInfo(agent: "probe-\($0)", quota: 100) }
            let count = CGFloat(min(6, n))
            let plain = StripMetrics(data)
            let width = 44 + 44 * count + 11 * (count - 1)
            let height = 44 + 44 * count + 9 * (count - 1)
            guard plain.size(for: .left).height == height, plain.size(for: .right).height == height,
                  plain.size(for: .notch).width == width, plain.size(for: .bottom).width == width,
                  plain.size(for: .freeFloat).width == width - 24, plain.size(for: .topFloat).width == width - 24
            else { throw fail }
            data.notifications?.showUsage = true
            let named = StripMetrics(data)
            guard let first = named.slots.first, first.value == "100%", first.cameraWidth > 34,
                  named.size(for: .right).height == height + 14 * count,
                  named.size(for: .bottom).width == width + (4 + first.labelWidth) * count else { throw fail }
            data.notifications?.showUsage = false
        }
        data.notifications?.showUsage = true
        data.providers = [AgentInfo(agent: "Codex", detected: true)]
        guard StripMetrics(data).size(for: .bottom) == empty.size(for: .bottom) else { throw fail }
        let done = try session("Codex", "done")
        let pending = try session("Codex", "approval", fields: ["id": "review"])
        var work = frame("Codex", [done, pending])
        work.notifications = data.notifications
        let two = StripMetrics(work, unread: [done.key])
        guard two.slots.count == 2, two.slots.allSatisfy({ $0.badge.count == 1 && $0.value == nil }),
              two.size(for: .bottom).width == 143, two.size(for: .left).height == 141 else { throw fail }
        work.notifications?.island = false
        let grouped = StripMetrics(work, unread: [done.key])
        guard grouped.slots.count == 1, grouped.slots.first?.badge.count == 2,
              grouped.size(for: .bottom).width == 88 else { throw fail }
        let crowded = try (0..<7).map { try session("Codex", "running", fields: ["id": "run-\($0)"]) }
        var active = frame("Codex", crowded)
        active.notifications = data.notifications
        active.providers = [AgentInfo(agent: "Codex", weekly: 100, weeklyLabel: String(repeating: "W", count: 30))]
        let strip = StripMetrics(active)
        guard strip.slots.count == 6, strip.size(for: .left).height == 437,
              strip.size(for: .notch).width == 864, strip.size(for: .freeFloat).width == 840,
              strip.fit(for: .freeFloat, limit: 548).scale == 1,
              strip.fit(for: .freeFloat, limit: 548).labelLimit < 40,
              strip.fit(for: .freeFloat, limit: 320).scale < 1 else { throw fail }
        let area = CGRect(x: -580, y: 10, width: 580, height: 400)
        let center = CGPoint(x: area.midX, y: area.midY)
        let layout = HUDLayout.docked(in: area, form: .freeFloat, center: center, strip: strip,
                                      card: CGSize(width: 420, height: 320), scale: 2)
        guard let card = layout.card, let start = layout.stripOrigin, area.contains(layout.frame),
              layout.bar.width == area.width - 32, start.width > card.width else { throw fail }
        let reveal = PanelReveal(placement: .floating, progress: 0, crossProgress: 0,
                                 strip: start, edgeForm: .freeFloat)
        let visible = reveal.visible(in: CGRect(origin: .zero, size: card.size))
        guard visible == start, reveal.fillSize(card: card.size, visible: visible).width >= start.width else { throw fail }
        print("AgentHub macOS adaptive strips, 1–6 labels, unread and narrow screen checks passed")
    }

    private static func checkNextTurn() throws {
        let hub = HubState(muted: true)
        let fail = HubClient.Failure(message: "发送新消息时刘海仍显示上一轮的完成状态或工作耗时。")
        let completed = try session("Codex", "done", fields: ["turnDurationSec": 174])
        let sending = try session("Codex", "done", fields: ["delivery": "pending", "turnDurationSec": 174])
        let queued = try session("Codex", "done", fields: ["liveActivity": "等待开始", "turnDurationSec": 174])
        guard completed.turnDuration == "2分钟 54秒", Session.formatDuration(7) == "7秒" else { throw fail }
        for row in [sending, queued] {
            hub.receive(frame("Codex", [row]), alert: false)
            hub.filter = 2
            guard !row.editable, row.status == "done", row.turnDuration == nil,
                  hub.visualState(for: row) == .running, row.statusTitle != "已完成",
                  hub.strip.sessions.map(\.key) == [row.key], hub.listRows.map(\.key) == [row.key]
            else { throw fail }
        }
        hub.receive(frame("Codex", [completed]), alert: false)
        guard hub.strip.quotaOnly, hub.strip.notchWidths == [30], hub.listRows.isEmpty else { throw fail }
        let history = try (0..<6).map { try session("Codex", "done", fields: ["id": "a\($0)"]) }
        let recent = try session("Codex", "idle", fields: ["id": "z"])
        hub.receive(frame("Codex", history + [recent]), alert: false)
        guard hub.strip.sessions.isEmpty, hub.strip.quotaOnly,
              hub.strip.agents.map(\.agent) == ["Codex"] else { throw fail }
        let waiting = try session("Codex", "question", fields: ["id": "later"])
        hub.receive(frame("Codex", history + [waiting]), alert: false)
        guard hub.strip.sessions.map(\.key) == [waiting.key] else { throw fail }
        var noChat = frame("Codex", [])
        noChat.providers = [AgentInfo(agent: "Claude Code", detected: true, quota: 89, resetAt: 1),
                            AgentInfo(agent: "Codex", quota: 0), AgentInfo(agent: "Codex", quota: 70)]
        let idle = StripMetrics(noChat)
        guard idle.quotaOnly, idle.agents.map(\.agent) == ["Codex"], idle.agents.first?.leading?.percent == 0,
              noChat.stripAgents.isEmpty, noChat.hasMeter("Codex") else { throw fail }
        var planOnly = noChat
        planOnly.providers = [AgentInfo(agent: "Cursor", quota: 75)]
        guard planOnly.idleMeters.first?.leading?.usageText == "已用 25% · 剩余 75%",
              planOnly.stripAgents.isEmpty else { throw fail }
        noChat.providers?.removeLast(2)
        guard noChat.idleMeters.map(\.agent) == ["Claude Code"], noChat.idleMeters.first?.leading == nil,
              Snapshot.empty.idleMeters.isEmpty else { throw fail }
    }
}
