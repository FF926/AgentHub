import AppKit
import SwiftUI

/// Only the message bubble and the pet are drag handles. Input fields and actions
/// never get swallowed by a global mouse monitor.
struct DragSurface: NSViewRepresentable {
    let click: () -> Void
    let moved: () -> Void

    func makeNSView(context: Context) -> Handle { Handle(frame: .zero) }
    func updateNSView(_ nsView: Handle, context: Context) {
        nsView.clicked = click
        nsView.moved = moved
    }

    final class Handle: NSView {
        var clicked: () -> Void = {}
        var moved: () -> Void = {}
        private var start = NSPoint.zero
        private var origin = NSPoint.zero
        private var dragged = false

        override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
        override func resetCursorRects() { addCursorRect(bounds, cursor: NSCursor.openHand) }
        override func mouseDown(with event: NSEvent) {
            start = NSEvent.mouseLocation
            origin = window?.frame.origin ?? .zero
            dragged = false
        }
        override func mouseDragged(with event: NSEvent) {
            let point = NSEvent.mouseLocation
            let dx = point.x - start.x, dy = point.y - start.y
            guard dragged || hypot(dx, dy) >= 5 else { return }
            dragged = true
            window?.setFrameOrigin(NSPoint(x: origin.x + dx, y: origin.y + dy))
        }
        override func mouseUp(with event: NSEvent) {
            if dragged { moved() } else { clicked() }
            dragged = false
        }
    }
}

@MainActor final class FloatingPanel: NSPanel {
    var handleInteractionKey: ((NSEvent) -> Bool)?
    override func sendEvent(_ event: NSEvent) {
        if event.type == .keyDown && isKeyWindow && handleInteractionKey?(event) == true { return }
        super.sendEvent(event)
    }

    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
    override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect {
        // The attached HUD reserves the menu bar's center gap explicitly.
        frameRect
    }

    convenience init(name: String) {
        self.init(contentRect: NSRect(x: 0, y: 0, width: 420, height: 49),
                  styleMask: [.borderless, .nonactivatingPanel],
                  backing: .buffered, defer: false)
        title = name
        isOpaque = false
        backgroundColor = .clear
        hasShadow = true
        isReleasedWhenClosed = false
        hidesOnDeactivate = false
        becomesKeyOnlyIfNeeded = true
        isMovableByWindowBackground = false
        isFloatingPanel = true
        animationBehavior = .none
        level = .floating
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
        isExcludedFromWindowsMenu = true
    }
}

private func confined(_ rect: NSRect, to area: NSRect) -> NSRect {
    let x = max(area.minX, min(area.maxX - rect.width, rect.minX))
    let y = max(area.minY, min(area.maxY - rect.height, rect.minY))
    return NSRect(x: x, y: y, width: rect.width, height: rect.height)
}

/// Only transform the card, leaving the pill and its drag handle fixed.
/// Hold the old window while collapsing and commit geometry once at the end.
@MainActor final class PanelMotion: ObservableObject {
    @Published private(set) var moving = false
    @Published private(set) var revealed = true
    private var target: Bool?
    private var movement: Task<Void, Never>?
    var holdingFrame: Bool { moving && target == false }

    func settle(_ expanded: Bool) {
        movement?.cancel()
        movement = nil
        target = expanded
        if moving { moving = false }
        if revealed != expanded { revealed = expanded }
    }

    func update(expanded: Bool, animated: Bool, onSettled: @escaping () -> Void) {
        guard animated, target != nil else { settle(expanded); return }
        guard expanded != target else { return }
        movement?.cancel()
        target = expanded
        moving = true
        movement = Task { @MainActor [weak self] in
            // Let the hosting view mount the hidden card in the new frame.
            if expanded {
                do { try await Task.sleep(nanoseconds: 16_000_000) } catch { return }
            }
            guard !Task.isCancelled else { return }
            let curve: Animation = expanded
                ? .spring(response: 0.23, dampingFraction: 0.76, blendDuration: 0)
                : .easeOut(duration: 0.14)
            withAnimation(curve) { self?.revealed = expanded }
            do { try await Task.sleep(nanoseconds: expanded ? 265_000_000 : 145_000_000) }
            catch { return }
            guard !Task.isCancelled, let self else { return }
            self.moving = false
            self.movement = nil
            onSettled()
        }
    }
}

