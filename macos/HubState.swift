import AppKit
import SwiftUI

enum Placement: String, CaseIterable {
    case top = "顶部", floating = "自由", left = "左侧", right = "右侧", bottom = "底部"
    var vertical: Bool { self == .left || self == .right }
}

/// 350ms state debouncer filtering `Thinking ⇄ Running` flicker while passing urgent
/// states immediately and preserving the `Running/Thinking -> Done (1.2s) -> Idle` loop.
struct StateDebouncer {
    static let debounceWindow: TimeInterval = 0.350
    static let doneHoldWindow: TimeInterval = 1.200

    struct Slot {
        var displayed: AgentVisualState
        var pending: (state: AgentVisualState, since: TimeInterval)?
        var doneSince: TimeInterval?
        var phaseStart: TimeInterval
    }

    private var slots: [String: Slot] = [:]

    private static func isFlickerPair(_ a: AgentVisualState, _ b: AgentVisualState) -> Bool {
        (a == .thinking && b == .running) || (a == .running && b == .thinking)
    }

    @discardableResult
    mutating func observe(_ agent: String, raw: AgentVisualState, at now: TimeInterval) -> AgentVisualState {
        var entry = slots[agent] ?? Slot(displayed: raw, pending: nil,
                                         doneSince: raw == .done ? now : nil, phaseStart: now)
        if entry.displayed == .done, let since = entry.doneSince,
           (raw == .idle || raw == .done), now - since >= Self.doneHoldWindow {
            entry.displayed = .idle
            entry.doneSince = nil
            entry.pending = nil
            slots[agent] = entry
            return .idle
        }
        if raw == entry.displayed {
            entry.pending = nil
            slots[agent] = entry
            return entry.displayed
        }
        if (entry.displayed == .running || entry.displayed == .thinking) && (raw == .done || raw == .idle) {
            entry.displayed = .done
            entry.doneSince = now
            entry.pending = nil
            entry.phaseStart = now
            slots[agent] = entry
            return .done
        }
        if entry.displayed == .done && raw == .idle {
            if entry.doneSince == nil { entry.doneSince = now }
            slots[agent] = entry
            return .done
        }
        if Self.isFlickerPair(entry.displayed, raw) {
            if let p = entry.pending, p.state == raw {
                if now - p.since >= Self.debounceWindow {
                    entry.displayed = raw
                    entry.pending = nil
                    entry.phaseStart = now
                }
            } else {
                entry.pending = (raw, now)
            }
            slots[agent] = entry
            return entry.displayed
        }
        entry.displayed = raw
        entry.pending = nil
        entry.doneSince = raw == .done ? now : nil
        entry.phaseStart = now
        slots[agent] = entry
        return entry.displayed
    }

    mutating func tick(at now: TimeInterval) -> Bool {
        var changed = false
        for key in slots.keys {
            guard var slot = slots[key] else { continue }
            if let p = slot.pending, now - p.since >= Self.debounceWindow {
                slot.displayed = p.state
                slot.pending = nil
                slot.phaseStart = now
                changed = true
            }
            if slot.displayed == .done, let since = slot.doneSince, now - since >= Self.doneHoldWindow {
                slot.displayed = .idle
                slot.doneSince = nil
                changed = true
            }
            slots[key] = slot
        }
        return changed
    }

    func nextDeadline(at now: TimeInterval) -> TimeInterval? {
        var best: TimeInterval?
        for slot in slots.values {
            if let p = slot.pending {
                let rem = max(0.016, Self.debounceWindow - (now - p.since))
                best = best.map { min($0, rem) } ?? rem
            }
            if slot.displayed == .done, let since = slot.doneSince {
                let rem = max(0.016, Self.doneHoldWindow - (now - since))
                best = best.map { min($0, rem) } ?? rem
            }
        }
        return best
    }

    func state(of agent: String) -> AgentVisualState { slots[agent]?.displayed ?? .idle }
    func phaseStart(of agent: String) -> TimeInterval { slots[agent]?.phaseStart ?? 0 }
    func doneStart(of agent: String) -> TimeInterval { slots[agent]?.doneSince ?? 0 }
    var anyActive: Bool { slots.values.contains { $0.displayed.isActive } }
}

enum Page: Equatable {
    case list, settings, usage, start, detail(RequestKey), interaction(RequestKey)
    var title: String {
        switch self {
        case .list: return "会话"
        case .settings: return "悬浮窗设置"
        case .usage: return "用量概览"
        case .start: return "新建任务"
        case .detail: return "会话详情"
        case .interaction: return "待处理"
        }
    }
}

/// Until each slider is edited, follow its original shared preset exactly.
/// Fine values are local to the Mac and never sent to the index-only bridge.
enum HUDAdjustment: String {
    case enter, leave, dismiss
    case radius = "breath_size"

    static let storageKey = "hud.fineAdjustments.v1"
    var presets: [Int] {
        switch self {
        case .enter: return [70, 220, 450, 800]
        case .leave: return [150, 380, 800, 1500]
        case .dismiss: return [0, 3, 6, 10]
        case .radius: return [4, 8, 13]
        }
    }
    var limits: ClosedRange<Double> {
        let values = presets
        return Double(values[0])...Double(values[values.count - 1])
    }
    var step: Double { self == .enter || self == .leave ? 10 : 1 }
    func normalized(_ raw: Int) -> Int {
        let range = limits
        let clamped = min(range.upperBound, max(range.lowerBound, Double(raw)))
        return Int(((clamped - range.lowerBound) / step).rounded() * step + range.lowerBound)
    }
}

@MainActor final class HubState: ObservableObject {
    @Published private(set) var snapshot = Snapshot.empty
    @Published private(set) var theme: HubTheme = .saved()
    let rimController = RimFlowController()
    @Published private(set) var slotStates: [String: AgentVisualState] = [:]
    private var debouncer = StateDebouncer()
    private var debounceWork: DispatchWorkItem?

    func chooseTheme(_ choice: HubTheme, persist: Bool = true) {
        if persist { UserDefaults.standard.set(choice.rawValue, forKey: HubTheme.storageKey) }
        guard theme != choice else { return }
        theme = choice
        layout()
    }
    func stateFor(_ agent: String) -> AgentVisualState { slotStates[agent] ?? .idle }
    func phaseStartFor(_ agent: String) -> TimeInterval { debouncer.phaseStart(of: agent) }
    func phaseStartFor(_ row: Session) -> TimeInterval {
        let start = phaseStartFor(row.agent)
        guard row.showsActivity else { return start }
        // Equivalent to the individual negative CSS animation delays. Keep
        // each conversation's phase stable as slots move between wings.
        let tenths = row.id.utf8.reduce(0) { ($0 * 31 + Int($1)) % 26 }
        return start - Double(tenths) / 10
    }
    func doneStartFor(_ agent: String) -> TimeInterval { debouncer.doneStart(of: agent) }
    func visualState(for row: Session) -> AgentVisualState {
        if row.showsCompletion, unread.contains(row.key) { return .unread }
        return AgentVisualState.from(session: row)
    }
    var foregroundVisualState: AgentVisualState {
        if expanded {
            switch page {
            case .detail(let key), .interaction(let key):
                if let row = snapshot.find(key) { return visualState(for: row) }
            case .start: return .running
            case .usage: return .done
            case .list:
                return activityColor(for: listRows)
            case .settings: break
            }
        }
        return activityColor(for: snapshot.sorted)
    }

