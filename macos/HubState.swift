import AppKit
import SwiftUI

enum Placement: String, CaseIterable {
    case top = "顶部", floating = "自由", left = "左侧", right = "右侧"
    var vertical: Bool { self == .left || self == .right }
}

enum Page: Equatable {
    case list, settings, usage, start, detail(RequestKey)
    var title: String {
        switch self {
        case .list: return "会话"
        case .settings: return "悬浮窗设置"
        case .usage: return "用量概览"
        case .start: return "新建会话"
        case .detail: return "会话详情"
        }
    }
}

@MainActor final class HubState: ObservableObject {
    @Published private(set) var snapshot = Snapshot.empty
    @Published private(set) var page = Page.list
    @Published private(set) var placement = Placement(rawValue: UserDefaults.standard.string(forKey: "placement") ?? "") ?? .top
    @Published private(set) var expanded = false
    @Published private(set) var pinned = false
    @Published var filter = 0
    @Published var message = ""
    @Published var pet = UserDefaults.standard.bool(forKey: "pet") {
        didSet { UserDefaults.standard.set(pet, forKey: "pet"); layout() }
    }
    @Published var muted = UserDefaults.standard.bool(forKey: "muted") {
        didSet { UserDefaults.standard.set(muted, forKey: "muted") }
    }
    @Published var folder = ""
    @Published var prompts: [String: String] = [:]
    @Published var selectedAgent = "Codex"
    @Published var usageAnchor: String?
    var prompt: String { prompts[selectedAgent] ?? "" }
    var selectedProvider: AgentInfo? { snapshot.agents.first { $0.agent == selectedAgent } }
    var canLaunch: Bool {
        !snapshot.demo && selectedProvider?.canStart == true &&
        !folder.isEmpty && !prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }
    @Published var cameraGap: CGFloat = 0
    @Published var cardHeight: CGFloat = 480
    @Published var panelWidth: CGFloat = 564
    @Published var drafts: [RequestKey: String] = [:]
    @Published var choices: [RequestKey: Int] = [:]
    var layout: () -> Void = {}
    var moveHUD: (Bool) -> Void = { _ in }
    var activateEditor: () -> Void = {}
    var hooksReady = false
    let icon = Bundle.main.url(forResource: "otter", withExtension: "png")
        .flatMap { NSImage(contentsOf: $0) } ?? NSImage(size: NSSize(width: 28, height: 28))
    private var hoverWork: DispatchWorkItem?
    private var dismissWork: DispatchWorkItem?
    private var hovering = false
    private var loaded = false

    func refresh(alert: Bool = true) {
        do {
            let next = try HubClient.snapshot()
            if loaded && next.revision == snapshot.revision &&
                next.demo == snapshot.demo && next.watching == snapshot.watching &&
                next.refreshing == snapshot.refreshing &&
                next.notice == snapshot.notice { return }
            let prior = snapshot
            let newAlert = alert && loaded && !muted && next.sessions.contains { item in
                item.deservesAlert(previous: prior.sessions.first { $0.id == item.id })
            }
            loaded = true
            snapshot = next
            // Preserve the open card and any matching draft. A new notification must not
            // take the keyboard or turn a draft into input for another request.
            if newAlert && !expanded {
                page = .list
                filter = 0
                expanded = true
                pinned = false
                scheduleCollapse(after: 8)
            }
            layout()
        } catch {
            message = error.localizedDescription
        }
    }

    @discardableResult
    func perform(_ op: String, _ fields: [String: Any] = [:]) -> Bool {
        do {
            try HubClient.call(op, fields)
            message = ""
            refresh(alert: false)
            return true
        } catch {
            message = error.localizedDescription
            refresh(alert: false)
            return false
        }
    }

    func open(_ target: Page) {
        hoverWork?.cancel()
        dismissWork?.cancel()
        if target != .usage { usageAnchor = nil }
        page = target
        pinned = true
        expanded = true
        message = ""
        layout()
    }

    func collapse() {
        hoverWork?.cancel()
        dismissWork?.cancel()
        pinned = false
        expanded = false
        layout()
    }

    func toggle() {
        if expanded && pinned { collapse() } else { open(page) }
    }

    func focusPending() {
        if expanded && page != .list {
            // A locked prompt stays bound even if the user clicks another alert.
            open(page)
            return
        }
        filter = snapshot.pending > 0 ? 1 : 0
        open(.list)
    }