@MainActor final class Windows {
    private let hub: HubState
    private let panel = FloatingPanel(name: "AgentHub")
    private let motion = PanelMotion()
    private let player = PetPlayer()
    private var companion: FloatingPanel?
    private var preferredScreen: NSScreen?
    private var freeTopCenter: NSPoint?
    private var petPosition: NSPoint?
    private var displayAsleep = false
    private var asleep: Bool { displayAsleep || NSApp.isHidden }
    var onChange: () -> Void = {}

    init(_ hub: HubState) {
        self.hub = hub
        let view = NSHostingView(rootView: HUD(hub: hub, motion: motion))
        view.sizingOptions = []
        panel.contentView = view
        hub.layout = { [weak self] in self?.place() }
        hub.moveHUD = { [weak self] pet in self?.didDrag(pet: pet) }
        hub.activateEditor = { [weak self] in self?.panel.makeKeyAndOrderFront(nil) }
        hub.resignEditor = { [weak self] in
            guard let panel = self?.panel, panel.isKeyWindow else { return }
            panel.makeFirstResponder(nil)
            panel.resignKey()
        }
        panel.handleInteractionKey = { [weak self] event in
            guard let self, event.modifierFlags.intersection([.shift, .command, .option, .control]).isEmpty else { return false }
            let editor = self.panel.firstResponder as? NSTextView
            guard editor?.hasMarkedText() != true else { return false }
            if self.motion.moving && editor?.isEditable != true { return true }
            let number = Int(event.charactersIgnoringModifiers ?? "")
            return self.hub.interactionKey(code: event.keyCode, number: number,
                                           editing: editor?.isEditable == true, repeated: event.isARepeat)
        }
    }

    private func didDrag(pet: Bool) {
        let mouse = NSEvent.mouseLocation
        if pet {
            petPosition = companion?.frame.origin
            placePet()
            return
        }
        let screen = NSScreen.screens.first(where: { $0.frame.contains(mouse) }) ?? panel.screen ?? NSScreen.main
        guard let screen else { return }
        preferredScreen = screen
        motion.settle(hub.expanded)
        let bounds = screen.visibleFrame
        freeTopCenter = NSPoint(x: panel.frame.midX, y: panel.frame.maxY)
        if mouse.y > bounds.maxY - 20 { hub.setPlacement(.top) }
        else if mouse.x < bounds.minX + 26 { hub.setPlacement(.left) }
        else if mouse.x > bounds.maxX - 26 { hub.setPlacement(.right) }
        else { hub.setPlacement(.floating) }
    }

    func screensChanged() {
        motion.settle(hub.expanded)
        preferredScreen = panel.screen ?? NSScreen.main
        place()
    }
    func sleep(_ value: Bool) {
        displayAsleep = value
        visibilityChanged()
    }

    func visibilityChanged() {
        hub.panelAsleep = asleep
        if asleep {
            motion.settle(hub.expanded)
            player.stop()
            panel.orderOut(nil)
            companion?.orderOut(nil)
        } else { screensChanged() }
    }