    // Match the Windows HUD. Pending decisions outrank unread messages
    // and active work. A historical result never replays a green pulse.
    private func activityColor(for rows: [Session]) -> AgentVisualState {
        let live = IslandActivity(snapshot)?.key
        return rows.reduce(AgentVisualState.idle) { current, row in
            guard row.maintenance != true else { return current }
            let next = visualState(for: row)
            if (next == .done || next == .error) && row.key != live { return current }
            return next.priority > current.priority ? next : current
        }
    }

    // Focus mode silences passive cues. A user-initiated resize keeps
    // its own visual feedback under the same policy as panel motion.
    var allowsPanelMotion: Bool { rimMotionAllowed && !panelAsleep }
    var allowsRim: Bool { allowsPanelMotion && !muted }

    private func replayRim(_ mode: RimFlowMode = .expand) {
        if mode == .collapse && allowsPanelMotion {
            rimController.trigger(.collapse)
            rimController.settleAfterCollapse(to: foregroundVisualState)
        } else {
            rimController.setState(foregroundVisualState, pulseFlow: false, animated: allowsPanelMotion)
            if allowsPanelMotion { rimController.trigger(mode) }
        }
    }

    // Content changes such as loading history can resize the open card
    // without navigating. Only a new size target, never a layout poll,
    // should start a pass. Keep a pass from a concurrent page transition.
    func resizeRim(_ mode: RimFlowMode, at now: TimeInterval) {
        guard expanded, allowsPanelMotion else { return }
        rimController.setState(foregroundVisualState, pulseFlow: false, animated: true)
        if rimController.mode != mode || !rimController.hasVisibleTravel(at: now) {
            rimController.trigger(mode, now: now)
        }
    }

    private func syncOpticalStates(pulseOnChange: Bool) {
        let now = ProcessInfo.processInfo.systemUptime
        var nextStates: [String: AgentVisualState] = [:]
        // A past completion stays in the list. Only a live transition should
        // start the short green completion animation on a meter.
        let visible = snapshot.sessions.filter { $0.maintenance != true && snapshot.visibleSession($0) }
        let names = Set(snapshot.stripAgents.map(\.agent) + visible.map(\.agent))
        for agent in names {
            let raw = visible.filter { $0.agent == agent }
                .map { visualState(for: $0) }
                .filter { $0 != .done }
                .max(by: { $0.priority < $1.priority }) ?? .idle
            nextStates[agent] = debouncer.observe(agent, raw: raw, at: now)
        }
        if slotStates != nextStates { slotStates = nextStates }
        debounceWork?.cancel()
        debounceWork = nil
        if let delay = debouncer.nextDeadline(at: now) {
            let work = DispatchWorkItem { [weak self] in
                guard let self else { return }
                if self.debouncer.tick(at: ProcessInfo.processInfo.systemUptime) {
                    self.syncOpticalStates(pulseOnChange: false)
                }
            }
            debounceWork = work
            DispatchQueue.main.asyncAfter(deadline: .now() + delay, execute: work)
        }
        if !expanded && allowsPanelMotion && rimController.mode == .collapse {
            rimController.settleAfterCollapse(to: foregroundVisualState)
        } else {
            rimController.setState(foregroundVisualState, pulseFlow: pulseOnChange && !muted, animated: allowsPanelMotion)
        }
    }
    @Published var settingsSection = 0
    func openConnectionSettings() {
        settingsSection = 4
        open(.settings)
    }
    func openPetSettings() {
        settingsSection = 3
        open(.settings)
    }

