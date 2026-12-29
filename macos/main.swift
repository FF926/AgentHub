import UserNotifications
import AppKit
import SwiftUI

// Finder launches GUI apps with a limited PATH. Do not source shell profiles.
func extendSearchPath() {
    let env = ProcessInfo.processInfo.environment
    let home = FileManager.default.homeDirectoryForCurrentUser.path
    var bins = (env["PATH"] ?? "/usr/bin:/bin").split(separator: ":")
        .map(String.init).filter { $0.hasPrefix("/") }
    bins += ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin",
             home + "/.local/bin", home + "/.npm-global/bin", home + "/.volta/bin",
             home + "/.nvm/current/bin", home + "/.bun/bin"]
    let nvm = home + "/.nvm/versions/node"
    if let names = try? FileManager.default.contentsOfDirectory(atPath: nvm) {
        for name in names.sorted(by: { $0.localizedStandardCompare($1) == .orderedDescending }) {
            let directory = nvm + "/" + name + "/bin"
            if ["codex", "claude", "zcode", "zcode-acp", "agy"].contains(where: {
                FileManager.default.isExecutableFile(atPath: directory + "/" + $0)
            }) {
                bins.append(directory)
            }
        }
    }
    setenv("PATH", bins.joined(separator: ":"), 1)
}

// Merge adapter signals on the main queue, never touch AppKit from Rust threads.
private let changes = DispatchSource.makeUserDataAddSource(queue: .main)
private func signalChange() { changes.add(data: 1) }

@MainActor final class AppDelegate: NSObject, NSApplicationDelegate {
    private let hub = HubState()
    private let systemNotices = SystemNotices()
    private var windows: Windows?
    private var statusItem: NSStatusItem?
    private var scheduled = false
    private var menuSession: Session?
    private var chime: NSSound?

