import AppKit
import SwiftUI

/// Freeze only the row order, never the actual session or request. Current
/// status, draft, unread count and click target keep following the snapshot.
@MainActor final class SessionOrder: ObservableObject {
    @Published private var pinned: [String: Int]?
    private var hovering = false
    private var scrolling = false
    private var release: DispatchWorkItem?

    func arrange(_ rows: [Session]) -> [Session] {
        guard let pinned else { return rows }
        return rows.sorted { (pinned[$0.id] ?? .max) < (pinned[$1.id] ?? .max) }
    }

    func hover(_ value: Bool, ids: [String]) {
        hovering = value
        update(ids)
    }

    func scroll(_ value: Bool, ids: [String]) {
        scrolling = value
        update(ids)
    }

    private func update(_ ids: [String]) {
        release?.cancel()
        if hovering || scrolling {
            if pinned == nil {
                pinned = Dictionary(ids.enumerated().map { (i, id) in (id, i) }, uniquingKeysWith: min)
            }
            return
        }
        let item = DispatchWorkItem { [weak self] in
            guard let self, !self.hovering, !self.scrolling else { return }
            self.pinned = nil
        }
        release = item
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.25, execute: item)
    }

    func reset() {
        release?.cancel()
        hovering = false
        scrolling = false
        pinned = nil
    }
}

/// Discrete mouse wheels send *lines*, not precise pixels. Coalesce the
/// remaining distance in the current direction only. A reversal starts at
/// the displayed position, so a fast down/up does not coast the wrong way.
struct SessionWheel {
    static let row: CGFloat = 86
    static let heading: CGFloat = 34
    static var advanced: Bool { UserDefaults.standard.object(forKey:"advancedMotion") as? Bool ?? true }
    static let duration: UInt64 = 190_000_000
    let start: UInt64
    let from, target: CGFloat
    private let slope: CGFloat

    init(from: CGFloat, delta: CGFloat, limit: CGFloat, prior: SessionWheel?, start: UInt64) {
        self.start = start
        self.from = from
        let remainder = (prior?.target ?? from) - from
        let distance = (remainder * delta > 0 ? remainder : 0) + delta
        let cap = Self.row * 3
        let end = min(limit, max(0, from + min(cap, max(-cap, distance))))
        target = end
        // Carry the velocity of a same-direction gesture. Bounding the
        // normalized tangent keeps the cubic monotone all the way to rest.
        if let prior, remainder * delta > 0, end != from {
            slope = min(3, max(0, prior.tangent(at: start) / (end - from)))
        } else {
            slope = 0.95
        }
    }

    func tangent(at now: UInt64) -> CGFloat {
        let t = min(1, CGFloat(max(now, start) - start) / CGFloat(Self.duration))
        return (target - from) * (1 - t) * (slope + (6 - 3 * slope) * t)
    }

    func position(at now: UInt64) -> CGFloat {
        if now <= start { return from }
        if now - start >= Self.duration { return target }
        let decay = 1 - CGFloat(now - start) / CGFloat(Self.duration)
        return target + (from - target) * decay * decay * (1 + (2 - slope) * (1 - decay))
    }

    static func offsets(_ counts: [Int]) -> [CGFloat] {
        var y: CGFloat = 0
        var positions: [CGFloat] = []
        for count in counts {
            y += heading
            for _ in 0..<count {
                positions.append(y)
                y += row
            }
        }
        return positions
    }

    static func anchor(y: CGFloat, old: [String], new: [String],
                       oldOffsets: [CGFloat] = [], newOffsets: [CGFloat] = []) -> CGFloat? {
        guard y > 1, !old.isEmpty, !new.isEmpty, old != new || oldOffsets != newOffsets else { return nil }
        func top(_ i: Int, _ offsets: [CGFloat]) -> CGFloat {
            offsets.indices.contains(i) ? offsets[i] : CGFloat(i) * row
        }
        let first = old.indices.first { top($0, oldOffsets) + row > y } ?? old.count - 1
        for i in first..<min(old.count, first + 5) {
            if let next = new.firstIndex(of: old[i]) {
                return max(0, y + top(next, newOffsets) - top(i, oldOffsets))
            }
        }
        return nil
    }
}