    @Published private(set) var page = Page.list {
        didSet {
            if let reviewKey, page != .detail(reviewKey) { review = nil }
        }
    }
    @Published private(set) var placement = Placement(rawValue: UserDefaults.standard.string(forKey: "placement") ?? "") ?? .top
    @Published private(set) var expanded = false {
        didSet {
            if expanded && pulse?.sustained == true { stopPulse() }
            if expanded != oldValue { replayRim(expanded ? .expand : .collapse) }
        }
    }
    @Published var rimMotionAllowed = false {
        didSet { if !rimMotionAllowed { rimController.stop() } }
    }
    @Published var panelAsleep = false {
        didSet { if panelAsleep { stopPulse(); rimController.stop() } }
    }
    @Published private(set) var pinned = false
    @Published var groupByStatus = UserDefaults.standard.bool(forKey: "groupByStatus") {
        didSet {
            UserDefaults.standard.set(groupByStatus, forKey: "groupByStatus")
            if expanded && page == .list { layout() }
        }
    }
    struct SessionSection: Identifiable {
        let id: String
        let rows: [Session]
    }
    func sections(for rows: [Session]) -> [SessionSection] {
        let titles = ["审批与提问", "未读回复", "活跃", "已完成与近期"]
        let groups = Dictionary(grouping: rows) { item -> String in
            guard groupByStatus else { return item.agent }
            if item.pending { return titles[0] }
            if item.showsCompletion && unread.contains(item.key) { return titles[1] }
            return titles[item.showsActivity ? 2 : 3]
        }
        // Stable agent order, including providers absent from the built-in catalog.
        let names = AgentInfo.names + groups.keys.filter { !AgentInfo.names.contains($0) }.sorted()
        return (groupByStatus ? titles : names).compactMap { title in
            groups[title].map { SessionSection(id: title, rows: $0) }
        }
    }
    private func listSelectionChanged() {
        guard expanded, page == .list else { return }
        rimController.setState(foregroundVisualState, pulseFlow: !muted, animated: allowsPanelMotion)
    }
    @Published var filter = 0 {
        didSet {
            guard expanded && page == .list else { return }
            listSelectionChanged()
            layout()
        }
    }
    @Published var scope: String? { didSet { if oldValue != scope { listSelectionChanged() } } }
    private var resultWork: DispatchWorkItem?
    var notifySystem: ((HubAlert, String) -> Void)?
    func option(_ key: String) -> Int {
        let fallback = ["notch","dots","breath_size","breath_when"].contains(key) ? 1 : 0
        return min(4, max(0, snapshot.pet?.display?[key] ?? fallback))
    }
    @Published private var fineValues = (UserDefaults.standard.dictionary(forKey: HUDAdjustment.storageKey) as? [String: Int]) ?? [:]
    func adjustment(_ field: HUDAdjustment) -> Int {
        if let value = fineValues[field.rawValue] { return field.normalized(value) }
        let presets = field.presets
        return presets[min(presets.count - 1, option(field.rawValue))]
    }
    func setAdjustments(_ changes: [HUDAdjustment: Int]) {
        var next = fineValues
        for (field, value) in changes { next[field.rawValue] = field.normalized(value) }
        guard next != fineValues else { return }
        if let delay = changes[.dismiss], delay != adjustment(.dismiss) { resultWork?.cancel() }
        UserDefaults.standard.set(next, forKey: HUDAdjustment.storageKey)
        fineValues = next
    }
    var enterDelay: Double { Double(adjustment(.enter)) / 1000 }
    var leaveDelay: Double { Double(adjustment(.leave)) / 1000 }
    @Published private(set) var searching = false
    @Published var sessionQuery = "" { didSet { if oldValue != sessionQuery { listSelectionChanged() } } }
    var scopedRows: [Session] {
        let words = sessionQuery.split(whereSeparator: { $0.isWhitespace }).map { String($0) }
        return snapshot.sorted.filter { item in
            guard scope == nil || item.agent == scope else { return false }
            if words.isEmpty { return true }
            let fields = [item.project, item.title ?? "", item.cwd, item.agent,
                          item.lastUser ?? "", item.lastAssistant ?? "", item.summary, item.nativeQuestion ?? ""]
            return words.allSatisfy { word in
                fields.contains { $0.localizedCaseInsensitiveContains(word) }
            }
        }
    }
    func searchSessions(_ show: Bool) {
        guard page == .list, expanded else { return }
        searching = show
        if show {
            pinned = true
            dismissWork?.cancel()
            activateEditor()
        } else {
            sessionQuery = ""
            resignEditor()
        }
        layout()
    }
    func needsAttention(_ row: Session) -> Bool { row.pending || unread.contains(row.key) }
    var listRows: [Session] { scopedRows.filter { filter == 1 ? needsAttention($0) : filter == 2 ? $0.showsActivity : true } }
    func preferList(_ name: String?) {
        scope = name
        let rows = scopedRows
        filter = rows.contains(where: needsAttention) ? 1 : rows.contains(where: \.showsActivity) ? 2 : 0
    }
    func openList(_ name: String?) {
        preferList(name)
        open(.list)
        activateEditor()
    }
    func openMeter(_ name: String) {
        guard !panelAsleep, snapshot.hasMeter(name) else { return }
        // Keep all conversations reachable, including older completed ones.
        // Returning from a single conversation restores the same source.
        let rows = snapshot.sessions.filter { $0.agent == name && snapshot.visibleSession($0) }
        scope = rows.isEmpty ? nil : name
        filter = 0
        if !expanded, rows.count == 1, let only = rows.first {
            openSession(only)
        } else {
            open(.list)
            activateEditor()
        }
    }
    func countFor(_ name: String) -> (Int, Bool) {
        let items = snapshot.sessions.filter { $0.agent == name && snapshot.visibleSession($0) }
        let pending = items.filter { $0.pending }.count
        return (pending + items.filter { !$0.pending && unread.contains($0.key) }.count,pending > 0)
    }
    func cueFor(_ name: String) -> NoticePulse? {
        guard let pulse, let alert = snapshot.alerts?.first(where: { $0.seq == pulse.seq }),
              alert.resolve(snapshot)?.agent == name else { return nil }
        return pulse
    }
    private func scheduleResultClose(_ key: RequestKey) {
        resultWork?.cancel()
        let delay = adjustment(.dismiss)
        guard delay > 0, let original = snapshot.find(key) else { return }
        let work = DispatchWorkItem { [weak self] in
            guard let self, self.expanded, !self.hovering, self.pinned,
                  let current = self.focusedConversation, current.continuesTranscript(original),
                  original.knownTurn == nil || original.knownTurn == current.knownTurn,
                  current.status == "done", self.drafts[current.key]?.isEmpty != false,
                  self.choices[current.key] == nil else { return }
            self.collapse()
        }
        resultWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + .seconds(delay), execute: work)
    }
    @Published var message = ""
    @Published private(set) var configuringDesktop = false
    @Published private(set) var setupNotice = ""
    @Published private(set) var zcodeExport = ""
    @Published var pet = UserDefaults.standard.bool(forKey: "pet") {
        didSet { UserDefaults.standard.set(pet, forKey: "pet"); layout() }
    }
    @Published var muted: Bool {
        didSet {
            UserDefaults.standard.set(muted, forKey: "muted")
            if muted { compact = nil; stopPulse(); rimController.stop() }
            layout()
        }
    }
    init(muted: Bool = UserDefaults.standard.bool(forKey: "muted"), placement: Placement? = nil) {
        _muted = Published(wrappedValue: muted)
        if let placement { _placement = Published(wrappedValue: placement) }
    }

    // ScreenChecks supplies the full in-memory transcript. Calling open()
    // here would request history from the running client and replace it.
    convenience init(previewing key: RequestKey, in sample: Snapshot) {
        self.init(muted: true)
        receive(sample, alert: false)
        page = .detail(key)
        pinned = true
        expanded = true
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
    var reviewKey: RequestKey? { review?.key }
    @Published var review: (key: RequestKey, draft: AgyDraft)? {
        didSet {
            if oldValue?.key != reviewKey && expanded {
                replayRim()
                layout()
            }
        }
    }
    func account(for row: Session) -> AgentInfo {
        if let item = snapshot.providers?.first(where: { $0.agent == row.agent }) { return item }
        return AgentInfo(agent: row.agent, quota: (0...100).contains(row.quota) ? row.quota : nil)
    }
    @Published var topBand: TopBand?
    var preferredPanelSize: CGSize {
        switch page {
        case .interaction(let key):
            return CGSize(width: 690, height: snapshot.find(key)?.status == "question" ? 515 : 480)
        case .detail(let key) where reviewKey == key:
            return CGSize(width: 690, height: 565)
        default:
            return CGSize(width: 840, height: 565)
        }
    }
    @Published var cardHeight: CGFloat = 480
    @Published var panelWidth: CGFloat = 482
    var coverHeight: CGFloat { min(132, max(82, cardHeight * 0.23)) }
    var focusedConversation: Session? {
        guard expanded, case .detail(let key) = page else { return nil }
        return snapshot.find(key)
    }
    var strip: StripMetrics { StripMetrics(snapshot, unread: unread) }
    var stripWidth: CGFloat { StripMetrics.horizontalSize.width }
    var stripGlow: Bool { badge.count > 0 }
    @Published var drafts: [RequestKey: String] = [:]
    // Set only while a reply TextEditor has focus in the floating panel.
    var replyFocus: RequestKey?
    private struct VerifiedSend {
        let row: Session
        let text: String
        let expires = ProcessInfo.processInfo.systemUptime + 30
    }
    @Published private var pendingSend: VerifiedSend?
    func awaitingVerification(_ row: Session) -> Bool { pendingSend?.row.id == row.id }

    func replyReturn(_ text: String, repeated: Bool) -> Bool {
        guard let row = focusedConversation, replyFocus == row.panelIdentity,
              row.status != "approval", row.editable || row.checkingReply else { return false }
        if !repeated, drafts[row.key] == text, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            submit(row.key)
        }
        return true
    }

    // Only an explicit Return or send click can arm a send. Passive checks,
    // typing, navigation and receipt updates can never initiate another one.
    private func finishVerifiedSend() {
        guard let intent = pendingSend else { return }
        guard let row = focusedConversation, !panelAsleep, !snapshot.demo, snapshot.watching,
              ProcessInfo.processInfo.systemUptime < intent.expires,
              row.sameConversation(as: intent.row), row.id == intent.row.id,
              drafts[row.key] == intent.text, !row.pending else { pendingSend = nil; return }
        if row.verifying && row.follows(intent.row) { return }
        pendingSend = nil
        guard row.acceptsVerifiedReply(from: intent.row) else { return }
        submit(row.key)
    }
    @Published var choices: [RequestKey: Int] = [:]
    var layout: () -> Void = {}
    var moveHUD: (Bool) -> Void = { _ in }
    var choosePlacement: ((Placement) -> Void)?
    var activateEditor: () -> Void = {}
    var resignEditor: () -> Void = {}
    var hooksReady = false
    // Keep the status strip and empty state in sync with the chat avatar.
    // Finder and the menu extra retain the application icon.
    private var petIcon: (sheet: Int, palette: UInt64, image: NSImage)?
    var icon: NSImage {
        let sheet = CompanionSheet.revision
        let palette = snapshot.pet?.revision ?? 0
        if let petIcon, petIcon.sheet == sheet, petIcon.palette == palette { return petIcon.image }
        let image = PetArtwork.image(0, 0) ?? AppArtwork.otter
        petIcon = (sheet, palette, image)
        return image
    }
    @Published private(set) var showInDock = UserDefaults.standard.bool(forKey: "showInDock")

    /// Preserve menu-bar-only operation by default. Changing activation
    /// policy keeps the status item, conversations and floating panels alive.
    func setDockVisible(_ visible: Bool, persist: Bool = true) {
        let policy: NSApplication.ActivationPolicy = visible ? .regular : .accessory
        guard NSApp.activationPolicy() == policy || NSApp.setActivationPolicy(policy) else {
            showInDock = NSApp.activationPolicy() == .regular
            message = "当前无法更改 Dock 图标，请稍后重试。"
            return
        }
        NSApp.applicationIconImage = AppArtwork.application
        showInDock = visible
        if persist { UserDefaults.standard.set(visible, forKey: "showInDock") }
    }
    private var hoverWork: DispatchWorkItem?
    private var dismissWork: DispatchWorkItem?
    enum HoverSlot: Equatable {
        case session(RequestKey)
        case agent(String)
    }
    private var hoveredSlot: HoverSlot?
    private var hoverPreview = false
    private var hovering = false
    var listScrolling = false
    private var loaded = false
    private var lastAlert: UInt64 = 0
    var scheduleCompletion: (@escaping () -> Void) -> Void = { task in
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.10) { task() }
    }
    private var settling: [String:HubAlert] = [:]
    private func confirmed(_ event:HubAlert) -> Session? {
        guard let row = event.resolve(snapshot) else { return nil }
        if !event.waiting && snapshot.sessions.contains(where: {
            ($0.status == "running" || $0.activeWaiting) && $0.sameConversation(as:row)
        }) { return nil }
        return row
    }
    @Published private(set) var compact: HubAlert?
    @Published private(set) var pulse: NoticePulse?
    private var pulseEnd: DispatchWorkItem?
    @Published private(set) var unread: [RequestKey] = []
    var playNotice: (_ waiting: Bool) -> Void = { _ in }
    var badge: Snapshot.Badge {
        var interactive = 0, native = 0
        for row in snapshot.sessions where row.activeWaiting {
            if row.interactive { interactive += 1 } else { native += 1 }
        }
        let count = interactive > 0 ? interactive : native
        return Snapshot.Badge(count: count > 0 ? count : unread.count, waiting: count > 0)
    }
    var recent: Session? {
        if case .detail(let key) = page, expanded, let row = snapshot.find(key) { return row }
        if case .interaction(let key) = page, expanded, let row = snapshot.find(key) { return row }
        return snapshot.nextWaiting ?? unread.first.flatMap { snapshot.find($0) }
    }
    private var snapshotFailure: String?
    private var expiryWork: DispatchWorkItem?
    private var scheduledExpiry: TimeInterval?
    private var historyID: String?
    private var replacement: (RequestKey, RequestKey)?
    func replacementPrompt(_ key: RequestKey) -> Session? {
        guard let replacement, replacement.0 == key,
              let prompt = snapshot.find(replacement.1), prompt.activeWaiting else { return nil }
        return prompt
    }
    private var waitingReceipt: [String: (key: RequestKey, text: String)] = [:]
    @Published private(set) var replyScroll = 0
    private(set) var followingReply = false

    func stopPulse() {
        pulseEnd?.cancel()
        pulseEnd = nil
        if pulse != nil { pulse = nil }
    }

    private func remind(_ event: HubAlert) {
        if snapshot.options.sound { playNotice(event.waiting) }
        let hold = event.waiting && !expanded && !snapshot.options.expands(waiting: true)
        guard let cue = NoticePulse(seq: event.seq, effect: snapshot.options.effect,
                                    policy: .current(snapshot.pet),
                                    pendingWhileCollapsed: hold) else { stopPulse(); return }
        pulseEnd?.cancel()
        pulseEnd = nil
        pulse = cue
        guard !cue.sustained else { return }
        let end = DispatchWorkItem { [weak self] in
            guard let self, self.pulse == cue else { return }
            self.stopPulse()
        }
        pulseEnd = end
        DispatchQueue.main.asyncAfter(deadline: DispatchTime(uptimeNanoseconds: cue.start + cue.duration),
                                      execute: end)
    }

    func refresh(alert: Bool = true) {
        do {
            // Only a passive wake can reuse a known-good revision. Manual
            // refreshes, recovery and time-based invalidation need all fields.
            let next: Snapshot
            if alert && loaded && snapshotFailure == nil {
                guard let changed = try HubClient.snapshot(ifRevision: snapshot.revision) else { return }
                next = changed
            } else {
                next = try HubClient.snapshot()
            }
            if let failure = snapshotFailure, message == failure { message = "" }
            snapshotFailure = nil
            receive(next, alert: alert)
        } catch {
            snapshotFailure = error.localizedDescription
            message = error.localizedDescription
        }
    }

    // Quotas and interactive requests can expire between collector events.
    // Read once at the nearest wall-clock boundary, without running any CLI.
    private func scheduleExpiry(_ next: Snapshot) {
        let now = Date().timeIntervalSince1970
        let deadline = next.nextExpiry(after: now)
        guard deadline != scheduledExpiry else { return }
        expiryWork?.cancel()
        expiryWork = nil
        scheduledExpiry = deadline
        guard let deadline else { return }
        let work = DispatchWorkItem { [weak self] in
            guard let self, self.scheduledExpiry == deadline else { return }
            self.scheduledExpiry = nil
            self.expiryWork = nil
            self.refresh(alert: false)
        }
        expiryWork = work
        DispatchQueue.main.asyncAfter(wallDeadline: .now() + (deadline - now) + 0.05, execute: work)
    }

    func receive(_ next: Snapshot, alert: Bool) {
        defer { finishVerifiedSend() }
        let prior = snapshot
        let continuous = loaded && prior.demo == next.demo
        if let reviewKey {
            let old = prior.find(reviewKey)
            let fresh = next.find(reviewKey)
            if !continuous || fresh?.externalAgy != true || old?.sourceId != fresh?.sourceId ||
                old?.agyOrigin != fresh?.agyOrigin || old?.cwd != fresh?.cwd {
                review = nil
            }
        }
        // A manual refresh or history fetch may consume the revision before
        // the asynchronous wake. Consume sequence numbers on either path.
        let events: [HubAlert]
        if !continuous || next.alertSeq.map({ $0 < lastAlert }) == true {
            events = []
            searching = false
            sessionQuery = ""
            pendingSend = nil
            replacement = nil
            unread = []
            compact = nil
            stopPulse()
            lastAlert = 0
        } else if let alerts = next.alerts {
            events = next.demo ? [] : alerts.filter {
                $0.seq > lastAlert && $0.seq <= (next.alertSeq ?? .max) && $0.resolve(next) != nil
            }
        } else if alert {
            // Old clients have no event sequence. Only surface new live
            // prompts, never infer completion from changing transcript text.
            events = next.requests.compactMap { row in
                if prior.find(row.key)?.interactive == true { return nil }
                return HubAlert(id: row.id, request: row.request, kind: "waiting", seq: next.revision)
            }
        } else { events = [] }
        lastAlert = max(lastAlert, next.alertSeq ?? next.alerts?.map(\.seq).max() ?? 0)
        loaded = true
        reconcile(previous: prior, next: next)
        let follow = followPrompt(previous: prior, next: next)
        if let pet = next.pet { CompanionSheet.syncCharacter(pet.display?["character"] ?? 0) }
        snapshot = next
        if !continuous || muted || panelAsleep { settling.removeAll() }
        else { settling = settling.filter { confirmed($0.value) != nil } }
        if !next.options.banner, compact != nil { compact = nil }
        if let pulse {
            let waiting = next.alerts?.contains {
                $0.seq == pulse.seq && $0.waiting && $0.resolve(next) != nil
            } ?? (next.nextWaiting != nil)
            if next.options.effect != pulse.effect || MotionPolicy.current(next.pet) != .normal ||
                (pulse.sustained && !waiting) { stopPulse() }
        }
        if let compact, compact.resolve(next) == nil {
            // When a list hint is replaced by a real form, the event is
            // still the same. Retarget the visible toast without a new tone.
            self.compact = next.alerts?.first(where: { candidate in
                guard candidate.seq == compact.seq, candidate.kind == compact.kind,
                      let old = prior.find(compact.key), let row = candidate.resolve(next) else { return false }
                return row.sameConversation(as: old)
            })
        }
        scheduleExpiry(next)
        if case .detail(let key) = page, next.find(key) == nil { closeHistory() }

        var keys: [RequestKey] = unread.compactMap { key in
            guard let old = prior.find(key),
                  let current = next.sessions.first(where: { $0.id == old.id }),
                  current.status == "done", next.visibleSession(current), current.sameConversation(as: old) else { return nil }
            return current.key
        }
        for event in events.sorted(by: { $0.seq < $1.seq }) where !event.waiting {
            keys.removeAll { $0 == event.key }
            keys.insert(event.key, at: 0)
        }
        for row in next.sessions where row.nativeOpen == "accepted" {
            guard let old = prior.find(row.key), old.nativeOpen == "pending",
                  old.nativeKey == row.nativeKey else { continue }
            keys.removeAll { $0 == row.key }
            if compact?.key == row.key { compact = nil }
            if expanded && (page == .detail(row.key) || page == .interaction(row.key)) { collapse() }
        }
        if expanded, case .detail(let key) = page { keys.removeAll { $0 == key } }
        if unread != keys { unread = keys }

        // Following the already open transcript is independent of notifying.
        // It must still show a live question even while popups are disabled.
        if let row = follow {
            if row.pending {
                followingReply = false
                dismissWork?.cancel()
                pinned = true
            }
            if expanded && !muted && !panelAsleep && next.options.expands(waiting: true) && row.interactive {
                page = .interaction(row.key)
                closeHistory()
            } else {
                page = .detail(row.key)
                if historyID != row.id { closeHistory() }
            }
        }
        syncOpticalStates(pulseOnChange: continuous && !next.demo)
        if expanded && !muted && page == .usage && prior.refreshing == true && next.refreshing == false {
            replayRim()
        }
        guard !muted, !panelAsleep else { layout(); return }
        for event in events where !event.waiting && confirmed(event) != nil {
            settling[event.id] = event
            scheduleCompletion { [weak self] in
                guard let self, self.settling[event.id] == event else { return }
                self.settling[event.id] = nil
                self.deliverSettled(event)
            }
        }
        if let prompt = events.first(where: { $0.waiting }) { deliverSettled(prompt) }
        else { layout() }
    }

    private func deliverSettled(_ event:HubAlert) {
        let next = snapshot
        guard !muted, !panelAsleep, let row = confirmed(event) else { layout(); return }
        let sameDetail = page == .detail(row.key)
        // Don't repeat a completion over its own open transcript. A new
        // question or approval must still get the user's attention.
        if expanded && sameDetail && !event.waiting {
            if compact?.key == row.key { compact = nil }
            layout()
            return
        }
        remind(event)
        if !next.demo && option("system") == 1 { notifySystem?(event,row.agent) }
        if expanded && page == .interaction(row.key) { layout(); return }
        let available: Bool
        if !expanded {
            available = true
        } else if case .detail(let current) = page {
            // A passive transcript may give way to a fresh reply. Never
            // interrupt typing, a live decision, or an in-flight submission.
            let active = next.find(current)
            available = (!followingReply || sameDetail || active.map { row.sameConversation(as: $0) } == true) &&
                replyFocus == nil && pendingSend == nil && choices[current] == nil &&
                drafts[current]?.isEmpty != false && waitingReceipt[current.id] == nil &&
                review == nil && (sameDetail || (active?.activeWaiting != true && active?.channelBusy != true))
        } else {
            available = page == .list && !listScrolling && !searching
        }
        let popup = next.options.expands(waiting: event.waiting)
        if popup && available && !preferencesVisible() {
            compact = nil
            if row.interactive {
                // The non-activating panel stays in the background until clicked.
                open(.interaction(row.key))
            } else if !expanded || !sameDetail {
                open(.detail(row.key))
                if !event.waiting { scheduleResultClose(row.key) }
            } else { layout() }
            return
        }
        // Never replace another open question, a user's draft or preferences.
        if next.options.banner && (!expanded || (!sameDetail && page != .interaction(row.key))) {
            compact = event
        }
        layout()
    }

    private func followPrompt(previous: Snapshot, next: Snapshot) -> Session? {
        guard previous.demo == next.demo, case .detail(let key) = page,
              next.find(key) == nil else { return nil }
        // Preserve the link to the latest form while leaving the user's
        // original draft untouched, including across a hint → form upgrade.
        let linked = replacement.flatMap { $0.0 == key ? previous.find($0.1) : nil }
        guard let old = previous.find(key) ?? linked else { return nil }
        let matches = next.sessions.filter { ($0.pending || old.nativePending == true) && $0.sameConversation(as: old) }
        guard matches.count == 1, let row = matches.first else { return nil }
        if drafts[key]?.isEmpty == false || choices[key] != nil {
            replacement = (key, row.key)
            return nil
        }
        return row
    }

    func closeCompact(_ event: HubAlert) {
        guard compact == event else { return }
        compact = nil
        layout()
    }

    func openCompact(_ event: HubAlert) {
        guard compact == event, let row = event.resolve(snapshot) else { return }
        compact = nil
        openSession(row)
    }

    @discardableResult
    func openOriginal(_ item: Session) -> Bool {
        guard !snapshot.demo, let row = snapshot.find(item.key),
              row.canOpenOriginal, item.nativeKey == row.nativeKey,
              let nativeKey = row.nativeKey else {
            message = "原会话接入已变化，请重新核对。"
            return false
        }
        guard perform("openOriginal", ["id": row.id, "nativeKey": nativeKey]) else { return false }
        if snapshot.find(row.key)?.nativeOpen == nil {
            // Immediate OS handoff. ZCode reports an asynchronous result,
            // so keep its hint visible instead of dismissing it on enqueue.
            markViewed(row.key)
            collapse()
        }
        return true
    }

    func markViewed(_ key: RequestKey) {
        if compact?.key == key { compact = nil }
        if unread.contains(key) {
            unread.removeAll { $0 == key }
            syncOpticalStates(pulseOnChange: false)
        }
    }

    // CLI verification and receipts change the request key asynchronously.
    // Follow only a known, identical local thread and never auto-send a draft.
    private func reconcile(previous: Snapshot, next: Snapshot) {
        guard previous.demo == next.demo else { waitingReceipt.removeAll(); return }
        var tracked = Set(waitingReceipt.keys)
        if case .detail(let key) = page { tracked.insert(key.id) }
        for key in drafts.keys { tracked.insert(key.id) }
        guard !tracked.isEmpty else { return }
        for old in previous.sessions where tracked.contains(old.id) && !old.pending {
            let matches = next.sessions.filter { $0.continuesTranscript(old) }
            guard matches.count == 1, let row = matches.first else { continue }
            if row.id != old.id {
                // A shared client can exchange owners. Do not transfer a send
                // intent, receipt, or an answer to a different request.
                guard !next.sessions.contains(where: { $0.id == old.id }),
                      previous.sessions.filter({ row.continuesTranscript($0) }).count == 1 else { continue }
            }
            if row.key != old.key, let text = drafts[old.key], drafts[row.key] == nil {
                drafts[row.key] = text
                drafts.removeValue(forKey: old.key)
            }
            if let sent = waitingReceipt[row.id], sent.key == old.key {
                if row.relay == "sending" || row.sendingDesktop {
                    waitingReceipt[row.id] = (row.key, sent.text)
                } else {
                    // The acknowledged text is no longer a draft. In particular,
                    // identical consecutive messages are still separate sends.
                    waitingReceipt.removeValue(forKey: row.id)
                    if row.verifyError?.isEmpty == false || row.delivery == "rejected" || row.delivery == "unknown" {
                        restoreReply(sent.text, for: row.key)
                    }
                }
            }
            if page == .detail(old.key) && old.key != row.key {
                page = .detail(row.key)
                if row.id != old.id, historyID == old.id {
                    // History requests synchronously refresh the snapshot.
                    // Wait for receive() to finish installing this revision.
                    DispatchQueue.main.async { [weak self] in
                        guard let self, self.page == .detail(row.key) else { return }
                        self.syncHistory()
                    }
                }
            }
        }
        waitingReceipt = waitingReceipt.filter { _, sent in
            next.find(sent.key) != nil
        }
    }

    private func restoreReply(_ text: String, for key: RequestKey) {
        // Never overwrite edits begun after the original send.
        if drafts[key]?.isEmpty != false { drafts[key] = text }
    }

    private func closeHistory() {
        guard let id = historyID else { return }
        historyID = nil
        _ = try? HubClient.call("historyClose", ["id": id])
    }

    private func syncHistory() {
        guard expanded, case .detail(let key) = page, snapshot.find(key) != nil else {
            closeHistory()
            return
        }
        guard historyID != key.id else { return }
        closeHistory()
        historyID = key.id
        if !perform("history", ["id": key.id, "limit": 32]) { historyID = nil }
    }

    func earlier(_ key: RequestKey) {
        guard expanded, page == .detail(key), let row = snapshot.find(key),
              historyID == row.id, row.historyMore == true, row.historyLoading != true else { return }
        let limit = max(32, row.historyLimit ?? 32, row.history?.count ?? 0)
        guard limit < 256 else { return }
        _ = perform("history", ["id": key.id, "limit": min(256, limit + 32)])
    }

    // A focus request never types into another app or claims delivery. Only
    // the authenticated host can select a task. Otherwise let the user pick it.
    func returnToZCode(_ item: Session) {
        guard !snapshot.demo, let row = focusedConversation, row.key == item.key,
              row.sameConversation(as: item), row.localZCode, row.readonly,
              row.nativeKey == item.nativeKey, !row.zQueued, !row.sendingDesktop,
              row.nativePending != true else { return }
        if row.nativeKey?.isEmpty == false {
            _ = openOriginal(row)
            return
        }
        let apps = NSRunningApplication.runningApplications(withBundleIdentifier: "dev.zcode.app")
            .filter { !$0.isTerminated && $0.activationPolicy == .regular }
        guard apps.count == 1, let app = apps.first else {
            message = "草稿已复制。请切换到 ZCode，选择原任务后粘贴。"
            return
        }
        let activated: Bool
        if #available(macOS 14.0, *) {
            activated = app.activate(options: [])
        } else {
            activated = app.activate(options: [.activateIgnoringOtherApps])
        }
        if !activated { message = "草稿已复制。请切换到 ZCode，在原任务中粘贴。" }
    }

    // Only the official landing page. Never forward a draft, pairing token or
    // workspace in a URL; the user selects a device and task in ZCode.
    func openZCodeRemote() {
        guard !snapshot.demo, let url = URL(string: "https://zcode.z.ai/remote/v4") else { return }
        if !NSWorkspace.shared.open(url) { message = "无法打开 ZCode 官方远控，请检查默认浏览器。" }
    }

    func configureDesktop(_ action: String) {
        guard !configuringDesktop, !snapshot.demo,
              ["installAgy", "removeAgy", "exportZcode", "installAgyReview", "removeAgyReview",
               "installZReview", "removeZReview", "installZInline", "removeZInline"].contains(action) else { return }
        configuringDesktop = true
        setupNotice = ""
        DispatchQueue.global(qos: .userInitiated).async {
            let result = Result { try HubClient.desktopSetup(action) }
            DispatchQueue.main.async { [weak self] in
                guard let self else { return }
                self.configuringDesktop = false
                switch result {
                case .success(let info):
                    self.setupNotice = info.message
                    if action == "exportZcode", let path = info.path { self.zcodeExport = path }
                case .failure(let error):
                    self.setupNotice = error.localizedDescription
                }
                self.refresh(alert: false)
            }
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

    var showPreferences: (() -> Void)?
    var preferencesVisible: () -> Bool = { false }
    var hidePreferences: () -> Void = {}
    var closingHUD = false {
        didSet {
            // A fresh pointer entry can occur while the old card rolls up.
            // Wait for its actual slot to become interactive again.
            if oldValue && !closingHUD && hovering && !expanded { scheduleExpand() }
        }
    }
    func open(_ target: Page) {
        followingReply = false
        if page != target { pendingSend = nil }
        if target == .settings, let showPreferences {
            collapse()
            showPreferences()
            return
        }
        // The user chose a HUD destination (menu, banner, keyboard, etc.).
        // A background alert is filtered before it can reach this point.
        let leavingSettings = preferencesVisible()
        if leavingSettings { hidePreferences() }
        replacement = nil
        resultWork?.cancel()
        switch target {
        case .detail(let key), .interaction(let key): markViewed(key)
        default: break
        }
        hoverWork?.cancel()
        dismissWork?.cancel()
        if target != .usage { usageAnchor = nil }
        if case .interaction(let key) = page, target != page {
            // The final row is the local custom-answer editor. Its sentinel
            // must never appear as a selected option in the history pane.
            if let row = snapshot.find(key), choices[key] == row.options.count {
                choices.removeValue(forKey: key)
            }
        }
        if case .interaction(let key) = target, let row = snapshot.find(key),
           row.canText, choices[key] == nil, drafts[key]?.isEmpty == false {
            choices[key] = row.options.count
        }
        page = target
        // A screen switch should play even if the two screens have the same colour.
        if expanded { replayRim() }
        pinned = true
        hoveredSlot = nil
        hoverPreview = false
        expanded = true
        message = ""
        syncHistory()
        layout()
        if leavingSettings { activateEditor() }
        // Viewing a transcript, even from a completion popup, only reads history.
        // The composer starts the connection check on an explicit send.
    }

    func collapse() {
        searching = false
        sessionQuery = ""
        followingReply = false
        pendingSend = nil
        replyFocus = nil
        settling.removeAll()
        hovering = false
        resultWork?.cancel()
        hoverWork?.cancel()
        dismissWork?.cancel()
        pinned = false
        hoveredSlot = nil
        hoverPreview = false
        expanded = false
        resignEditor()
        closeHistory()
        layout()
    }

    func toggle() {
        if expanded && pinned { collapse() } else { open(page) }
    }

    func openAllSessions() {
        if searching { searchSessions(false) }
        scope = nil
        filter = 0
        open(.list)
        activateEditor()
    }

    func openSlot(_ item: Session) {
        guard !panelAsleep, let row = snapshot.find(item.key), snapshot.visibleSession(row) else { return }
        scope = nil
        filter = 0
        openSession(row)
    }

    func openSession(_ item: Session) {
        guard let row = snapshot.find(item.key) else { return }
        if row.interactive {
            open(.interaction(row.key))
            activateEditor()
        } else {
            open(.detail(row.key))
            activateEditor()
        }
    }

    /// Resolve the original target again on mouse-up. A replacement
    /// question cannot inherit the preceding card's click.
    func openIsland(_ target: IslandActivity) {
        guard snapshot.options.island else { return }
        openActivity(target)
    }

    // Clicking an active pet follows its visible state, even if the user
    // disables the island or has older unread completions. Do not pull a user
    // away from an editor or change an outstanding selection.
    func openCompanion(_ target: IslandActivity?) {
        guard !panelAsleep else { return }
        if expanded {
            switch page {
            case .start where !prompt.isEmpty:
                activateEditor()
                return
            case .interaction(let key), .detail(let key):
                if drafts[key]?.isEmpty == false || choices[key] != nil ||
                    (page == .interaction(key) && snapshot.find(key)?.activeWaiting == true) {
                    activateEditor()
                    return
                }
            default: break
            }
        }
        if let target { openActivity(target) }
        else if IslandActivity(snapshot) == nil { focusPending() }
    }

    private func openActivity(_ target: IslandActivity) {
        guard !panelAsleep, let current = IslandActivity(snapshot),
              current.key == target.key, current.phase == target.phase,
              current.agent == target.agent, let row = snapshot.find(target.key) else { return }
        if row.interactive {
            open(.interaction(row.key))
            activateEditor()
        } else {
            // Navigation alone must not launch a verification or reply.
            open(.detail(row.key))
            activateEditor()
        }
    }

    func focusPending() {
        // Clicking the companion must not swap questions during text entry.
        if expanded, case .interaction(let key) = page, snapshot.find(key)?.interactive == true {
            activateEditor()
            return
        }
        if let first = snapshot.nextWaiting {
            openSession(first)
        } else if let key = unread.first, let row = snapshot.find(key) {
            openSession(row)
        } else {
            filter = 0
            open(.list)
        }
    }

    func refreshUsage(_ agent: String? = nil) {
        guard !snapshot.demo else { return }
        // Let the core coalesce requests. A background refresh should never
        // prevent a user from asking for a specific live reading.
        if let agent {
            guard AgentInfo.names.contains(agent) else { return }
            perform("refresh", ["agent": agent])
        } else {
            perform("refresh")
        }
    }

    func setPlacement(_ value: Placement) {
        let changed = placement != value
        placement = value
        if changed { replayRim() }
        UserDefaults.standard.set(value.rawValue, forKey: "placement")
        layout()
    }

    func pin() {
        followingReply = false
        pinned.toggle()
        if pinned { dismissWork?.cancel() } else { scheduleCollapse(after: leaveDelay) }
    }

    // A late exit from one icon must not cancel the next icon, even when
    // both conversations belong to the same agent.
    func hoverSlot(_ slot: HoverSlot, inside: Bool) {
        guard !expanded, !panelAsleep, !closingHUD, !preferencesVisible() else { return }
        if inside {
            guard hoveredSlot != slot else { return }
            hoveredSlot = slot
        } else {
            guard hoveredSlot == slot else { return }
            hoveredSlot = nil
        }
        scheduleExpand()
    }

    private func scheduleExpand() {
        hoverWork?.cancel()
        guard hovering, !closingHUD, !expanded, !panelAsleep, !preferencesVisible() else { return }
        let work = DispatchWorkItem { [weak self] in self?.settleHover() }
        hoverWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + enterDelay, execute: work)
    }

    func settleHover() {
        hoverWork?.cancel()
        hoverWork = nil
        // Leave the original button mounted until mouse-up during a click or drag.
        guard hovering, !expanded, !panelAsleep, !closingHUD, !preferencesVisible(),
              NSEvent.pressedMouseButtons == 0 else { return }
        let target: Page
        let name: String?
        switch hoveredSlot {
        case .session(let key):
            guard let row = snapshot.find(key), snapshot.visibleSession(row),
                  strip.sessions.contains(where: { $0.key == key }) else { return }
            name = nil
            target = .detail(key)
        case .agent(let agent):
            guard snapshot.hasMeter(agent) else { return }
            let rows = snapshot.sorted.filter { $0.agent == agent }
            name = rows.isEmpty ? nil : agent
            if rows.count == 1, let row = rows.first {
                target = .detail(row.key)
            } else {
                target = .list
            }
        case nil:
            name = nil
            target = .list
        }
        // Hover reads the transcript without activating the app, selecting
        // any approval option, or restoring a previously opened usage page.
        hoveredSlot = nil
        hoverPreview = true
        scope = name
        filter = 0
        usageAnchor = nil
        replacement = nil
        message = ""
        page = target
        expanded = true
        if case .detail(let key) = target { markViewed(key) }
        syncHistory()
        layout()
    }
    func hover(_ inside: Bool) {
        if inside && (closingHUD || preferencesVisible()) { return }
        guard hovering != inside else { return }
        hovering = inside
        if inside { resultWork?.cancel() }
        hoverWork?.cancel()
        if inside {
            dismissWork?.cancel()
            scheduleExpand()
        } else {
            hoveredSlot = nil
            scheduleCollapse(after: leaveDelay)
        }
    }

    private func scheduleCollapse(after seconds: Double) {
        dismissWork?.cancel()
        guard expanded, !pinned else { return }
        let work = DispatchWorkItem { [weak self] in self?.finishHoverExit() }
        dismissWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + seconds, execute: work)
    }

    func finishHoverExit() {
        guard !hovering, !pinned, expanded else { return }
        if page == .list && listScrolling {
            scheduleCollapse(after: 0.16)
            return
        }
        if page == .start && !prompt.isEmpty { return }
        if case .detail(let key) = page, drafts[key]?.isEmpty == false ||
            choices[key] != nil || (!hoverPreview && snapshot.find(key)?.pending == true) { return }
        if let editor = NSApp.keyWindow?.firstResponder as? NSTextView, editor.hasMarkedText() { return }
        collapse()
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
            finishSubmission()
        }
    }

    func copyAgyDraft(_ key: RequestKey) -> Bool {
        guard let row = snapshot.find(key), row.externalAgy,
              let draft = drafts[key], !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return false }
        let board = NSPasteboard.general
        board.clearContents()
        guard board.setString(draft, forType: .string) else {
            message = "无法复制，请在输入框中选中内容后按 ⌘C。"
            return false
        }
        message = ""
        return true
    }

    // Keep the independent workspace choice local to this sheet. Never fall
    // back to the global folder or the last agent selected on the Start page.
    func chooseAgyFolder(_ row: Session) -> String? {
        guard row.externalAgy && !snapshot.demo && !row.channelBusy else { return nil }
        guard snapshot.agents.contains(where: { $0.agent == row.agent && $0.canStart == true }) else {
            message = "请安装并登录 agy CLI，然后在用量页刷新接入状态。"
            return nil
        }
        NSApp.activate(ignoringOtherApps: true)
        let picker = NSOpenPanel()
        picker.title = "选择独立 Antigravity 会话的工作目录"
        picker.canChooseFiles = false
        picker.canChooseDirectories = true
        picker.allowsMultipleSelection = false
        if row.cwd.hasPrefix("/") && !row.cwd.hasPrefix("//") {
            picker.directoryURL = URL(fileURLWithPath: row.cwd, isDirectory: true)
        }
        defer { activateEditor() }
        guard picker.runModal() == .OK, let path = picker.url?.path,
              page == .detail(row.key), snapshot.find(row.key)?.sourceId == row.sourceId else { return nil }
        return path
    }

    func canCreateAgy(_ row: Session) -> Bool {
        row.externalAgy && !snapshot.demo && !row.channelBusy &&
            snapshot.agents.contains { $0.agent == row.agent && $0.canStart == true }
    }

    func previewAgy(_ row: Session, withContext: Bool) -> String? {
        guard page == .detail(row.key), canCreateAgy(row),
              snapshot.find(row.key)?.sourceId == row.sourceId else { return nil }
        let original = drafts[row.key] ?? ""
        if !withContext { return original }
        guard row.relay == "agyUnsupported", row.history?.isEmpty == false else {
            message = "暂无可带入的聊天记录。"
            return nil
        }
        do {
            let prefix = try HubClient.historyDraft(row.id)
            return original.isEmpty ? prefix : prefix + "\n\n" + original
        } catch {
            message = error.localizedDescription
            return nil
        }
    }

    // This is an explicit independent start. Never reuse the resume operation,
    // another agent's draft, or an implicit default working directory.
    func launchAgy(_ original: Session, directory: String, text: String) {
        if let editor = NSApp.keyWindow?.firstResponder as? NSTextView, editor.hasMarkedText() { return }
        guard page == .detail(original.key), let row = snapshot.find(original.key), canCreateAgy(row),
              row.sourceId == original.sourceId, row.agyOrigin == original.agyOrigin,
              directory.hasPrefix("/"), !directory.hasPrefix("//"),
              !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, text.utf8.count <= 32768 else {
            message = "请核对会话来源、工作目录和文本长度。"
            return
        }
        if perform("start", ["agent": "Antigravity", "cwd": directory, "text": text]) {
            finishSubmission()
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

    private func canDecide(_ row: Session, fromDetail: Bool = false) -> Bool {
        guard expanded, !panelAsleep, row.interactive,
              page == .interaction(row.key) || (fromDetail && page == .detail(row.key)) else { return false }
        // Respect the user's double-click interval even if it exceeds the
        // initial delay on the new card. Only mouse events carry clickCount.
        if let event = NSApp.currentEvent, event.type == .leftMouseDown || event.type == .leftMouseUp,
           event.clickCount > 1 { return false }
        guard row.remainingSeconds() != 0 else {
            message = "请求已截止，请回到原客户端核对。"
            return false
        }
        return true
    }

    var confirmHighRisk: (Session) -> Bool = { ApprovalWarning.present($0) }
    private var confirmingApproval = false
    private func reviewApproval(_ shown: Session) -> Bool {
        let demo = snapshot.demo
        confirmingApproval = true
        defer { confirmingApproval = false }
        guard confirmHighRisk(shown) else { return false }
        // The modal runs a nested event loop. Require both the current UI
        // and a fresh, successful IPC snapshot to agree with the reviewed row.
        let changed = "请求已变化或到期，请重新核对。"
        guard snapshot.demo == demo, let local = snapshot.find(shown.key),
              local.matchesHighRiskApproval(shown), canDecide(local) else {
            message = changed
            return false
        }
        do {
            let latest = try HubClient.snapshot()
            guard latest.demo == demo, let current = latest.find(shown.key),
                  current.matchesHighRiskApproval(shown), canDecide(current) else {
                receive(latest, alert: false)
                message = changed
                return false
            }
            return true
        } catch {
            message = "无法核对最新请求，本次未授权。"
            return false
        }
    }

    func submit(_ key: RequestKey, allow: Bool? = nil) {
        guard !confirmingApproval else { return }
        if let editor = NSApp.keyWindow?.firstResponder as? NSTextView, editor.hasMarkedText() { return }
        guard let item = snapshot.find(key), !key.request.isEmpty, item.relay != "queued" else {
            message = "请求已失效，请返回会话列表重新核对。"
            return
        }
        if item.pending {
            guard canDecide(item, fromDetail: item.status == "question") else { return }
        } else {
            guard expanded, !panelAsleep, page == .detail(key), allow == nil,
                  waitingReceipt[key.id] == nil, pendingSend == nil else { return }
            if item.checkingReply {
                guard !snapshot.demo, snapshot.watching, let text = drafts[key],
                      !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
                pendingSend = VerifiedSend(row: item, text: text)
                if !item.verifying && !perform(item.canCheckAgy ? "checkAgy" : "verifyThread",
                                              ["id": key.id, "request": key.request]) {
                    pendingSend = nil
                }
                return
            }
        }
        guard !item.readonly else { return }
        var fields: [String: Any] = ["id": key.id, "request": key.request]
        let op: String
        if let allow {
            guard item.status == "approval", !item.detail.isEmpty else { return }
            if allow, AgentVisualState.from(session: item) == .highRisk, !reviewApproval(item) { return }
            op = "approve"
            fields["allow"] = allow
        } else {
            guard let answer = answer(for: item) else { return }
            op = "send"
            fields["text"] = answer
        }
        if item.originalDesktop || item.zSupplement {
            guard page == .detail(key), !snapshot.demo, item.editable, op == "send",
                  waitingReceipt[key.id] == nil else {
                message = "请返回原会话核对接入状态。"
                return
            }
        }
        if item.pending {
            if perform(op, fields) { finishSubmission(key) }
        } else if let text = fields["text"] as? String {
            dispatchReply(item, text: text) { perform(op, fields) }
        }
    }

    // Dispatch refreshes the snapshot synchronously, so remove the submitted
    // text before it can migrate to a fresh request key as an unsent draft.
    func dispatchReply(_ item: Session, text: String, send: () -> Bool) {
        let key = item.key
        guard expanded, page == .detail(key), !item.pending, drafts[key] == text,
              waitingReceipt[key.id] == nil else { return }
        drafts.removeValue(forKey: key)
        if item.usesCodexWriter || item.originalDesktop || item.zSupplement {
            waitingReceipt[key.id] = (key, text)
        }
        guard send() else {
            waitingReceipt.removeValue(forKey: key.id)
            let current = focusedConversation.flatMap { $0.continuesTranscript(item) ? $0.key : nil }
            restoreReply(text, for: current ?? key)
            return
        }
        guard let current = focusedConversation, current.continuesTranscript(item) else { return }
        resultWork?.cancel()
        dismissWork?.cancel()
        replyScroll &+= 1
        followingReply = true
        pinned = false
        if !hovering { scheduleCollapse(after: leaveDelay) }
    }

    func skip(_ key: RequestKey) {
        guard let row = snapshot.find(key), row.canSkipQuestion, canDecide(row) else { return }
        if perform("skip", ["id": key.id, "request": key.request]) {
            finishSubmission(key)
        }
    }

    func returnNative(_ key: RequestKey) {
        guard let row = snapshot.find(key), row.canReturn == true, canDecide(row) else { return }
        if perform("returnNative", ["id": key.id, "request": key.request]) {
            finishSubmission(key)
        }
    }

    private func finishSubmission(_ key: RequestKey? = nil) {
        if let key {
            drafts.removeValue(forKey: key)
            choices.removeValue(forKey: key)
        }
        collapse()
        page = .list
        filter = 0
    }

    func cancelQueue(_ key: RequestKey) {
        guard let row = snapshot.find(key), row.relay == "queued" || row.zQueued, !key.request.isEmpty else {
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