    func applicationDidFinishLaunching(_ notification: Notification) {
        if CommandLine.arguments.contains("--smoke-test") {
            do {
                try smokeTest()
                try HubClient.call("shutdown")
                print("AgentHub macOS smoke test passed")
                exit(0)
            } catch {
                FileHandle.standardError.write(Data("AgentHub smoke test failed: \(error)\n".utf8))
                exit(1)
            }
        }
        // Establish the cursor before init or the listener can publish a form.
        if !CommandLine.arguments.contains("--demo") { hub.refresh(alert: false) }
        hub.hooksReady = hub_listen() == 1
        if CommandLine.arguments.contains("--demo") {
            _ = hub.perform("demo", ["enabled": true])
        }
        hub.setDockVisible(hub.showInDock, persist: false)
        systemNotices.hub = hub
        UNUserNotificationCenter.current().delegate = systemNotices
        hub.notifySystem = { [weak self] in self?.systemNotices.deliver($0,$1) }
        installMenu()
        hub.playNotice = { [weak self] waiting in
            guard let self else { return }
            self.chime?.stop()
            self.chime = NSSound(named: NSSound.Name(waiting ? "Glass" : "Pop"))
            if self.chime?.play() != true { NSSound.beep() }
        }
        windows = Windows(hub)
        windows?.onChange = { [weak self] in self?.updateStatus() }
        NSWorkspace.shared.notificationCenter.addObserver(self, selector: #selector(displayOff(_:)),
                                                          name: NSWorkspace.screensDidSleepNotification, object: nil)
        NSWorkspace.shared.notificationCenter.addObserver(self, selector: #selector(displayOn(_:)),
                                                          name: NSWorkspace.screensDidWakeNotification, object: nil)
        NSWorkspace.shared.notificationCenter.addObserver(self, selector: #selector(motionChanged(_:)),
            name: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification, object: nil)
        NotificationCenter.default.addObserver(self, selector: #selector(motionChanged(_:)),
            name: .NSProcessInfoPowerStateDidChange, object: nil)
        changes.setEventHandler { [weak self] in
            guard let self, !self.scheduled else { return }
            self.scheduled = true
            DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(20)) { [weak self] in
                self?.scheduled = false
                self?.hub.refresh()
            }
        }
        changes.resume()
        hub_wake(signalChange)
        if !hub.snapshot.demo { _ = hub.perform("init") }
        hub.refresh(alert: false)
        windows?.place()
        if hub.snapshot.demo || !hub.message.isEmpty { hub.open(.list) }
    }

    @objc private func statusClick(_ button: NSStatusBarButton) {
        let event = NSApp.currentEvent
        if NSApp.isHidden { NSApp.unhide(nil) }
        guard event?.type == .rightMouseUp || event?.modifierFlags.contains(.control) == true else {
            hub.openList(nil)
            return
        }
        let menu = NSMenu()
        menuSession = hub.recent
        if menuSession?.canOpenOriginal == true && !hub.snapshot.demo {
            menu.addItem(withTitle: "回到原会话", action: #selector(returnToThread), keyEquivalent: "").target = self
        }
        let entries: [(String, Selector)] = [
            ("显示会话", #selector(showList)), ("新建智能体会话…", #selector(start)),
            ("查看用量", #selector(usage)), ("显示或隐藏桌宠", #selector(togglePet)),
            ("悬浮窗设置", #selector(settings))
        ]
        for (title, handler) in entries {
            menu.addItem(withTitle: title, action: handler, keyEquivalent: "").target = self
        }
        let position = NSMenu(title: "悬浮位置")
        for place in Placement.allCases {
            let label = place == .top && hub.snapshot.options.island ? "顶部灵动岛" : place.rawValue
            let choice = position.addItem(withTitle: label, action: #selector(dockHUD(_:)), keyEquivalent: "")
            choice.target = self
            choice.representedObject = place.rawValue
            choice.state = hub.placement == place ? .on : .off
        }
        menu.addItem(withTitle: "悬浮位置", action: nil, keyEquivalent: "").submenu = position
        menu.addItem(.separator())
        menu.addItem(withTitle: "退出 AgentHub", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        menu.popUp(positioning: nil, at: NSPoint(x: 0, y: button.bounds.minY), in: button)
        menuSession = nil
    }

    @objc private func dockHUD(_ sender: NSMenuItem) {
        guard let value = sender.representedObject as? String,
              let place = Placement(rawValue: value) else { return }
        windows?.dock(place)
    }

    @objc private func returnToThread() {
        if let session = menuSession, !hub.openOriginal(session), !hub.expanded {
            let error = hub.message
            hub.open(.list)
            hub.message = error
        }
    }

    private func installMenu() {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        statusItem = item
        if let button = item.button {
            button.image = AppArtwork.menuImage()
            button.imageScaling = .scaleProportionallyDown
            button.setAccessibilityLabel("AgentHub")
            button.target = self
            button.action = #selector(statusClick(_:))
            button.toolTip = "AgentHub · 单击查看会话，右键打开菜单"
            _ = button.sendAction(on: [.leftMouseUp, .rightMouseUp])
        }
        updateStatus()

        let main = NSMenu()
        let actionsMenu = NSMenu(title: "AgentHub")
        let commands: [(String, Selector, String)] = [
            ("新建会话…", #selector(start), "n"), ("显示会话", #selector(showList), "1"),
            ("查看用量", #selector(usage), "2"), ("悬浮窗设置…", #selector(settings), ",")
        ]
        for (title, handler, key) in commands {
            actionsMenu.addItem(withTitle: title, action: handler, keyEquivalent: key).target = self
        }
        actionsMenu.addItem(.separator())
        actionsMenu.addItem(withTitle: "退出 AgentHub", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        main.addItem(withTitle: "AgentHub", action: nil, keyEquivalent: "").submenu = actionsMenu
        let edit = NSMenu(title: "编辑")
        let actions: [(String, Selector, String)] = [
            ("撤销", NSSelectorFromString("undo:"), "z"),
            ("剪切", #selector(NSText.cut(_:)), "x"),
            ("复制", #selector(NSText.copy(_:)), "c"),
            ("粘贴", #selector(NSText.paste(_:)), "v"),
            ("全选", #selector(NSText.selectAll(_:)), "a")
        ]
        for (title, action, key) in actions {
            edit.addItem(withTitle: title, action: action, keyEquivalent: key)
        }
        main.addItem(withTitle: "编辑", action: nil, keyEquivalent: "").submenu = edit
        NSApp.mainMenu = main
    }

    private func updateStatus() {
        guard let button = statusItem?.button else { return }
        let count = hub.badge.count
        let badge = count == 0 ? "" : (hub.snapshot.options.showCounts
            ? (count > 99 ? "99+" : String(count)) : "•")
        let title = button.image == nil ? "AgentHub " + badge : badge
        if button.title != title { button.title = title }
        let position: NSControl.ImagePosition = title.isEmpty ? .imageOnly : .imageLeft
        if button.imagePosition != position { button.imagePosition = position }
    }

    @objc private func showList() { hub.openList(nil) }
    @objc private func start() { hub.open(hub.snapshot.demo ? .settings : .start) }
    @objc private func settings() { hub.open(.settings) }
    @objc private func togglePet() { hub.pet.toggle() }
    @objc private func usage() { hub.open(.usage) }
    @objc private func motionChanged(_ note: Notification) {
        DispatchQueue.main.async { [weak self] in self?.windows?.place() }
    }
    @objc private func displayOff(_ note: Notification) { windows?.sleep(true) }
    @objc private func displayOn(_ note: Notification) { windows?.sleep(false) }

    func applicationDidChangeScreenParameters(_ notification: Notification) { windows?.screensChanged() }
    func applicationDidHide(_ notification: Notification) { windows?.visibilityChanged() }
    func applicationDidUnhide(_ notification: Notification) { windows?.visibilityChanged() }
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        showList()
        return true
    }
    func applicationWillTerminate(_ notification: Notification) {
        changes.cancel()
        _ = try? HubClient.call("shutdown")
    }

    private func checkDesktopStates() throws {
        let fail = HubClient.Failure(message: "桌面会话身份或发送回执异常。")
        let data = try HubClient.call("snapshot")
        guard let object = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              let rows = object["sessions"] as? [[String: Any]] else { throw fail }
        for name in ["Antigravity", "ZCode"] {
            guard var fields = rows.first(where: { $0["agent"] as? String == name }) else { throw fail }
            fields["sourceId"] = name.lowercased() + ":example"
            fields["relay"] = "desktop"
            fields["request"] = "current"
            fields["readonly"] = false
            fields["canReply"] = true
            fields["canText"] = true
            func sample() throws -> Session {
                try JSONDecoder().decode(Session.self, from: JSONSerialization.data(withJSONObject: fields))
            }
            let ready = try sample()
            guard ready.originalDesktop, ready.editable, ready.continuationRoute,
                  !ready.project.isEmpty, ready.title?.isEmpty == false, !ready.promptPreview.isEmpty else { throw fail }
            fields["request"] = "next"
            fields["delivery"] = "pending"
            let sending = try sample()
            guard !sending.editable, sending.channelBusy, sending.follows(ready),
                  sending.panelIdentity == ready.panelIdentity else { throw fail }
            fields["delivery"] = "accepted"
            let received = try sample()
            guard received.editable, received.follows(sending), !received.guidance.isEmpty else { throw fail }
            fields["sourceId"] = name.lowercased() + ":other"
            if try sample().follows(ready) { throw fail }
            if name == "Antigravity" {
                fields["agyOrigin"] = "ide"
                if try sample().editable { throw fail }
            }
        }
        guard var fields = rows.first(where: { $0["status"] as? String == "question" }) else { throw fail }
        fields["relay"] = "interaction"
        fields["agent"] = "ZCode"
        fields["skipHint"] = "全部跳过将拒绝本次提问。"
        let encoded = try JSONSerialization.data(withJSONObject: fields)
        let interactive = try JSONDecoder().decode(Session.self, from: encoded)
        guard interactive.interactive, !interactive.originalDesktop,
              interactive.canSkipQuestion, interactive.skipExplanation == "全部跳过将拒绝本次提问。",
              interactive.editable, !interactive.continuationRoute else { throw fail }
        fields["detail"] = interactive.summary + "\n可多选" + interactive.options.indices.map {
            "\n" + interactive.options[$0] + "  " + interactive.explanation($0)
        }.joined()
        let multi = try JSONSerialization.data(withJSONObject: fields)
        if try JSONDecoder().decode(Session.self, from: multi).interactionNote != "可多选" { throw fail }
        fields["readonly"] = true
        fields["id"] = "read-only-reminder"
        fields["updated"] = interactive.updated + 1
        let passive = try JSONDecoder().decode(Session.self, from: JSONSerialization.data(withJSONObject: fields))
        let mixed = Snapshot(sessions: [passive, interactive], notice: "", revision: 1, demo: true, watching: false)
        guard !passive.interactive, mixed.sorted.first?.key == interactive.key,
              mixed.companionBadge == Snapshot.Badge(count: 1, waiting: true) else { throw fail }
        let probe = HubState(muted: true)
        probe.receive(mixed, alert: false)
        probe.focusPending()
        guard probe.page == .interaction(interactive.key) else { throw fail }
        probe.drafts[interactive.key] = "仅用于上一题"
        fields["readonly"] = false
        fields["id"] = interactive.id
        fields["request"] = interactive.request + "-next"
        let next = try JSONDecoder().decode(Session.self, from: JSONSerialization.data(withJSONObject: fields))
        probe.receive(Snapshot(sessions: [next], notice: "", revision: 2, demo: true, watching: false), alert: false)
        probe.focusPending()
        guard probe.page == .interaction(next.key), probe.answer(for: next) == nil else { throw fail }
        print("AgentHub macOS desktop reply target and receipt states passed")
    }

    private func checkUsage() throws -> HubState {
        let fail = HubClient.Failure(message: "额度单位、明细过期或条件快照不符合预期。")
        let live = try HubClient.snapshot()
        guard try HubClient.snapshot(ifRevision: live.revision) == nil,
              try HubClient.snapshot(ifRevision: live.revision &+ 1)?.revision == live.revision else { throw fail }
        let now = floor(Date().timeIntervalSince1970)
        let payload: [String: Any] = [
            "sessions": [], "notice": "", "demo": false, "watching": true, "revision": 1,
            "refreshing": true, "refreshingAgent": "Antigravity",
            "providers": [
                ["agent": "Antigravity", "quota": -1, "quotaAmount": 0, "quotaAt": now,
                 "resetAt": now + 180, "weeklyAmount": 123456, "weeklyAt": now, "weeklyResetAt": now + 600],
                ["agent": "ZCode", "usageDetail": "MCP 剩余 0 次", "detailAt": now,
                 "expiresAt": now + 300, "detailExpiresAt": now + 60]
            ] as [[String: Any]]
        ]
        let sample = try JSONDecoder().decode(Snapshot.self, from: JSONSerialization.data(withJSONObject: payload))
        guard sample.stripAgents.isEmpty,
              var agy = sample.agents.first(where: { $0.agent == "Antigravity" }),
              var zcode = sample.agents.first(where: { $0.agent == "ZCode" }),
              sample.refreshTitle?.contains("Antigravity") == true,
              sample.nextExpiry(after: now) == now + 60, sample.nextExpiry(after: now + 60) == now + 180,
              sample.nextExpiry(after: now + 600) == nil,
              agy.leading == .amount(0), agy.leading?.percent == nil, agy.stripValue == "余 0",
              agy.secondary?.text == "123456", agy.secondary?.compact == "余 9999+",
              zcode.leading == nil, zcode.detail == "MCP 剩余 0 次", zcode.updatedAt == now else { throw fail }
        agy.resetAt = now - 1
        agy.weeklyAmount = nil
        agy.weekly = 0
        zcode.detailExpiresAt = now - 1
        guard agy.primary == nil, agy.leading == .percent(0), agy.stripValue?.contains("0%") == true,
              zcode.detail == nil, zcode.updatedAt == nil else { throw fail }
        agy.expiresAt = now
        guard agy.leading == nil else { throw fail }
        let probe = HubState(muted: true)
        probe.receive(sample, alert: false)
        probe.open(.usage)
        print("AgentHub macOS conditional snapshot, expiry, quota counts and independent MCP detail passed")
        return probe
    }

    private func checkDecisionQueue() throws -> Session {
        let fail = HubClient.Failure(message: "待办顺序、审批参数或截止校验失败。")
        let data = try HubClient.call("snapshot")
        guard let object = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              let rows = object["sessions"] as? [[String: Any]],
              var fields = rows.first(where: { $0["status"] as? String == "approval" }) else { throw fail }
        func sample() throws -> Session {
            try JSONDecoder().decode(Session.self, from: JSONSerialization.data(withJSONObject: fields))
        }
        func fixture(_ rows: [Session]) -> Snapshot {
            Snapshot(sessions: rows, notice: "", revision: 1, demo: true, watching: false)
        }
        fields["queueOrder"] = 1
        fields["updated"] = 120
        fields["deadlineMs"] = 1_700_000_000_500
        let first = try sample()
        let cutoff = Date(timeIntervalSince1970: 1_700_000_000.5)
        guard first.remainingSeconds(at: cutoff.addingTimeInterval(-0.001)) == 1,
              first.remainingSeconds(at: cutoff) == 0, first.remainingSeconds(at: cutoff.addingTimeInterval(1)) == 0,
              first.canReturn == true, !first.canSkipQuestion else { throw fail }
        let probe = HubState(muted: false)
        probe.receive(fixture([]), alert: false)
        probe.receive(fixture([first]), alert: true)
        guard !probe.expanded, probe.badge.count == 0 else { throw fail }
        // A prompt already at its deadline cannot alert. Also exercise
        // the submit path as if the panel were open before expiry.
        probe.open(.interaction(first.key))
        probe.submit(first.key, allow: true)
        guard probe.message.contains("截止") else { throw fail }
        probe.message = ""
        probe.returnNative(first.key)
        guard probe.message.contains("截止"), (try HubClient.snapshot()).pending == 2 else { throw fail }

        fields["deadlineMs"] = nil
        fields["updated"] = 180
        fields["approvalTarget"] = "编辑 · 资料/坐标系.json"
        let parameters = String(repeating: "配置项=值\n", count: 682) + "末尾参数"
        fields["detail"] = parameters
        let updated = try sample()
        fields["highRisk"] = true
        let risky = try sample()
        fields["detail"] = "同一请求的新参数"
        let revised = try sample()
        fields["detail"] = parameters
        fields["highRisk"] = nil
        let review = HubState(muted: true)
        review.receive(fixture([risky]), alert: false)
        review.open(.interaction(risky.key))
        var prompts = 0
        review.confirmHighRisk = { _ in prompts += 1; return false }
        review.submit(risky.key, allow: true)
        guard prompts == 1, review.expanded, review.page == .interaction(risky.key),
              risky.matchesHighRiskApproval(risky), !revised.matchesHighRiskApproval(risky),
              !updated.matchesHighRiskApproval(risky), try HubClient.snapshot().pending == 2 else { throw fail }
        // A changed payload keeps its request key but loses the prior consent.
        let replacement = fixture([revised])
        review.confirmHighRisk = { [weak review] _ in
            prompts += 1
            review?.receive(replacement, alert: false)
            return true
        }
        review.submit(risky.key, allow: true)
        guard prompts == 2, review.message.contains("重新核对"),
              try HubClient.snapshot().pending == 2 else { throw fail }
        // A stale local card also fails the final read from the demo core.
        review.confirmHighRisk = { _ in prompts += 1; return true }
        review.submit(revised.key, allow: true)
        guard prompts == 3, review.message.contains("重新核对"),
              try HubClient.snapshot().pending == 2 else { throw fail }
        review.collapse()
        fields["queueOrder"] = 2
        fields["updated"] = 120
        fields["request"] = "another-request"
        let second = try sample()
        fields["queueOrder"] = 0
        fields["request"] = "no-details"
        fields["detail"] = "  \n"
        let incomplete = try sample()
        let queue = fixture([incomplete, second, updated])
        let shortcuts = HubState(muted: true)
        shortcuts.receive(fixture([updated]), alert: false)
        shortcuts.openMeter(updated.agent)
        guard shortcuts.page == .interaction(updated.key), shortcuts.expanded else { throw fail }
        shortcuts.collapse()
        shortcuts.receive(queue, alert: false)
        shortcuts.openMeter(updated.agent)
        guard shortcuts.page == .list, shortcuts.scope == updated.agent, shortcuts.filter == 0,
              shortcuts.listRows.count == 3 else { throw fail }
        shortcuts.collapse()
        let expected = [first.key, second.key]
        guard !incomplete.interactive, updated.key == first.key, updated.remainingSeconds() == nil,
              updated.interactionTarget == "编辑 · 资料/坐标系.json", updated.interactionNote.count == 4096,
              updated.interactionNote == parameters,
              fixture([second, first]).requests.map(\.key) == expected, queue.requests.map(\.key) == expected,
              Array(queue.sorted.prefix(2)).map(\.key) == expected else { throw fail }
        probe.collapse()
        probe.receive(fixture([]), alert: false)
        probe.receive(queue, alert: true)
        guard probe.page == .interaction(updated.key) else { throw fail }
        probe.turnInteraction(updated.key, delta: 1)
        probe.receive(queue, alert: true)
        probe.focusPending()
        guard probe.page == .interaction(second.key) else { throw fail }
        probe.collapse()
        probe.focusPending()
        guard probe.page == .interaction(updated.key) else { throw fail }
        print("AgentHub macOS arrival order, request rotation, expiry and unabridged parameters passed")
        return updated
    }

    private func checkInteractions(panel: NSPanel, question: Session, approval: Session) throws {
        let failure = HubClient.Failure(message: "提问弹窗、键盘选择或待办身份核对失败。")
        guard question.interactive, approval.interactive, question.options.count >= 2,
              question.queueOrder != nil, approval.queueOrder != nil, approval.canReturn == true,
              approval.approvalTarget?.isEmpty == false, (approval.remainingSeconds() ?? 0) > 0,
              question.canSkip == true, !question.explanation(0).isEmpty,
              question.questionHeader?.isEmpty == false else { throw failure }

        func fixture(_ rows: [Session]) -> Snapshot {
            Snapshot(sessions: rows, notice: "", revision: 1, demo: true, watching: false)
        }
        let one = fixture([question])
        let two = fixture([question, approval])
        let probe = HubState(muted: false)
        let quiet = HubState(muted: true)
        var activated = false
        probe.activateEditor = { activated = true }
        for ui in [probe, quiet] {
            ui.receive(fixture([]), alert: false)
            ui.receive(one, alert: true)
        }
        guard !activated, probe.expanded, probe.page == .interaction(question.key),
              !quiet.expanded, quiet.snapshot.pending == 1 else { throw failure }
        probe.receive(two, alert: true)
        guard probe.page == .interaction(question.key), !activated else { throw failure }

        func render(_ row: Session) throws {
            probe.panelWidth = 560
            probe.cardHeight = row.interactionHeight(width: probe.panelWidth)
            let host = NSHostingView(rootView: HUD(hub: probe))
            host.sizingOptions = []
            panel.contentView = host
            panel.setContentSize(NSSize(width: probe.panelWidth, height: probe.cardHeight + 56))
            host.layoutSubtreeIfNeeded()
            guard host.bounds.width > 0, host.bounds.height >= probe.cardHeight else { throw failure }
        }
        try render(question)
        guard probe.interactionKey(code: 18, number: 1, editing: false, repeated: false),
              probe.answer(for: question) == question.options[0],
              probe.interactionKey(code: 125, number: nil, editing: false, repeated: false),
              probe.answer(for: question) == question.options[1],
              probe.interactionKey(code: 126, number: nil, editing: false, repeated: false),
              probe.answer(for: question) == question.options[0] else { throw failure }

        probe.selectInteraction(question.key, choice: question.options.count)
        probe.drafts[question.key] = "输入 123，不应切换选项"
        guard !probe.interactionKey(code: 18, number: 1, editing: true, repeated: false),
              probe.answer(for: question) == probe.drafts[question.key] else { throw failure }
        try render(question)
        probe.turnInteraction(question.key, delta: 1)
        guard probe.page == .interaction(approval.key),
              probe.interactionKey(code: 49, number: nil, editing: false, repeated: true),
              probe.interactionKey(code: 36, number: nil, editing: true, repeated: true),
              !probe.interactionKey(code: 36, number: nil, editing: false, repeated: false) else { throw failure }
        try render(approval)
        probe.panelAsleep = true
        probe.submit(approval.key, allow: true)
        probe.panelAsleep = false
        probe.skip(approval.key)
        probe.turnInteraction(approval.key, delta: -1)
        probe.returnNative(approval.key)
        guard probe.page == .interaction(question.key),
              probe.interactionKey(code: 53, number: nil, editing: false, repeated: false),
              !probe.expanded, probe.snapshot.pending == 2,
              probe.answer(for: question) == "输入 123，不应切换选项" else { throw failure }

        // A delayed UI action for the first card must never apply to the next.
        probe.open(.interaction(approval.key))
        probe.skip(question.key)
        probe.submit(question.key)
        guard probe.page == .interaction(approval.key), (try HubClient.snapshot()).pending == 2 else { throw failure }
        probe.open(.start)
        probe.receive(fixture([]), alert: false)
        probe.receive(two, alert: true)
        guard probe.page == .start else { throw failure }
        let longRequest = try checkDecisionQueue()
        probe.receive(fixture([longRequest]), alert: false)
        probe.open(.interaction(longRequest.key))
        try render(longRequest)
        guard probe.cardHeight == 540 else { throw failure }
        print("AgentHub macOS automatic question, mute, keyboard, drafts, queue and stale actions passed")
    }

    private func checkPetClips(_ panel: FloatingPanel) throws {
        let fail = HubClient.Failure(message: "宠物图集、动作绑定或状态预览校验失败。")
        let sheet = try CompanionSheet.decode(CompanionSheet.exportData())
        try SkinGallery.check(panel: panel, sheet: sheet)
        guard sheet.width == 1536, sheet.height == 1872,
              PetMood.allCases.map(\.defaultClip) == [0, 7, 6, 3, 4, 0, 4, 8, 8, 7, 7, 6, 5, 0, 0],
              PetMood.allCases.map(\.rawValue) == Array(0...14),
              PetMood.sequence.count == 15, Set(PetMood.sequence) == Set(PetMood.allCases),
              Set(PetMood.allCases.map(\.title)).count == 15,
              Set(PetMood.allCases.map(\.symbol)).count == 15,
              Set(CompanionSheet.sheetNames).count == 9,
              CompanionSheet.selectedRow(.sleep) == nil, !CompanionSheet.animatedSleep,
              PetMood.current(3) == .working, PetMood.current(4) == .waiting,
              PetMood.current(7) == .approval, PetMood.current(5) == .done,
              PetMood.current(5, celebrating: true) == .celebrate,
              PetMood.current(6) == .sleep, PetMood.current(0, celebrating: true) == .idle
        else { throw fail }
        var migrated = CompanionSheet.migrated(["1": 2, "2": 8, "7": 3, "12": 9])
        guard migrated["7"] == 3, migrated["8"] == 2, migrated["9"] == 2,
              migrated["10"] == 2, migrated["11"] == 8, migrated["12"] == nil else { throw fail }
        migrated["8"] = nil
        guard CompanionSheet.migrated(migrated) == migrated else { throw fail }
        CompanionSheet.bind(.thinking, to: 1)
        CompanionSheet.bind(.reading, to: 1)
        CompanionSheet.bind(.reading, to: nil)
        guard CompanionSheet.row(.thinking) == 1, CompanionSheet.row(.reading) == 8 else { throw fail }
        CompanionSheet.bind(.thinking, to: nil)
        for row in CompanionSheet.counts.indices {
            guard let last = CompanionSheet.tile(sheet, row, CompanionSheet.counts[row] - 1),
                  let native = CompanionSheet.nativeClip(row, tick: CompanionSheet.counts[row] - 1),
                  native.isValid, native.size == NSSize(width: 96, height: 96),
                  last.isValid, last.size == NSSize(width: 192, height: 208) else { throw fail }
        }
        CompanionSheet.bind(.working, to: 2)
        CompanionSheet.bind(.working, to: 9)
        guard CompanionSheet.assignment(.working) == 2,
              CompanionSheet.row(.waiting) == 6 else { throw fail }
        CompanionSheet.bind(.working, to: nil)
        guard CompanionSheet.assignment(.working) == nil else { throw fail }
        for state in PetMood.allCases {
            let row = (state.defaultClip + 1) % 9
            CompanionSheet.bind(state, to: row)
            guard CompanionSheet.row(state) == row, CompanionSheet.assignment(state) == row else { throw fail }
            CompanionSheet.bind(state, to: nil)
            guard CompanionSheet.row(state) == state.defaultClip else { throw fail }
        }
        let preferences = NSHostingView(rootView: PetPreferences(hub: hub))
        preferences.sizingOptions = []
        panel.contentView = preferences
        panel.setContentSize(NSSize(width: 548, height: 720))
        preferences.layoutSubtreeIfNeeded()
        guard preferences.bounds.width > 0 else { throw fail }
    }

    // In demo mode the Rust bridge keeps all changes to the skin in memory.
    private func checkPet(panel: FloatingPanel) throws {
        let fail = HubClient.Failure(message: "水獭图层、待办提醒、动效或皮肤校验失败。")
        guard hub.snapshot.demo, let status = hub.snapshot.pet, status.pose == 4,
              status.cue == hub.snapshot.requests.first?.request, !status.cue.isEmpty,
              status.count == hub.snapshot.requests.count, status.running == hub.snapshot.running
        else { throw fail }
        try checkPetClips(panel)
        let resting = PetArtwork.pixels(0, 0)
        guard resting.count == 96 * 96 * 4, resting[3] == 0, resting.contains(255),
              PetArtwork.pixels(4, 0) != resting, PetArtwork.pixels(4, 2) != PetArtwork.pixels(4, 6),
              PetArtwork.pixels(7, 0) != resting, PetArtwork.pixels(7, 0) != PetArtwork.pixels(4, 0),
              PetArtwork.pixels(5, 0) != PetArtwork.pixels(7, 0)
        else { throw fail }
        let player = PetPlayer()
        defer { player.stop() }
        func sample(_ pose: UInt8, _ cue: String = "", _ mood: PetMood? = nil) -> PetStatus {
            PetStatus(pose: pose, cue: cue, count: cue.isEmpty ? 0 : status.count,
                      running: Int(pose), theme: status.theme, mode: status.mode,
                      name: status.name, revision: status.revision, hasCustom: status.hasCustom, mood: mood?.rawValue)
        }
        for stage in [PetMood.thinking, .reading, .writing, .executing] {
            let before = player.rendered
            player.update(sample(1, "same-task", stage), policy: .normal, muted: false)
            guard player.rendered == before + 1, player.mood == stage,
                  player.image?.isValid == true, player.scheduled else { throw fail }
        }
        player.update(sample(5, "round", .done), policy: .normal, muted: false)
        guard !player.celebrating, player.mood == .done else { throw fail }
        player.update(sample(5, "all-done", .celebrate), policy: .normal, muted: false)
        guard player.celebrating, player.mood == .celebrate else { throw fail }
        for stage in [PetMood.failed, .paused, .cancelled] {
            player.update(sample(5, "stopped", stage), policy: .normal, muted: false)
            guard player.mood == stage, !player.celebrating, CompanionSheet.assignment(stage) == stage.defaultClip,
                  player.image?.isValid == true else { throw fail }
            player.update(sample(5, "stopped", stage), policy: .still, muted: true)
            guard player.mood == stage, !player.scheduled else { throw fail }
        }
        for (state, stage) in [("error", PetMood.failed), ("paused", PetMood.paused), ("cancelled", PetMood.cancelled)] {
            var legacy = sample(5, state + ":task")
            legacy.state = state
            player.update(legacy, policy: .normal, muted: false)
            guard player.mood == stage, !player.celebrating else { throw fail }
        }
        player.update(sample(5, "fresh-completion"), policy: .normal, muted: false)
        guard player.celebrating else { throw fail }
        CompanionSheet.bind(.upgrade, to: 1)
        player.update(sample(5, "fresh-completion"), policy: .normal, muted: false)
        guard player.celebrating, CompanionSheet.row(.celebrate) == 4,
              CompanionSheet.row(.upgrade) == 1 else { throw fail }
        CompanionSheet.bind(.upgrade, to: nil)
        player.update(sample(7, "new-approval"), policy: .normal, muted: false)
        guard !player.celebrating else { throw fail }
        player.update(sample(5, "fresh-completion"), policy: .normal, muted: false)
        guard !player.celebrating else { throw fail }
        player.update(sample(5, "quiet-completion"), policy: .still, muted: false)
        guard !player.scheduled else { throw fail }
        for pose in UInt8(1)...3 {
            player.update(sample(pose), policy: .normal, muted: false)
            guard player.scheduled else { throw fail }
        }
        let idle = PetPlayback(sample(0), policy: .economical, muted: false)
        let working = PetPlayback(sample(3), policy: .normal, muted: false)
        let interrupted = idle.clip(after: working)
        guard interrupted.pose == 0, interrupted.frames.isEmpty, idle.clip(after: idle).frames.isEmpty
        else { throw fail }
        for pose: UInt8 in [4, 5, 7] {
            let action = sample(pose, "event")
            let normal = PetPlayback(action, policy: .normal, muted: false)
            let reduced = PetPlayback(action, policy: .still, muted: false)
            let quiet = PetPlayback(action, policy: .normal, muted: true)
            let eco = PetPlayback(action, policy: .economical, muted: false).clip(after: working)
            guard eco.pose == pose, eco.frames == [2, 6, 10],
                  normal.clip(after: working).frames.count == 12,
                  normal.clip(after: normal).frames.isEmpty,
                  reduced.clip(after: working).frames.isEmpty, quiet.clip(after: working).frames.isEmpty
            else { throw fail }
        }
        player.update(sample(0), policy: .normal, muted: false)
        player.rest()
        guard player.sleeping, player.mood == .sleep, !player.scheduled else { throw fail }
        for row in CompanionSheet.counts.indices {
            CompanionSheet.bind(.sleep, to: row)
            player.update(sample(0), policy: .normal, muted: false)
            guard player.sleeping, player.scheduled, CompanionSheet.selectedRow(.sleep) == row else { throw fail }
        }
        player.wake()
        guard !player.sleeping, player.mood == .idle else { throw fail }
        player.update(sample(0), policy: .economical, muted: false)
        player.rest()
        guard player.sleeping, !player.scheduled else { throw fail }
        CompanionSheet.bind(.sleep, to: nil)
        player.update(status, policy: .normal, muted: false)
        let draws = player.rendered
        for _ in 0..<100 { player.update(status, policy: .normal, muted: false) }
        guard player.rendered == draws, !player.sleeping, player.scheduled,
              player.badge == hub.snapshot.companionBadge, player.image?.isValid == true else { throw fail }
        player.update(sample(4, status.cue + "-new"), policy: .normal, muted: false)
        guard player.rendered == draws + 1, player.scheduled else { throw fail }
        player.update(status, policy: .still, muted: false)
        guard !player.scheduled, player.badge.count == status.count,
              MotionPolicy.resolve(mode: "eco", reduced: true, lowPower: false) == .still,
              MotionPolicy.resolve(mode: "auto", reduced: false, lowPower: true) == .economical
        else { throw fail }
        player.update(status, policy: .normal, muted: false)
        guard player.scheduled else { throw fail }
        player.stop()
        player.update(status, policy: .normal, muted: false)
        guard player.scheduled else { throw fail }
        player.update(status, policy: .normal, muted: true)
        guard !player.scheduled else { throw fail }
        player.update(status, policy: .normal, muted: false)
        guard player.scheduled else { throw fail }
        for tick in 0...60 {
            let time = UInt64(tick) * MotionPolicy.normal.period
            guard MotionPolicy.normal.frameIndex(elapsed: time, count: 12) == tick % 12 else { throw fail }
        }
        guard MotionPolicy.economical.frameIndex(elapsed: 480_000_000, count: 3) == nil,
              MotionPolicy.still.frameIndex(elapsed: 80_000_000, count: 12) == nil else { throw fail }
        let pet = NSHostingView(rootView: Companion(hub: hub, player: player))
        pet.sizingOptions = []
        panel.contentView = pet
        panel.setContentSize(Companion.size)
        pet.layoutSubtreeIfNeeded()
        guard pet.bounds.width > 0, pet.bounds.height > 0 else { throw fail }
        let motion = PanelMotion()
        motion.settle(false)
        motion.update(expanded: true, animated: true) {}
        guard motion.moving, !motion.holdingFrame else { throw fail }
        motion.update(expanded: false, animated: true) {}
        guard !motion.moving, !motion.revealed else { throw fail }
        motion.settle(true)
        motion.update(expanded: false, animated: true) {}
        guard motion.holdingFrame else { throw fail }
        motion.update(expanded: true, animated: false) {}
        guard !motion.moving, motion.revealed else { throw fail }
        print("AgentHub macOS pet loops, cues, wake, idle and motion policy passed")

        guard hub.perform("petSettings", ["reset": true]) else { throw fail }
        let classic = PetArtwork.pixels(0, 0)
        guard hub.perform("petSettings", ["theme": "ocean"]), hub.snapshot.pet?.theme == "ocean",
              PetArtwork.pixels(0, 0) != classic,
              hub.perform("petSettings", ["mode": "eco"]), hub.snapshot.pet?.mode == "eco",
              !hub.perform("petSettings", ["theme": "invalid"]), hub.snapshot.pet?.theme == "ocean"
        else { throw fail }
        let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".json")
        let pack: [String: Any] = [
            "version": 1, "name": "测试皮肤", "fur": "#CDAB86", "cream": "#F7E8C8",
            "accent": "#93EBDF", "laptop": "#C3D5F6", "badge": [1, 2, 4, 8, 16]
        ]
        try JSONSerialization.data(withJSONObject: pack).write(to: file, options: .withoutOverwriting)
        defer { try? FileManager.default.removeItem(at: file) }
        guard hub.perform("petSettings", ["importPath": file.path]), hub.snapshot.pet?.theme == "custom",
              hub.snapshot.pet?.name == "测试皮肤", hub.snapshot.pet?.hasCustom == true else { throw fail }
        let imported = PetArtwork.pixels(0, 0)
        try Data("{}".utf8).write(to: file)
        guard !hub.perform("petSettings", ["importPath": file.path]), PetArtwork.pixels(0, 0) == imported,
              hub.perform("petSettings", ["reset": true]), hub.snapshot.pet?.theme == "classic",
              hub.snapshot.pet?.mode == "auto", hub.snapshot.pet?.hasCustom == true,
              PetArtwork.pixels(0, 0) == classic, imported != classic else { throw fail }
        print("AgentHub macOS pet theme, import, invalid update and reset passed")
    }

    private func checkWorkRendering(_ scroll: NSScrollView, _ renderer: ConversationText.Coordinator,
                                    _ document: NSTextView) throws {
        let fail = HubClient.Failure(message: "工作过程、用时或消息原文校验失败。")
        let summary = "执行了 1 条命令，搜索了 5 次网页"
        let answer = HistoryMessage(role: "assistant", text: "回复正文", at: 100, md: nil)
        let next = HistoryMessage(role: "user", text: "继续", at: 300, md: nil)
        var measured = answer
        measured.workSummary = summary
        measured.workSeconds = 89
        renderer.display(scroll, agent: "Codex", rows: [measured, next, answer], jump: 8, duration: "7秒")
        guard document.string == "用时 1分钟 29秒\n回复正文\n继续\n用时 7秒\n回复正文\n",
              !renderer.textView(document, clickedOnLink: "fold-2", at: 0),
              !renderer.textView(document, clickedOnLink: "fold-9999", at: 0),
              renderer.textView(document, clickedOnLink: "fold-0", at: 0),
              document.string.hasPrefix("用时 1分钟 29秒\n" + summary + "\n回复正文\n"),
              document.string.contains("用时 7秒"),
              renderer.originalMessage(at: 0) == nil, renderer.originalMessage(at: 1) == nil,
              renderer.originalMessage(at: 2) == answer.text,
              renderer.textView(document, clickedOnLink: "fold-0", at: 0),
              !document.string.contains(summary) else { throw fail }

        measured.workSeconds = 0
        renderer.display(scroll, agent: "Codex", rows: [measured, next], jump: 9, duration: "7秒")
        guard document.string == "工作过程\n回复正文\n继续\n",
              renderer.textView(document, clickedOnLink: "fold-0", at: 0),
              document.string.contains(summary) else { throw fail }
        renderer.display(scroll, agent: "Codex", rows: [answer], jump: 10)
        guard document.string == answer.text + "\n" else { throw fail }
    }

    private func checkTableRendering(_ scroll: NSScrollView, _ renderer: ConversationText.Coordinator,
                                     _ document: NSTextView) throws {
        let fail = HubClient.Failure(message: "表格排版或原文切换失败。")
        try checkWorkRendering(scroll, renderer, document)
        try ChatLinkChecks.verify(scroll, renderer, document)
        let invalid = HistoryMessage(role: "assistant", text: "🌏原文", at: 0,
            md: HistoryMessage.Markdown(text: "🌏原文", runs: [.init(start: 1, len: 1, style: 16)],
                tables: [[[[0, 1], [2, 4]]], [[[0, Int.max]]], [[[]]]]))
        renderer.display(scroll, agent: "Codex", rows: [invalid], jump: 11)
        guard document.string == invalid.text + "\n", renderer.tableTSV(at: 0) == nil else { throw fail }
        for cols in [2, 5] {
            let sample = [["编号", "描述", "数量", "日期", "状态"],
                          ["🌏", "东 │ 西" + String(repeating: "长字段", count: 28), "", "周一", "有效"]]
            var flat = ""
            var ranges = [[[Int]]]()
            for row in sample {
                if !flat.isEmpty { flat += "\n" }
                var cells = [[Int]]()
                for cell in row.prefix(cols) {
                    if !cells.isEmpty { flat += " │ " }
                    let start = flat.utf16.count
                    flat += cell
                    cells.append([start, flat.utf16.count])
                }
                ranges.append(cells)
            }
            let links: [HistoryMessage.Markdown.Link] = [
                .init(start: 0, len: 2, kind: "web", target: ChatLinkChecks.web),
                .init(start: ranges[1][1][0], len: 5, kind: "file", target: ChatLinkChecks.file)
            ]
            let message = HistoryMessage(role: "assistant", text: "| 原文 |", at: 0,
                md: HistoryMessage.Markdown(text: flat, runs: [], tables: [ranges], links: links))
            let step = HistoryMessage(role:"assistant",text:"中间记录",at:0,md:nil)
            renderer.display(scroll, agent:"Codex",rows:[step,message],jump:0)
            guard document.string.hasPrefix("工作过程\n"), !document.string.contains("中间记录"),
                  renderer.textView(document,clickedOnLink:"fold-0",at:0),
                  document.string.hasPrefix("工作过程\n中间记录\n"),
                  !document.string.contains("收起过程"),
                  (document.string as NSString).range(of:"中间记录").location < (document.string as NSString).range(of:flat.components(separatedBy:" │ ")[0]).location else {throw fail}
            renderer.display(scroll, agent: "Codex", rows: [message], jump: 1)
            let anchor = (document.string as NSString).range(of: "东 │ 西")
            let tsv = sample.map { $0.prefix(cols).joined(separator: "\t") }.joined(separator: "\n")
            guard anchor.location != NSNotFound, document.string.contains("🌏"),
                  ChatLinkChecks.target(in: document, label: "编号") == ChatLinkChecks.web,
                  ChatLinkChecks.target(in: document, label: "东 │ 西") == ChatLinkChecks.file,
                  ChatLinkChecks.target(in: document, label: "长字段") == nil,
                  renderer.originalMessage(at: 0) == message.text,
                  renderer.tableTSV(at: 0) == tsv, renderer.tableTSV(at: 1) == nil,
                  renderer.tableTSV(at: -1) == nil, renderer.originalMessage(at: Int.max) == nil,
                  let style = document.textStorage?.attribute(.paragraphStyle, at: anchor.location,
                                                              effectiveRange: nil) as? NSParagraphStyle,
                  let block = style.textBlocks.first as? NSTextTableBlock,
                  block.startingColumn == 1 else { throw fail }
            document.setSelectedRange(anchor)
            for theme in HubTheme.allCases {
                renderer.display(scroll, agent: "Codex", rows: [message], jump: 1, theme: theme)
                guard NSEqualRanges(document.selectedRange(), anchor),
                      (document.string as NSString).substring(with: anchor) == "东 │ 西" else { throw fail }
            }
            renderer.display(scroll, agent: "Codex", rows: [message], jump: 1, source: true)
            guard document.string.contains(message.text), renderer.tableTSV(at: 0) == nil,
                  document.textStorage?.containsChatTarget == false,
                  renderer.originalMessage(at: 0) == message.text else { throw fail }

            // A table can finish the reply or be followed by prose. Either
            // way the next turn must clear both bubble edges and the footer.
            let followUp = HistoryMessage(role: "user", text: "请帮我打包", at: 1, md: nil)
            for suffix in ["", "\n\n云端记录仍然会保留。"] {
                let reply = HistoryMessage(role: "assistant", text: message.text + suffix, at: 1,
                    md: HistoryMessage.Markdown(text: flat + suffix, runs: [], tables: [ranges]))
                renderer.display(scroll, agent: "Codex", rows: [step, reply, followUp], jump: 2)
                let start = (document.string as NSString).range(of: followUp.text).location
                guard start != NSNotFound, start > 1,
                      let tail = document.textStorage?.attribute(.paragraphStyle, at: start - 1,
                                                                 effectiveRange: nil) as? NSParagraphStyle,
                      tail.textBlocks.isEmpty, tail.paragraphSpacing >= 33,
                      let manager = document.layoutManager, let container = document.textContainer else { throw fail }
                manager.ensureLayout(for: container)
                let prior = manager.glyphRange(forCharacterRange: NSRange(location: 0, length: start - 1),
                                               actualCharacterRange: nil)
                let next = manager.glyphRange(forCharacterRange: NSRange(location: start, length: followUp.text.utf16.count),
                                              actualCharacterRange: nil)
                let gap = manager.boundingRect(forGlyphRange: next, in: container).minY
                        - manager.boundingRect(forGlyphRange: prior, in: container).maxY
                guard gap >= 30 else { throw HubClient.Failure(message: "表格回复与下一条气泡间距异常，正文间距 \(gap) pt。") }
            }
        }
    }

    private func transcript(in view: NSView) -> NSTextView? {
        if let text = view as? NSTextView, text.delegate is ConversationText.Coordinator { return text }
        for child in view.subviews {
            if let document = transcript(in: child) { return document }
        }
        return nil
    }

    private func checkChatHover(_ document: NSTextView, in host: NSView) throws {
        let fail = HubClient.Failure(message: "消息悬停时间或工作用时异常。")
        let content = document.string as NSString
        let answer = content.range(of: "水面共新增")
        guard answer.location != NSNotFound, let window = document.window,
              let renderer = document.delegate as? ConversationText.Coordinator,
              let manager = document.layoutManager, let box = document.textContainer else { throw fail }
        manager.ensureLayout(for: box)
        let glyph = manager.glyphIndexForCharacter(at: answer.location)
        let rect = manager.boundingRect(forGlyphRange: NSRange(location: glyph, length: 1), in: box)
        let point = NSPoint(x: document.textContainerOrigin.x + rect.midX, y: document.textContainerOrigin.y + rect.midY)
        func event(at location: NSPoint) -> NSEvent? {
            NSEvent.mouseEvent(with: .mouseMoved, location: document.convert(location, to: nil),
                               modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber, context: nil,
                               eventNumber: 0, clickCount: 0, pressure: 0)
        }
        guard let move = event(at: point), let idle = event(at: NSPoint(x: 1, y: 1)) else { throw fail }
        document.mouseMoved(with: move)
        defer { document.mouseMoved(with: idle) }
        let menu = renderer.textView(document, menu: NSMenu(), for: move, at: answer.location)
        let prompt = renderer.textView(document, menu: NSMenu(), for: move, at: 0)
        guard menu?.items.first?.title.hasPrefix("发送时间 ") == true,
              prompt?.items.first?.title.hasPrefix("发送时间 ") == true,
              menu?.items.first?.title != prompt?.items.first?.title,
              !document.string.contains("发送时间"), document.string.contains("用时 1分钟 29秒") else { throw fail }
        try ScreenChecks.snapshotView(host, name: "33-chat-hover")
    }

    private func checkActivityScroll(_ document: NSTextView, row: Session) throws {
        let fail = HubClient.Failure(message: "会话进度未随最新一轮滚动或重复进入正文。")
        guard let scroll = document.enclosingScrollView, let manager = document.layoutManager,
              let box = document.textContainer, let rows = row.history, let search = row.liveActivity,
              let renderer = document.delegate as? ConversationText.Coordinator else { throw fail }
        func lines() -> [ConversationActivity] { document.subviews.compactMap { $0 as? ConversationActivity } }
        func settle() { RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.05)) }
        settle()
        guard let line = lines().first, lines().count == 1, line.title == search, !document.string.contains(search),
              line.frame.minY > document.textContainerOrigin.y + manager.usedRect(for: box).maxY,
              line.frame.maxY <= document.bounds.maxY else { throw fail }
        document.setSelectedRange(NSRange(location: 0, length: 2))
        renderer.display(scroll, agent: row.agent, rows: rows, jump: hub.replyScroll, activity: "正在思考")
        guard line.title == "正在思考", lines().count == 1, document.selectedRange() == NSRange(location: 0, length: 2),
              renderer.originalMessage(at: rows.count) == nil else { throw fail }

        // The same view follows a receipt and its latest event, then stays put
        // when the reader scrolls up. Source mode and completion remove it.
        let long = Array(repeating: rows, count: 14).flatMap { $0 }
        renderer.display(scroll, agent: row.agent, rows: long, jump: 41, activity: "正在思考")
        renderer.display(scroll, agent: row.agent, rows: long, jump: 41, activity: search)
        settle()
        let clip = scroll.contentView
        guard clip.bounds.minY > 0, clip.bounds.intersects(line.frame), line.title == search else { throw fail }
        clip.scroll(to: .zero)
        scroll.reflectScrolledClipView(clip)
        renderer.display(scroll, agent: row.agent, rows: long, jump: 41, activity: "正在查阅文件")
        settle()
        guard clip.bounds.minY < 1, !clip.bounds.intersects(line.frame), line.title == "正在查阅文件" else { throw fail }
        renderer.display(scroll, agent: row.agent, rows: rows, jump: 42, activity: search, source: true)
        guard lines().isEmpty, !document.string.contains(search) else { throw fail }
        renderer.display(scroll, agent: row.agent, rows: rows, jump: 42, activity: rows.last?.text)
        guard lines().isEmpty else { throw fail }
        renderer.display(scroll, agent: row.agent, rows: rows, jump: 42, activity: search)
        renderer.display(scroll, agent: row.agent, rows: rows, jump: 42, duration: "12秒")
        guard lines().isEmpty, document.string.contains("用时 12秒") else { throw fail }
        print("AgentHub macOS live activity, transcript scrolling and message metadata passed")
    }

    /// Verify Pure Black OLED single theme, zero window shadow, active thread and draft continuity.
    private func checkThemes(_ key: RequestKey, in panel: FloatingPanel) throws {
        try ThemePictures.smokeCheck()
        let fail = HubClient.Failure(message: "纯黑 OLED 主题、无阴影壳体或会话草稿校验异常。")
        guard hub.snapshot.demo, hub.page == .detail(key),
              HubTheme.allCases == [.oled, .nativeDark], !panel.hasShadow else { throw fail }
        let previous = hub.snapshot
        let priorSize = NSSize(width: hub.panelWidth, height: hub.cardHeight)
        let priorDraft = hub.drafts[key]
        let priorTheme = hub.theme
        defer {
            hub.review = nil
            hub.chooseTheme(priorTheme, persist: false)
            hub.panelWidth = priorSize.width
            hub.cardHeight = priorSize.height
            hub.receive(previous, alert: false)
            hub.drafts[key] = priorDraft
            panel.appearance = nil
        }

        var summary = "水面共新增 1.9 km²，主要集中在北侧河口。\n\n各区域变化\n"
        let data = [["区域", "新增面积", "状态"], ["西岸", "0.7 km²", "已核实"],
                    ["北侧河口", "1.2 km²", "待复核"]]
        var cells = [[[Int]]]()
        for row in data {
            var offsets = [[Int]]()
            for value in row {
                if !offsets.isEmpty { summary += " │ " }
                let start = summary.utf16.count
                summary += value
                offsets.append([start, summary.utf16.count])
            }
            cells.append(offsets)
            summary += "\n"
        }
        let source = summary + "\n[湖区变化.md](\(ChatLinkChecks.file)) · [数据来源](\(ChatLinkChecks.web))"
        summary += "\n湖区变化.md · 数据来源"
        let fileLabel = (summary as NSString).range(of: "湖区变化.md")
        let webLabel = (summary as NSString).range(of: "数据来源")
        let styles = [["start": (summary as NSString).range(of: "1.9 km²").location, "len": 7, "style": 1],
                      ["start": (summary as NSString).range(of: "各区域变化").location, "len": 5, "style": 16],
                      ["start": fileLabel.location, "len": fileLabel.length, "style": 32],
                      ["start": webLabel.location, "len": webLabel.length, "style": 32]]
        let links: [[String: Any]] = [
            ["start": fileLabel.location, "len": fileLabel.length, "kind": "file", "target": ChatLinkChecks.file],
            ["start": webLabel.location, "len": webLabel.length, "kind": "web", "target": ChatLinkChecks.web]
        ]
        let md: [String: Any] = ["text": summary, "runs": styles, "tables": [cells], "links": links]
        let prompt: [String: Any] = ["role": "user", "at": Date().timeIntervalSince1970 - 89, "text": "对比两期影像，哪些区域变化最大？"]
        let step: [String: Any] = ["role": "assistant", "at": 0, "text": "我先对齐两期影像，再按区域统计新增水面。"]
        let history: [String: Any] = ["role": "assistant", "at": Date().timeIntervalSince1970, "text": source, "md": md,
                                      "workSummary": "执行了 2 条命令，搜索了 3 次网页"]
        let fields: [String: Any] = [
            "id": key.id, "request": key.request, "agent": "Codex", "project": "湖区变化监测",
            "title": "两期影像的水面变化", "status": "done", "cwd": "", "summary": "",
            "detail": "", "options": [], "history": [prompt, step, history], "turnDurationSec": 89,
            "canText": true, "canReply": true,
            "readonly": false, "step": 0, "total": 0, "quota": 84, "tokens": 0, "updated": 0
        ]
        let row = try JSONDecoder().decode(Session.self, from: JSONSerialization.data(withJSONObject: fields))
        hub.receive(Snapshot(sessions: [row], notice: "", revision: previous.revision, demo: true, watching: false),
                    alert: false)
        let draft = "把变化最明显的区域标在地图上。"
        hub.drafts[key] = draft
        hub.chooseTheme(.oled, persist: false)
        let suite = "AgentHub.chat.test." + UUID().uuidString
        guard let storage = UserDefaults(suiteName: suite) else { throw fail }
        defer { storage.removePersistentDomain(forName: suite) }
        for (show, pet, name) in [(true, false, "02-detail"), (true, true, "22-chat-pet"),
                                  (false, false, "23-chat-hidden")] {
            storage.set(show, forKey: "chatAvatars")
            storage.set(pet, forKey: "chatPetAvatar")
            try ScreenChecks.card(hub, in: panel, name: name, storage: storage)
            guard hub.page == .detail(key), hub.drafts[key] == draft else { throw fail }
            if name == "02-detail", FeedbackChecks.useSnapshot, let host = panel.contentView {
                guard let document = transcript(in: host) else { throw fail }
                try checkChatHover(document, in: host)
                guard let renderer = document.delegate as? ConversationText.Coordinator,
                      ChatLinkChecks.target(in: document, label: "湖区变化.md") == ChatLinkChecks.file,
                      ChatLinkChecks.target(in: document, label: "数据来源") == ChatLinkChecks.web,
                      document.string.contains("用时 1分钟 29秒"),
                      renderer.textView(document, clickedOnLink: "fold-1", at: 0),
                      ChatLinkChecks.target(in: document, label: "数据来源") == ChatLinkChecks.web,
                      document.string.contains("执行了 2 条命令") else {
                    throw HubClient.Failure(message: "详情页工作过程无法展开。")
                }
                try ScreenChecks.snapshotView(host, name: "29-work-details")
            }
        }
        storage.set(true, forKey: "chatAvatars")
        try ScreenChecks.joinedDetail(hub, in: panel, storage: storage)
        hub.drafts[key] = ""
        try ScreenChecks.card(hub, in: panel, name: "26-chat-empty", storage: storage)
        var activeFields = fields
        activeFields["status"] = "running"
        activeFields["history"] = [prompt, step]
        activeFields["liveActivity"] = "正在搜索网页 · 湖区水面变化 遥感监测 数据来源"
        activeFields.removeValue(forKey: "turnDurationSec")
        let activeRow = try JSONDecoder().decode(Session.self, from: JSONSerialization.data(withJSONObject: activeFields))
        let historySnapshot = hub.snapshot
        hub.receive(Snapshot(sessions: [activeRow], notice: "", revision: previous.revision, demo: true, watching: false),
                    alert: false)
        guard hub.foregroundVisualState == .running, hub.drafts[key]?.isEmpty != false,
              activeRow.turnDuration == nil, activeRow.liveActivity?.hasPrefix("正在搜索网页") == true else { throw fail }
        try ScreenChecks.card(hub, in: panel, name: "27-chat-active", storage: storage)
        if FeedbackChecks.useSnapshot, let host = panel.contentView {
            guard let document = transcript(in: host) else { throw fail }
            try checkActivityScroll(document, row: activeRow)
        }
        hub.receive(historySnapshot, alert: false)
        hub.drafts[key] = draft
        hub.chooseTheme(.nativeDark, persist: false)
        guard hub.theme == .nativeDark, hub.expanded, hub.page == .detail(key),
              hub.drafts[key] == draft else { throw fail }
        hub.chooseTheme(.oled, persist: false)
        var external = fields
        let directory = "/Users/demo/Projects/Lake"
        external["agent"] = "Antigravity"
        external["cwd"] = directory
        external["agyOrigin"] = "app"
        external["relay"] = "agyUnsupported"
        external["readonly"] = true
        external["canReply"] = false
        external["canText"] = false
        let original = try JSONDecoder().decode(Session.self, from: JSONSerialization.data(withJSONObject: external))
        hub.receive(Snapshot(sessions: [original], notice: "", revision: previous.revision, demo: true, watching: false),
                    alert: false)
        hub.review = (key, AgyDraft(directory: directory, text: "对话摘录\n\n" + summary + "\n\n新任务\n\n" + draft, withContext: true))
        guard original.externalAgy, hub.reviewKey == key else { throw fail }
        try ScreenChecks.card(hub, in: panel, name: "05-agy-review")
        print("AgentHub macOS dark surfaces, independent review and draft continuity passed")
    }

    /// Verify Pure Black OLED disables system frosted glass blur and window shadows.
    private func checkGlass() throws {
        let fail = HubClient.Failure(message: "Pure Black OLED 零阴影与零毛玻璃校验异常。")
        let window = FloatingPanel(name: "AgentHub OLED Check")
        defer { window.close() }
        guard !window.hasShadow, hub_material_radius(CALayer(), 10) < 0,
              AgentVisualState.thinking.palette.hex == 0x0A84FF,
              AgentVisualState.running.palette.hex == 0x0A84FF,
              AgentVisualState.pending.palette.hex == 0xF59E0B,
              AgentVisualState.highRisk.palette.hex == 0xFF453A,
              AgentVisualState.question.palette.hex == 0x22D3EE,
              AgentVisualState.unread.palette.hex == 0xBF5AF2,
              AgentVisualState.done.palette.hex == 0x30D158,
              AgentVisualState.error.palette.hex == 0xFF453A,
              AgentVisualState.idle.palette.sd.isEmpty else { throw fail }
        print("AgentHub macOS Pure Flat zero-shadow, no-blur and STATE_PALETTE checks passed")
    }

    /// Uses only the in-memory demo. No hooks, model network, user logs or server.
    private func smokeTest() throws {
        let fail = HubClient.Failure(message: "演示会话、悬浮面板或回执异常。")
        try AppArtwork.check()
        installMenu()
        defer { if let item = statusItem { NSStatusBar.system.removeStatusItem(item) } }
        for visible in [false, true, false] {
            hub.setDockVisible(visible, persist: false)
            let policy: NSApplication.ActivationPolicy = visible ? .regular : .accessory
            let deadline = Date(timeIntervalSinceNow: 1)
            while NSApp.activationPolicy() != policy && Date() < deadline {
                RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.01))
            }
            guard hub.showInDock == visible,
                  NSApp.activationPolicy() == policy,
                  !visible || NSApp.applicationIconImage?.isValid == true,
                  let button = statusItem?.button, let image = button.image,
                  image.isValid, !image.isTemplate, image.size.width == 18 else {
                throw HubClient.Failure(message: "切换 Dock 后应用或菜单栏图标不可用。")
            }
        }
        print("AgentHub macOS Dock switching and menu bar icon passed")
        try HubClient.call("demo", ["enabled": true])
        hub.refresh(alert: false)
        updateStatus()
        guard statusItem?.button?.image != nil, statusItem?.button?.title.isEmpty == false,
              statusItem?.button?.imagePosition == .imageLeft else { throw fail }
        try checkDesktopStates()
        guard hub.snapshot.demo, hub.snapshot.pending >= 2,
              let question = hub.snapshot.sessions.first(where: { $0.status == "question" && $0.canText }),
              let approval = hub.snapshot.sessions.first(where: { $0.status == "approval" }),
              !approval.detail.isEmpty, hub.snapshot.providers?.map(\.agent) == AgentInfo.names,
              hub.snapshot.stripAgents.contains(where: { $0.primary != nil }),
              hub.strip.notchWidths.allSatisfy({ $0 >= 30 }),
              hub.icon.isValid, !hub.icon.representations.isEmpty else { throw fail }
        hub.prompts["Codex"] = "留给 Codex 的草稿"
        hub.selectedAgent = "Claude Code"
        guard hub.prompt.isEmpty, !hub.canLaunch else { throw fail }
        hub.selectedAgent = "Codex"
        guard hub.prompt == "留给 Codex 的草稿" else { throw fail }
        hub.prompts.removeAll()
        let panel = FloatingPanel(name: "AgentHub Smoke")
        defer { panel.close() }
        try checkPet(panel: panel)
        try FeedbackChecks.run()
        try checkGlass()
        try DockChecks.run(hub, panel: panel)
        try IslandChecks.run(hub.snapshot)
        let (sampleHub, event) = try NoticeChecks.run()
        let preview = HUDHost(rootView: NoticeView(hub: sampleHub, event: event))
        preview.sizingOptions = []
        panel.contentView = preview
        panel.setContentSize(NSSize(width: 365, height: 108))
        preview.layoutSubtreeIfNeeded()
        guard preview.bounds.width > 0, preview.bounds.height > 0,
              preview.acceptsFirstMouse(for: nil) else { throw fail }
        for scale: CGFloat in [1, 2] {
            let rect = aligned(NSRect(x: -21.45, y: 14.7, width: 365, height: 108), scale: scale)
            guard (rect.minX * scale).rounded() == rect.minX * scale,
                  (rect.minY * scale).rounded() == rect.minY * scale,
                  rect.width == 365, rect.height == 108 else { throw fail }
        }
        print("AgentHub macOS compact notice layout and backing grid passed")
        let quotaProbe = try checkUsage()
        let quotaView = NSHostingView(rootView: HUD(hub: quotaProbe))
        quotaView.sizingOptions = []
        panel.contentView = quotaView
        panel.setContentSize(NSSize(width: quotaProbe.panelWidth, height: quotaProbe.cardHeight))
        quotaView.layoutSubtreeIfNeeded()
        guard quotaView.bounds.width > 0 else { throw fail }
        hub.hover(true)
        hub.hoverSlot(.session(question.key), inside: true)
        hub.settleHover()
        guard hub.expanded, !hub.pinned, question.interactive, hub.page == .interaction(question.key) else { throw fail }
        let hoverHost = NSHostingView(rootView: HUD(hub: hub))
        hoverHost.sizingOptions = []
        panel.contentView = hoverHost
        panel.setContentSize(hub.preferredPanelSize)
        hoverHost.layoutSubtreeIfNeeded()
        guard hoverHost.bounds.width > 0 else { throw fail }
        hub.hover(false)
        hub.finishHoverExit()
        guard !hub.expanded else { throw fail }
        // Open and close the in-memory transcript through the same Rust bridge
        // as a real conversation. No live CLI, clipboard or user folder is used.
        guard let agy = hub.snapshot.sessions.first(where: { $0.agent == "Antigravity" }) else { throw fail }
        hub.open(.detail(agy.key))
        for _ in 0..<150 {
            hub.refresh(alert: false)
            if hub.snapshot.find(agy.key)?.historyLoading == false { break }
            Thread.sleep(forTimeInterval: 0.01)
        }
        guard let loaded = hub.snapshot.find(agy.key), let rows = loaded.history,
              rows.count == 6, rows.first?.role == "user", rows.last?.role == "assistant",
              loaded.historyLimit == 32, loaded.readonly, !loaded.editable else { throw fail }
        let conversation = NSHostingView(rootView: HUD(hub: hub))
        conversation.sizingOptions = []
        panel.contentView = conversation
        panel.setContentSize(NSSize(width: hub.panelWidth, height: hub.cardHeight))
        conversation.layoutSubtreeIfNeeded()
        let scroll = NSTextView.scrollableTextView()
        scroll.frame = NSRect(x: 0, y: 0, width: 420, height: 160)
        guard let document = scroll.documentView as? NSTextView else { throw fail }
        document.isRichText = true
        let renderer = ConversationText.Coordinator()
        renderer.display(scroll, agent: agy.agent, rows: rows, jump: 0)
        let homepage = "https://github.com/FF926/AgentHub"
        guard let md = rows[5].md, !md.text.isEmpty, md.text != rows[5].text,
              md.links?.contains(where: { $0.kind == "web" && $0.target == homepage }) == true,
              ChatLinkChecks.target(in: document, label: "项目主页") == homepage,
              ChatLinkChecks.target(in: document, label: "附表.md") == nil,
              let heading = md.runs.first(where: { $0.style & 16 != 0 }),
              document.string.contains(rows[0].text), document.string.contains(md.text) else { throw fail }
        let range = (document.string as NSString).range(of: md.text)
        guard range.location != NSNotFound, heading.start >= 0, heading.start < range.length,
              let font = document.textStorage?.attribute(.font, at: range.location + heading.start,
                                                        effectiveRange: nil) as? NSFont,
              font.pointSize > 14 else { throw fail }
        renderer.display(scroll, agent: agy.agent, rows: rows, jump: 0, source: true)
        guard document.string.contains(rows[5].text), document.textStorage?.containsChatTarget == false
        else { throw fail }
        renderer.display(scroll, agent: agy.agent, rows: rows, jump: 0)
        guard document.string.contains(md.text),
              ChatLinkChecks.target(in: document, label: "项目主页") == homepage else { throw fail }
        // Verify that a literal separator, emoji and a long field survive
        // TextKit layout and switching between rendered and source text.
        try checkTableRendering(scroll, renderer, document)
        try checkThemes(agy.key, in: panel)
        try ScreenChecks.run(hub.snapshot, question: question, approval: approval, in: panel,
                             notice: sampleHub, event: event)
        print("AgentHub macOS Markdown formatting and source round trip passed")
        hub.collapse()
        let cleared = try HubClient.snapshot()
        guard cleared.find(agy.key)?.history == nil else { throw fail }
        print("AgentHub macOS history open, render and close passed")
        for page in [Page.list, .detail(question.key), .detail(approval.key), .usage, .settings, .start] {
            hub.open(page)
            let host = NSHostingView(rootView: HUD(hub: hub))
            host.sizingOptions = []
            panel.contentView = host
            panel.setContentSize(NSSize(width: hub.panelWidth, height: hub.cardHeight))
            host.layoutSubtreeIfNeeded()
            guard host.bounds.width > 0 && host.bounds.height > 0 else { throw fail }
        }
        try checkInteractions(panel: panel, question: question, approval: approval)
        hub.open(.detail(approval.key))
        hub.submit(approval.key, allow: true)
        guard (try HubClient.snapshot()).pending == 2 else { throw fail }
        hub.open(.interaction(question.key))
        hub.selectInteraction(question.key, choice: question.options.count)
        hub.drafts[question.key] = "仅供本地验证"
        guard hub.interactionKey(code: 36, number: nil, editing: false, repeated: false),
              hub.snapshot.find(question.key) == nil, hub.snapshot.find(approval.key) != nil,
              !hub.expanded, hub.page == .list else { throw fail }
        hub.open(.interaction(approval.key))
        hub.submit(approval.key, allow: false)
        guard hub.snapshot.pending == 0 && hub.message.isEmpty && !hub.expanded,
              hub.snapshot.sessions.contains(where: { $0.id == approval.id && $0.summary.contains("拒绝") }) else { throw fail }
        try HubClient.call("demo", ["enabled": false])
        try HubClient.call("demo", ["enabled": true])
        hub.refresh(alert: false)
        guard let another = hub.snapshot.requests.first(where: { $0.status == "question" }) else { throw fail }
        hub.open(.interaction(another.key))
        hub.collapse()
        guard (try HubClient.snapshot()).find(another.key) != nil else { throw fail }
        hub.open(.interaction(another.key))
        hub.skip(another.key)
        guard hub.snapshot.find(another.key) == nil, hub.snapshot.pending == 1,
              let native = hub.snapshot.requests.first, !hub.expanded, hub.page == .list,
              hub.snapshot.sessions.contains(where: { $0.id == another.id && $0.summary.contains("跳过") }) else { throw fail }
        hub.open(.interaction(native.key))
        hub.returnNative(native.key)
        guard hub.snapshot.pending == 0, !hub.expanded,
              hub.snapshot.sessions.contains(where: { $0.id == native.id && $0.summary.contains("交回") }) else { throw fail }
        try HubClient.call("demo", ["enabled": false])
        try HubClient.call("demo", ["enabled": true])
        hub.refresh(alert: false)
        guard let allowed = hub.snapshot.requests.first(where: { $0.status == "approval" }) else { throw fail }
        hub.open(.interaction(allowed.key))
        hub.submit(allowed.key, allow: true)
        guard hub.snapshot.pending == 1, !hub.expanded,
              hub.snapshot.sessions.contains(where: { $0.id == allowed.id && $0.summary.contains("允许") }) else { throw fail }
        print("AgentHub macOS original request answer, allow, decline, collapse, skip and return passed")
        try HubClient.call("demo", ["enabled": false])
    }
}

extendSearchPath()
MainActor.assumeIsolated {
    let app = NSApplication.shared
    let delegate = AppDelegate()
    app.setActivationPolicy(.accessory)
    app.delegate = delegate
    withExtendedLifetime(delegate) { app.run() }
}
