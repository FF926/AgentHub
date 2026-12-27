import Foundation

/// Invoked only by --smoke-test. The Rust core stays in demo, events are
/// synthetic and the audio sink is a counter. Never opens an external session.
@MainActor
enum NoticeChecks {
    static func run() throws -> (HubState, HubAlert) {
        let fail = HubClient.Failure(message: "通知选项、点击定位或原会话切换异常。")
        let demo = try HubClient.snapshot()
        guard demo.demo, demo.alertSeq != nil, demo.alerts != nil, let saved = demo.notifications,
              let done = demo.sessions.first(where: { $0.status == "done" }) else { throw fail }
        let fields: [(String, KeyPath<NotificationOptions, Bool>)] = [
            ("sound", \.sound), ("popupDone", \.popupDone), ("popupWaiting", \.popupWaiting),
            ("popup", \.popup), ("banner", \.banner),
            ("showCounts", \.showCounts), ("showUsage", \.showUsage), ("island", \.island)
        ]
        for (name, path) in fields {
            let original = saved[keyPath: path]
            try HubClient.call("notificationSettings", [name: !original])
            guard try HubClient.snapshot().options[keyPath: path] != original else { throw fail }
            try HubClient.call("notificationSettings", [name: original])
        }
        for effect in ["off", "bounce", "breathe", saved.effect] {
            try HubClient.call("notificationSettings", ["effect": effect])
            guard try HubClient.snapshot().options.effect == effect else { throw fail }
        }
        let legacy = try JSONDecoder().decode(NotificationOptions.self,
            from: Data(#"{"popupWaiting":false,"popupDone":true}"#.utf8))
        guard legacy.popup, legacy.banner, legacy.effect == "breathe", !legacy.expands(waiting: true),
              legacy.expands(waiting: false) else { throw fail }
        guard try HubClient.snapshot().options == saved else { throw fail }
        let data = try HubClient.call("snapshot")
        guard let object = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              let rows = object["sessions"] as? [[String: Any]],
              var values = rows.first(where: { $0["agent"] as? String == "ZCode" }) else { throw fail }
        func sample() throws -> Session {
            try JSONDecoder().decode(Session.self, from: JSONSerialization.data(withJSONObject: values))
        }
        let originalFields = values
        values["status"] = "approval"
        values["deadlineMs"] = 99_000
        values["urgent"] = true
        values["highRisk"] = false
        values["risk"] = "normal"
        values["severity"] = "normal"
        guard AgentVisualState.from(session: try sample()) == .pending else { throw fail }
        values["severity"] = "HIGH"
        guard AgentVisualState.from(session: try sample()) == .highRisk else { throw fail }
        values["severity"] = "normal"
        values["highRisk"] = true
        guard AgentVisualState.from(session: try sample()) == .highRisk else { throw fail }
        values["status"] = "question"
        guard AgentVisualState.from(session: try sample()) == .question else { throw fail }
        values = originalFields
        values["sourceId"] = "zcode:session-for-notice-test"
        values["request"] = "history-token"
        values["status"] = "running"
        values["liveHook"] = false
        values["verified"] = false
        let working = try sample()
        let initialRow = values
        values["sessionId"] = "session-for-notice-test"
        values["cwd"] = "/tmp/zcode"
        values["relay"] = "zHook"
        values["verified"] = true
        values["readonly"] = false
        values["canReply"] = true
        values["canText"] = true
        let supplement = try sample()
        values["sessionId"] = "other-session"
        guard supplement.editable, supplement.continuationRoute,
              try !sample().editable else { throw fail }
        values["sessionId"] = "session-for-notice-test"
        values["request"] = "queued-token"
        values["relay"] = "zPending"
        values["delivery"] = "pending"
        values["readonly"] = true
        let queuedSupplement = try sample()
        guard queuedSupplement.zQueued, !queuedSupplement.editable,
              queuedSupplement.follows(supplement) else { throw fail }
        values["sourceId"] = "zcode:other-session"
        guard try !sample().follows(queuedSupplement) else { throw fail }
        // Verified targeting follows a nonce change on this exact turn only.
        values = initialRow
        values["agent"] = "Codex"
        values["sourceId"] = "codex:session-a"
        values["sessionId"] = "session-a"
        values["cwd"] = "/tmp/codex"
        values["turnId"] = "turn-a"
        values["nativePending"] = false
        values["relay"] = "verifying"
        values["readonly"] = true
        let checking = try sample()
        values["request"] = "codex-verified"
        values["relay"] = "enqueue"
        values["verifiedTurn"] = "turn-a"
        values["verified"] = true
        values["canReply"] = true
        values["canText"] = true
        values["readonly"] = false
        values["verifyError"] = ""
        let writer = try sample()
        guard checking.checkingReply, !checking.editable, writer.acceptsVerifiedReply(from: checking),
              writer.panelIdentity == checking.panelIdentity else { throw fail }
        values["id"] = "codex-new-owner"
        let changedOwner = try sample()
        guard changedOwner.continuesTranscript(writer), !changedOwner.acceptsVerifiedReply(from: checking)
            else { throw fail }
        values["cwd"] = "/tmp/elsewhere"
        guard try !sample().continuesTranscript(writer) else { throw fail }
        values["cwd"] = "/tmp/codex"
        values["id"] = writer.id
        values["request"] = "codex-followup"
        values["relay"] = "delivered"
        let received = try sample()
        guard received.editable, received.follows(writer) else { throw fail }
        values["verifiedTurn"] = "turn-b"
        guard try !sample().acceptsVerifiedReply(from: checking) else { throw fail }
        values["verifiedTurn"] = "turn-a"
        values["sourceId"] = "codex:session-b"
        guard try !sample().acceptsVerifiedReply(from: checking),
              try !sample().continuesTranscript(writer) else { throw fail }
        values["sourceId"] = "codex:session-a"
        values["request"] = "codex-sending"
        values["relay"] = "sending"
        values["readonly"] = true
        let sending = try sample()
        values["request"] = "codex-next"
        values["turnId"] = "turn-b"
        values["verifiedTurn"] = "turn-b"
        values["relay"] = "enqueue"
        values["readonly"] = false
        let nextTurn = try sample()
        guard nextTurn.continuesTranscript(received), !nextTurn.follows(received),
              !nextTurn.acceptsVerifiedReply(from: checking) else { throw fail }
        values["request"] = "codex-failed"
        values["relay"] = "verify"
        values["verified"] = false
        values["verifyError"] = "未发送"
        let rejected = try sample()
        values = initialRow
        values["status"] = "question"
        values["request"] = ""
        values["readonly"] = true
        values["summary"] = "请选择一个笑话"
        values["nativePending"] = true
        values["nativeKey"] = "verified-test-key"
        values["canOpen"] = true
        let hint = try sample()
        values["readonly"] = false
        values["nativePending"] = false
        values["request"] = "question-2"
        values["options"] = ["笑话 1", "笑话 2"]
        values["canText"] = true
        values["relay"] = "interaction"
        let live = try sample()
        values["nativeKey"] = "replacement"
        let rebound = try sample()
        guard !hint.interactive, hint.activeWaiting, hint.canOpenOriginal,
              live.interactive, live.sameConversation(as: hint) else { throw fail }

        let peer = try JSONDecoder().decode(Snapshot.Desktop.self, from:
            Data(#"{"agyInstalled":false,"agyConnected":false,"zcodeConnected":true}"#.utf8))
        let agyPeer = try JSONDecoder().decode(Snapshot.Desktop.self, from:
            Data(#"{"agyInstalled":true,"agyConnected":true,"zcodeConnected":false}"#.utf8))
        func feed(_ row: Session, seq: UInt64, events: [HubAlert],
                  _ options: NotificationOptions = NotificationOptions()) -> Snapshot {
            Snapshot(sessions: [row], notice: "", revision: seq, demo: false, watching: true,
                     providers: demo.providers, desktop: row.agent == "Antigravity" ? agyPeer : peer, notifications: options, alerts: events, alertSeq: seq)
        }
        func event(_ row: Session, _ seq: UInt64, _ kind: String) -> HubAlert {
            HubAlert(id: row.id, request: row.request, kind: kind, seq: seq)
        }
        // No RPCs here. Deliver the same snapshots the desktop would see
        // while the composer loses focus and a new turn replaces the old one.
        let chat = HubState(muted: true)
        chat.open(.detail(writer.key))
        chat.receive(feed(writer, seq: 0, events: []), alert: false)
        chat.hover(true)
        chat.drafts[writer.key] = "你好"
        chat.dispatchReply(writer, text: "你好") {
            chat.receive(feed(sending, seq: 1, events: []), alert: false)
            return true
        }
        chat.finishHoverExit()
        guard chat.expanded, chat.page == .detail(sending.key), chat.drafts.isEmpty,
              chat.replyScroll == 1, chat.followingReply, !chat.pinned else { throw fail }
        chat.receive(feed(received, seq: 2, events: []), alert: true)
        chat.drafts[received.key] = "你好"
        chat.dispatchReply(received, text: "你好") {
            chat.receive(feed(nextTurn, seq: 3, events: []), alert: false)
            return true
        }
        guard chat.page == .detail(nextTurn.key), chat.drafts.isEmpty, chat.replyScroll == 2 else { throw fail }
        chat.hover(false)
        chat.hover(true)
        chat.finishHoverExit()
        guard chat.expanded else { throw fail }
        chat.drafts[nextTurn.key] = "保留草稿"
        chat.dispatchReply(nextTurn, text: "保留草稿") {
            chat.receive(feed(rejected, seq: 4, events: []), alert: false)
            return true
        }
        chat.hover(false)
        chat.finishHoverExit()
        guard chat.expanded, chat.drafts[rejected.key] == "保留草稿" else { throw fail }
        chat.hover(true)
        chat.drafts.removeAll()
        chat.hover(false)
        chat.finishHoverExit()
        guard !chat.expanded, !chat.followingReply else { throw fail }
        print("AgentHub macOS post-send hover, repeated reply, turn transition and draft recovery passed")
        var baseline = feed(working, seq: 0, events: [])
        baseline.notifications?.showUsage = true
        // Drive the regular event path with demo rows. The separate settings
        // window owns focus until the user closes it or chooses another view.
        do {
            let blocked = HubClient.Failure(message: "设置窗口被通知打断，或主动切换会话时设置未收起。")
            let restored = HubClient.Failure(message: "关闭设置后重复弹出旧提醒，或新提醒未自动展开。")
            guard let question = demo.requests.first(where: { $0.status == "question" }),
                  let approval = demo.requests.first(where: { $0.status == "approval" }) else { throw blocked }
            let hub = HubState(muted: false)
            var visible = false
            hub.showPreferences = { visible = true }
            hub.preferencesVisible = { visible }
            hub.hidePreferences = { visible = false }
            var finish: (() -> Void)?
            hub.scheduleCompletion = { finish = $0 }
            hub.receive(baseline, alert: false)
            hub.open(.list)
            hub.open(.settings)
            guard visible, !hub.expanded else { throw blocked }

            let waiting = event(question, 1, "waiting")
            hub.receive(feed(question, seq: 1, events: [waiting]), alert: true)
            guard visible, !hub.expanded, hub.compact == waiting, hub.badge.waiting else { throw blocked }
            hub.openCompact(waiting)
            guard !visible, hub.expanded, hub.page == .interaction(question.key),
                  hub.compact == nil else { throw blocked }

            hub.open(.settings)
            let completed = event(done, 2, "done")
            let result = feed(done, seq: 2, events: [completed])
            hub.receive(result, alert: true)
            guard let finish else { throw blocked }
            finish()
            guard visible, !hub.expanded, hub.compact == completed, hub.unread == [done.key] else { throw blocked }
            hub.openAllSessions()
            guard !visible, hub.expanded, hub.page == .list else { throw blocked }

            hub.open(.settings)
            visible = false // The user closed the settings window directly.
            hub.scheduleCompletion = { $0() }
            hub.receive(result, alert: true)
            guard !hub.expanded else { throw restored }
            hub.receive(feed(approval, seq: 3, events: [event(approval, 3, "waiting")]), alert: true)
            guard hub.expanded, hub.page == .interaction(approval.key), hub.compact == nil else { throw restored }
            hub.collapse()
            hub.receive(feed(done, seq: 4, events: [event(done, 4, "done")]), alert: true)
            guard hub.expanded, hub.page == .detail(done.key), hub.unread.isEmpty else { throw restored }
            hub.collapse()
            print("AgentHub macOS settings focus, explicit navigation and popup restoration passed")
        }
        var offline = baseline
        offline.desktop = nil
        guard offline.stripAgents.isEmpty, offline.sorted.isEmpty,
              baseline.stripAgents.map(\.agent) == ["ZCode"] else { throw fail }
        values = initialRow
        values["zLocalActivity"] = true
        values["title"] = "地图校验"
        values["lastUser"] = "核对最近的海洋数据"
        let localRow = try sample()
        values["status"] = "done"
        values["turnDurationSec"] = 125
        values["costUsd"] = 0.001
        let measured = try sample()
        guard localRow.turnDuration == nil, measured.turnDuration == "2分钟 5秒",
              measured.reportedCost == "<$0.01" else { throw fail }
        var passive = feed(localRow, seq: 0, events: [])
        passive.desktop = nil
        guard passive.visibleSession(localRow), !localRow.editable else { throw fail }
        let search = HubState(muted: false)
        search.receive(passive, alert: false)
        search.open(.list)
        search.searchSessions(true)
        search.sessionQuery = "  zCoDe  地图    海洋 "
        guard search.listRows.map({ $0.id }) == [localRow.id] else { throw fail }
        search.filter = 1
        guard search.listRows.isEmpty else { throw fail }
        search.filter = 0
        search.searchSessions(false)
        guard search.expanded, !search.searching, search.sessionQuery.isEmpty, search.listRows.count == 1 else { throw fail }
        search.searchSessions(true)
        search.sessionQuery = "no-such-title"
        guard search.listRows.isEmpty else { throw fail }
        search.collapse()
        guard !search.searching, search.sessionQuery.isEmpty, search.listRows.count == 1 else { throw fail }
        search.receive(offline, alert: false)
        guard search.listRows.isEmpty else { throw fail }
        print("AgentHub macOS plugin-free ZCode visibility and scoped local search passed")
        var opt = NotificationOptions()
        opt.popupWaiting = false
        opt.showCounts = false
        opt.showUsage = false
        let probe = HubState(muted: false)
        var tones: [Bool] = []
        probe.playNotice = { tones.append($0) }
        probe.receive(baseline, alert: false)
        let width = probe.strip.size(for: .bottom).width
        probe.receive(feed(working, seq: 1, events: [event(working, 1, "done")]), alert: true)
        guard tones.isEmpty, probe.compact == nil, !probe.expanded, probe.badge.count == 0 else { throw fail }
        let pending = event(hint, 2, "waiting")
        let ready = event(live, 2, "waiting")
        let breathing = HubState(muted: false)
        breathing.receive(baseline, alert: false)
        breathing.receive(feed(hint, seq: 2, events: [pending], opt), alert: true)
        let heldCue = breathing.pulse
        if MotionPolicy.current(nil) == .normal && heldCue?.sustained != true { throw fail }
        breathing.receive(feed(live, seq: 2, events: [ready], opt), alert: true)
        guard breathing.pulse == heldCue else { throw fail }
        breathing.open(.list)
        breathing.collapse()
        breathing.receive(feed(live, seq: 2, events: [ready], opt), alert: true)
        guard breathing.pulse == nil else { throw fail }
        breathing.receive(feed(hint, seq: 3, events: [event(hint, 3, "waiting")], opt), alert: true)
        breathing.receive(feed(working, seq: 3, events: [], opt), alert: true)
        guard breathing.pulse == nil else { throw fail }
        var badgeOnly = NotificationOptions()
        badgeOnly.popup = false
        badgeOnly.banner = false
        badgeOnly.popupDone = true
        badgeOnly.effect = "bounce"
        let badges = HubState(muted: false)
        var sounds = 0
        badges.playNotice = { _ in sounds += 1 }
        badges.receive(baseline, alert: false)
        badges.receive(feed(hint, seq: 2, events: [pending], badgeOnly), alert: true)
        let originalPulse = badges.pulse
        if MotionPolicy.current(nil) == .normal, originalPulse?.effect != "bounce" { throw fail }
        for _ in 0..<20 { badges.receive(feed(live, seq: 2, events: [ready], badgeOnly), alert: true) }
        guard !badges.expanded, badges.compact == nil, badges.badge.waiting, sounds == 1,
              badges.pulse == originalPulse else { throw fail }
        var badgesFinish: (() -> Void)?
        badges.scheduleCompletion = { badgesFinish = $0 }
        badges.receive(feed(done, seq: 3, events: [event(done, 3, "done")], badgeOnly), alert: true)
        guard let badgesFinish else { throw fail }
        guard sounds == 1 else { throw fail }
        badgesFinish()
        badgesFinish() // Repeated callbacks must not duplicate the notification.
        guard !badges.expanded, badges.compact == nil, badges.badge.count == 1,
              !badges.badge.waiting, sounds == 2 else { throw fail }
        badges.panelAsleep = true
        guard badges.pulse == nil else { throw fail }
        badges.panelAsleep = false
        badgeOnly.banner = true
        badgeOnly.effect = "off"
        let newHint = event(hint, 4, "waiting")
        badges.receive(feed(hint, seq: 4, events: [newHint], badgeOnly), alert: true)
        guard !badges.expanded, badges.compact == newHint, badges.pulse == nil, sounds == 3 else { throw fail }
        badgeOnly.banner = false
        badgeOnly.popup = true
        badges.receive(feed(hint, seq: 4, events: [newHint], badgeOnly), alert: true)
        guard !badges.expanded, badges.compact == nil, sounds == 3 else { throw fail }
        badges.receive(feed(live, seq: 5, events: [event(live, 5, "waiting")], badgeOnly), alert: true)
        guard badges.page == .interaction(live.key), badges.compact == nil, sounds == 4 else { throw fail }
        badges.collapse()
        print("AgentHub macOS motion settings, independent popup and banner, sound and event dedup passed")
        // A direct read that happens before a wake still delivers once.
        probe.receive(feed(hint, seq: 2, events: [pending], opt), alert: false)
        guard probe.compact == pending, probe.badge.waiting, !probe.expanded, tones == [true],
              probe.strip.size(for: .bottom).width == 88, width >= 88,
              !probe.strip.showUsage, !probe.snapshot.options.showCounts else { throw fail }
        for _ in 0..<100 {
            probe.receive(feed(live, seq: 2, events: [ready], opt), alert: true)
        }
        probe.openCompact(pending)
        guard !probe.expanded, probe.compact == ready, tones == [true] else { throw fail }
        probe.openCompact(ready)
        guard probe.page == .interaction(live.key), probe.compact == nil else { throw fail }
        probe.openOriginal(rebound)
        guard probe.message.contains("已变化") else { throw fail }

        // Simulate a history panel gaining the actual ZCode form. Opening
        // history uses an existing demo id and touches no live client.
        let detail = HubState(muted: false)
        detail.open(.detail(working.key))
        detail.receive(baseline, alert: false)
        detail.receive(feed(hint, seq: 1, events: [event(hint, 1, "waiting")]), alert: true)
        detail.receive(feed(live, seq: 1, events: [event(live, 1, "waiting")]), alert: true)
        guard detail.page == .interaction(live.key), detail.answer(for: live) == nil else { throw fail }
        let editing = HubState(muted: false)
        editing.open(.detail(working.key))
        editing.receive(baseline, alert: false)
        editing.drafts[working.key] = "上一轮草稿"
        editing.receive(feed(hint, seq: 2, events: [pending]), alert: true)
        editing.receive(feed(live, seq: 2, events: [ready]), alert: true)
        guard editing.page == .detail(working.key), editing.replacementPrompt(working.key)?.key == live.key,
              editing.drafts[working.key] == "上一轮草稿", editing.answer(for: live) == nil else { throw fail }
        editing.focusPending()
        guard editing.page == .interaction(live.key), editing.compact == nil else { throw fail }

        let completion = event(done, 3, "done")
        probe.drafts[live.key] = "不应被另一条完成提醒覆盖"
        opt.popupDone = true
        var probeFinish: (() -> Void)?
        probe.scheduleCompletion = { probeFinish = $0 }
        probe.receive(feed(done, seq: 3, events: [completion], opt), alert: true)
        guard let probeFinish else { throw fail }
        probeFinish()
        guard probe.badge.count == 1, !probe.badge.waiting, tones == [true, false],
              probe.page == .interaction(live.key), probe.compact == completion,
              probe.drafts[live.key]?.isEmpty == false else { throw fail }
        probe.openCompact(completion)
        guard probe.unread.isEmpty, probe.page == .detail(done.key) else { throw fail }
        probe.collapse()
        let quiet = HubState(muted: true)
        quiet.playNotice = { tones.append($0) }
        quiet.receive(baseline, alert: false)
        quiet.receive(feed(done, seq: 3, events: [completion], opt), alert: true)
        guard !quiet.expanded, quiet.compact == nil, quiet.pulse == nil, quiet.badge.count == 1,
              tones == [true, false] else { throw fail }

        let reading = HubState(muted: false)
        var duplicateSounds = 0
        reading.playNotice = { _ in duplicateSounds += 1 }
        reading.scheduleCompletion = { $0() }
        reading.receive(baseline, alert: false)
        reading.open(.detail(done.key))
        reading.receive(feed(done, seq: 3, events: [completion], opt), alert: true)
        guard reading.page == .detail(done.key), duplicateSounds == 0,
              reading.compact == nil, reading.unread.isEmpty else { throw fail }
        reading.collapse()
        opt.sound = false
        let automatic = HubState(muted: false)
        automatic.playNotice = { tones.append($0) }
        automatic.open(.detail(working.key))
        automatic.receive(baseline, alert: false)
        var automaticFinish: (() -> Void)?
        automatic.scheduleCompletion = { automaticFinish = $0 }
        automatic.receive(feed(done, seq: 3, events: [completion], opt), alert: true)
        guard let automaticFinish else { throw fail }
        automaticFinish()
        guard automatic.expanded, automatic.page == .detail(done.key),
              automatic.compact == nil, tones == [true, false] else { throw fail }
        automatic.collapse()
        let compact = HubState(muted: false)
        compact.receive(baseline, alert: false)
        var compactFinish: (() -> Void)?
        compact.scheduleCompletion = { compactFinish = $0 }
        var bannerOnly = NotificationOptions()
        guard bannerOnly.popupDone else { throw fail }
        bannerOnly.popupDone = false
        compact.receive(feed(done, seq: 3, events: [completion], bannerOnly), alert: true)
        guard let compactFinish else { throw fail }
        compactFinish()
        guard !compact.expanded, compact.compact == completion else { throw fail }
        print("AgentHub macOS options, alert cursor, audio routing, unread, clicks and ZCode form promotion passed")
        return (compact, completion)
    }
}