    func place() {
        onChange()
        guard !asleep, let screen = preferredScreen ?? NSScreen.main ?? NSScreen.screens.first else { return }
        preferredScreen = screen
        let visible = screen.visibleFrame
        let vertical = hub.placement.vertical, top = hub.placement == .top
        let margin: CGFloat = 7
        let available = visible.width - (vertical ? 136 : 18)
        var width = min(available, 478)
        var desired: CGFloat = 492
        switch hub.page {
        case .interaction(let key):
            width = min(available, 560)
            desired = hub.snapshot.find(key)?.interactionHeight(width: width) ?? 225
        case .list:
            let count = hub.filter == 1 ? hub.snapshot.pending :
                hub.filter == 2 ? hub.snapshot.running : hub.snapshot.sessions.count
            desired = count == 0 ? 338 : min(510, 89 + CGFloat(min(count, 4)) * 105)
        case .detail(let key):
            if let item = hub.snapshot.find(key) {
                let user = item.lastUser ?? "", assistant = item.lastAssistant ?? ""
                if item.externalAgy || item.originalDesktop || item.history?.isEmpty == false || item.historyLoading == true {
                    desired = 550
                } else if user.isEmpty, assistant.isEmpty, !item.pending, item.detail.count < 100 {
                    desired = (item.readonly && !item.canVerify && !item.verifying) ? 386 : 438
                } else { desired = 512 }
            }
        case .settings: desired = hub.snapshot.demo ? 436 : 534
        case .start: desired = 410
        case .usage: break
        }
        if !hub.message.isEmpty || !hub.snapshot.notice.isEmpty {
            desired = min(550, desired + 50)
        }
        let height = min(max(240, visible.height - 88), desired)
        if hub.panelWidth != width { hub.panelWidth = width }
        if hub.cardHeight != height { hub.cardHeight = height }

        // Keep the pill centered and stationary when a tooltip appears. The
        // transparent window is otherwise no larger than its interactive views.
        let peeking = hub.preview != nil
        var target: NSRect
        if vertical {
            let extra: CGFloat = hub.expanded ? width + 6 : (peeking ? 282 : 0)
            let w = 112 + extra
            let h = hub.expanded ? max(hub.stripHeight, height) : hub.stripHeight
            let x = hub.placement == .left ? visible.minX + margin : visible.maxX - w - margin
            target = NSRect(x: x, y: visible.midY - h / 2, width: w, height: h)
        } else {
            let w = hub.expanded ? width : max(hub.stripWidth, peeking ? 282 : 0)
            let h: CGFloat = 52 + (hub.expanded ? height + 4 : (peeking ? 35 : 0))
            let safeTop = min(visible.maxY, screen.frame.maxY - screen.safeAreaInsets.top) - 4
            let topCenter = NSPoint(x: visible.midX, y: safeTop)
            let anchor = top ? topCenter : (freeTopCenter ?? NSPoint(x: visible.midX, y: safeTop - 48))
            let rect = NSRect(x: anchor.x - w / 2, y: anchor.y - h, width: w, height: h)
            target = confined(rect, to: visible.insetBy(dx: 4, dy: 4))
        }
        let level: NSWindow.Level = .floating
        if panel.level != level { panel.level = level }
        motion.update(expanded: hub.expanded,
                      animated: panel.isVisible && MotionPolicy.current(hub.snapshot.pet) == .normal) {
            [weak self] in self?.place()
        }
        if !motion.holdingFrame && panel.frame != target.integral {
            panel.setFrame(target.integral, display: true)
        }
        if !panel.isVisible { panel.orderFrontRegardless() }
        placePet()
    }

    private func placePet() {
        guard hub.pet && !asleep, let status = hub.snapshot.pet else {
            player.stop()
            companion?.orderOut(nil)
            companion = nil
            return
        }
        player.update(status, policy: .current(status), muted: hub.muted)
        if companion == nil {
            let pet = FloatingPanel(name: "AgentHub 桌宠")
            let view = NSHostingView(rootView: Companion(hub: hub, player: player))
            view.sizingOptions = []
            pet.contentView = view
            companion = pet
        }
        guard let pet = companion else { return }
        let chosen = petPosition.flatMap { point in NSScreen.screens.first { $0.frame.contains(point) } }
        guard let screen = chosen ?? preferredScreen ?? NSScreen.main else { return }
        let area = screen.visibleFrame
        let anchor = petPosition ?? NSPoint(x: area.maxX - 150, y: area.minY + 42)
        let rect = confined(NSRect(origin: anchor, size: NSSize(width: 102, height: 102)), to: area)
        if pet.frame != rect.integral { pet.setFrame(rect.integral, display: true) }
        if !pet.isVisible { pet.orderFrontRegardless() }
    }
}