/// Keep SwiftUI's native scroll view and lazy row virtualization. The bridge
/// only touches the session list, never editors, conversation text or menus.
@MainActor struct ListScrollBridge: NSViewRepresentable {
    let hub: HubState
    let order: SessionOrder
    let ids: [String]
    let offsets: [CGFloat]

    func makeNSView(context: Context) -> ListScrollProbe { ListScrollProbe(frame: .zero) }
    func updateNSView(_ probe: ListScrollProbe, context: Context) {
        probe.configure(hub: hub, order: order, ids: ids, offsets: offsets)
    }
    static func dismantleNSView(_ probe: ListScrollProbe, coordinator: ()) { probe.detach() }
}

@MainActor final class ListScrollProbe: NSView {
    private weak var hub: HubState?
    private weak var order: SessionOrder?
    private weak var scroll: NSScrollView?
    private weak var panel: FloatingPanel?
    private var ids: [String] = []
    private var offsets: [CGFloat] = []
    private var wheel: SessionWheel?
    private var movement: Task<Void, Never>?
    private var quiet: DispatchWorkItem?
    private var generation = 0
    private var lastY: CGFloat = 0
    private var enabled: Bool { hub?.expanded == true && hub?.page == .list && hub?.panelAsleep == false }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }
    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window == nil { detach() } else { attach() }
    }
    override func viewDidMoveToSuperview() {
        super.viewDidMoveToSuperview()
        attach()
    }

    private func attach() {
        guard let host = window as? FloatingPanel, let view = enclosingScrollView,
              scroll !== view || panel !== host else { return }
        detach()
        host.listScroll?.detach()
        scroll = view
        panel = host
        host.listScroll = self
        view.scrollerStyle = .overlay
        view.scrollerKnobStyle = .light
        view.drawsBackground = false
        view.contentView.drawsBackground = false
        view.verticalScroller?.controlSize = .mini
        view.contentView.postsBoundsChangedNotifications = true
        lastY = view.contentView.bounds.minY
        NotificationCenter.default.addObserver(self, selector: #selector(scrolled(_:)),
            name: NSView.boundsDidChangeNotification, object: view.contentView)
    }

    func detach() {
        NotificationCenter.default.removeObserver(self)
        quiet?.cancel()
        stopWheel()
        generation &+= 1
        if panel?.listScroll === self {
            hub?.listScrolling = false
            panel?.listScroll = nil
        }
        scroll = nil
        panel = nil
    }

    func configure(hub: HubState, order: SessionOrder, ids next: [String], offsets nextOffsets: [CGFloat] = []) {
        self.hub = hub
        self.order = order
        attach()
        scroll?.scrollerKnobStyle = .light
        if !enabled || !SessionWheel.advanced || MotionPolicy.current(hub.snapshot.pet) != .normal { stopWheel() }
        let old = ids, priorOffsets = offsets
        ids = next
        offsets = nextOffsets
        guard old != next || priorOffsets != nextOffsets else { return }
        generation &+= 1
        let token = generation
        guard enabled, !hub.listScrolling, let view = scroll,
              let y = SessionWheel.anchor(y: view.contentView.bounds.minY, old: old, new: next,
                                          oldOffsets: priorOffsets, newOffsets: nextOffsets) else { return }
        DispatchQueue.main.async { [weak self, weak view] in
            guard let self, let view, self.enabled, self.generation == token else { return }
            view.layoutSubtreeIfNeeded()
            self.move(view, to: y)
        }
    }

    @objc private func scrolled(_ note: Notification) {
        guard enabled, let view = scroll, lastY != view.contentView.bounds.minY else { return }
        lastY = view.contentView.bounds.minY
        guard let hub, panel?.listScroll === self else { return }
        // A native trackpad can keep moving after the pointer leaves. Observe
        // actual travel, including momentum and scroll-bar dragging.
        if !hub.listScrolling {
            hub.listScrolling = true
            DispatchQueue.main.async { [weak self] in
                guard let self, self.hub?.listScrolling == true else { return }
                self.order?.scroll(true, ids: self.ids)
            }
        }
        quiet?.cancel()
        let end = DispatchWorkItem { [weak self] in
            guard let self, self.panel?.listScroll === self else { return }
            self.hub?.listScrolling = false
            self.order?.scroll(false, ids: self.ids)
        }
        quiet = end
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.15, execute: end)
    }

    func stopWheel() {
        movement?.cancel()
        movement = nil
        wheel = nil
    }

    private func move(_ view: NSScrollView, to y: CGFloat) {
        let clip = view.contentView
        var bounds = clip.bounds
        bounds.origin.y = y
        clip.scroll(to: clip.constrainBoundsRect(bounds).origin)
        view.reflectScrolledClipView(clip)
    }

    /// Native smoke test on an off-screen host. No global mouse events.
    static func checkNative(ids: [String]) throws {
        let fail = HubClient.Failure(message: "原生会话滚动区域无法挂接或定位。")
        let host = FloatingPanel(name: "AgentHub scroll check")
        defer { host.close() }
        let hub = HubState(muted: true)
        hub.open(.list)
        let view = NSScrollView(frame: NSRect(x: 0, y: 0, width: 360, height: 250))
        let document = NSView(frame: NSRect(x: 0, y: 0, width: 360, height: 1_200))
        view.documentView = document
        host.contentView = view
        host.setContentSize(NSSize(width: 360, height: 250))
        let probe = ListScrollProbe(frame: .zero)
        let order = SessionOrder()
        document.addSubview(probe)
        probe.configure(hub: hub, order: order, ids: ids)
        view.layoutSubtreeIfNeeded()
        guard host.listScroll === probe else { throw fail }
        for y: CGFloat in [120, 189, 220, 157, 20] {
            probe.move(view, to: y)
            guard abs(view.contentView.bounds.minY - y) < 1 else { throw fail }
        }
        probe.detach()
        guard host.listScroll == nil, !hub.listScrolling else { throw fail }
    }

    func handle(_ event: NSEvent) -> Bool {
        guard enabled, let view = scroll, view.bounds.contains(view.convert(event.locationInWindow, from: nil))
        else { return false }
        generation &+= 1
        // AppKit already supplies precise scrolling and trackpad momentum.
        guard SessionWheel.advanced, !event.hasPreciseScrollingDeltas, event.momentumPhase.isEmpty,
              event.modifierFlags.intersection([.command, .control, .option, .shift]).isEmpty,
              event.scrollingDeltaY != 0, view.documentView?.isFlipped == true,
              MotionPolicy.current(hub?.snapshot.pet) == .normal else { stopWheel(); return false }
        let limit = view.contentView.documentRect.height - view.contentView.bounds.height
        guard limit > 0 else { stopWheel(); return false }
        let now = DispatchTime.now().uptimeNanoseconds
        let delta = -event.scrollingDeltaY * 28
        if let wheel, (wheel.target - view.contentView.bounds.minY) * delta > 0 {
            move(view, to: wheel.position(at: now))
        }
        let ease = SessionWheel(from: view.contentView.bounds.minY, delta: delta,
                                limit: limit, prior: wheel, start: now)
        guard ease.from != ease.target else { stopWheel(); return true }
        wheel = ease
        if movement != nil { return true }
        let fps = max(60, min(120, view.window?.screen?.maximumFramesPerSecond ?? 60))
        let interval = UInt64(1_000_000_000 / fps)
        movement = Task { @MainActor [weak self, weak view] in
            while !Task.isCancelled {
                guard let self, let view, self.enabled, let ease = self.wheel else {
                    self?.stopWheel()
                    return
                }
                let y = ease.position(at: DispatchTime.now().uptimeNanoseconds)
                self.move(view, to: y)
                if y == ease.target { self.wheel = nil; self.movement = nil; return }
                do { try await Task.sleep(nanoseconds: interval) } catch { return }
            }
        }
        return true
    }
}