    func setPlacement(_ value: Placement) {
        placement = value
        UserDefaults.standard.set(value.rawValue, forKey: "placement")
        layout()
    }

    func pin() {
        pinned.toggle()
        if pinned { dismissWork?.cancel() } else { scheduleCollapse(after: 0.38) }
    }

    func hover(_ inside: Bool) {
        hovering = inside
        hoverWork?.cancel()
        if inside {
            dismissWork?.cancel()
            if !expanded {
                let work = DispatchWorkItem { [weak self] in
                    guard let self, self.hovering else { return }
                    self.expanded = true
                    self.layout()
                }
                hoverWork = work
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.25, execute: work)
            }
        } else { scheduleCollapse(after: 0.38) }
    }

    private func scheduleCollapse(after seconds: Double) {
        dismissWork?.cancel()
        guard expanded, !pinned else { return }
        let work = DispatchWorkItem { [weak self] in
            guard let self, !self.hovering, !self.pinned, self.expanded else { return }
            if self.page == .start && !self.prompt.isEmpty { return }
            if case .detail(let key) = self.page, self.drafts[key]?.isEmpty == false ||
                self.choices[key] != nil || self.snapshot.find(key)?.status == "approval" { return }
            self.collapse()
        }
        dismissWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + seconds, execute: work)
    }

    func selectFolder() {
        NSApp.activate(ignoringOtherApps: true)
        let picker = NSOpenPanel()
        picker.title = "选择 \(selectedAgent) 工作目录"
        picker.canChooseFiles = false
        picker.canChooseDirectories = true
        picker.allowsMultipleSelection = false
        if picker.runModal() == .OK, let path = picker.url?.path { folder = path }
        activateEditor()
    }

    func launch() {
        guard canLaunch else { return }
        if let editor = NSApp.keyWindow?.firstResponder as? NSTextView, editor.hasMarkedText() { return }
        if perform("start", ["agent": selectedAgent, "cwd": folder, "text": prompt]) {
            prompts.removeValue(forKey: selectedAgent)
            filter = 0
            open(.list)
        }
    }

    func demonstration(_ enable: Bool) {
        if perform("demo", ["enabled": enable]) {
            drafts.removeAll()
            choices.removeAll()
            filter = 0
            open(.list)
            // An app launched with --demo has not run initial discovery yet.
            if !enable { _ = perform("init") }
        }
    }

    func answer(for row: Session) -> String? {
        if row.readonly { return nil }
        if row.status == "question", let index = choices[row.key], row.options.indices.contains(index) {
            return row.options[index]
        }
        guard row.editable, let text = drafts[row.key],
              !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
        return text
    }

    func submit(_ key: RequestKey, allow: Bool? = nil, confirmedText: String? = nil) {
        if let editor = NSApp.keyWindow?.firstResponder as? NSTextView, editor.hasMarkedText() { return }
        guard let item = snapshot.find(key), !item.readonly, !key.request.isEmpty, item.relay != "queued" else {
            message = "请求已失效，请返回会话列表重新核对。"
            return
        }
        var fields: [String: Any] = ["id": key.id, "request": key.request]
        let op: String
        if let allow {
            guard item.status == "approval", !item.detail.isEmpty else { return }
            op = "approve"
            fields["allow"] = allow
        } else {
            guard let answer = answer(for: item) else { return }
            if item.needsConfirmation && confirmedText != answer {
                message = "请核对本机会话和待发送内容后确认。"
                return
            }
            op = "send"
            fields["text"] = answer
        }
        if perform(op, fields) {
            drafts.removeValue(forKey: key)
            choices.removeValue(forKey: key)
            filter = 0
            open(.list)
        }
    }

    func cancelQueue(_ key: RequestKey) {
        guard let row = snapshot.find(key), row.relay == "queued", !key.request.isEmpty else {
            message = "排队状态已更新，请返回列表核对。"
            return
        }
        if perform("cancelQueue", ["id": key.id, "request": key.request]) {
            open(.list)
        }
    }

    func remove(_ item: Session) {
        if perform("dismiss", ["id": item.id, "request": item.request]) {
            drafts.removeValue(forKey: item.key)
            choices.removeValue(forKey: item.key)
            open(.list)
        }
    }
}
