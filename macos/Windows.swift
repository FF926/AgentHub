import AppKit
import SwiftUI

/// Only the small logo and the pet are drag handles. Input fields and actions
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

@MainActor final class Windows {
    private let hub: HubState
    private let panel = FloatingPanel(name: "AgentHub")
    private var companion: FloatingPanel?
    private var preferredScreen: NSScreen?
    private var freeTopCenter: NSPoint?
    private var petPosition: NSPoint?
    private var asleep = false
    var onChange: () -> Void = {}

    init(_ hub: HubState) {
        self.hub = hub
        let view = NSHostingView(rootView: HUD(hub: hub))
        view.sizingOptions = []
        panel.contentView = view
        hub.layout = { [weak self] in self?.place() }
        hub.moveHUD = { [weak self] pet in self?.didDrag(pet: pet) }
        hub.activateEditor = { [weak self] in self?.panel.makeKeyAndOrderFront(nil) }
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
        let bounds = screen.visibleFrame
        freeTopCenter = NSPoint(x: panel.frame.midX, y: panel.frame.maxY)
        if mouse.y > bounds.maxY - 20 { hub.setPlacement(.top) }
        else if mouse.x < bounds.minX + 26 { hub.setPlacement(.left) }
        else if mouse.x > bounds.maxX - 26 { hub.setPlacement(.right) }
        else { hub.setPlacement(.floating) }
    }

    func screensChanged() {
        preferredScreen = panel.screen ?? NSScreen.main
        place()
    }
    func sleep(_ value: Bool) {
        asleep = value
        if value {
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
        let margin: CGFloat = top ? 0 : 9
        let available = visible.width - (vertical ? 128 : 18)
        var gap: CGFloat = 0
        if top && screen.safeAreaInsets.top > 0 {
            let camera = (screen.auxiliaryTopRightArea?.minX ?? screen.frame.midX + 88)
                - (screen.auxiliaryTopLeftArea?.maxX ?? screen.frame.midX - 88)
            gap = max(156, camera + 12)
        }
        let width = min(available, max(564, gap + 504))
        var desired: CGFloat = 510
        if hub.page == .list {
            let count = hub.filter == 1 ? hub.snapshot.pending :
                hub.filter == 2 ? hub.snapshot.running : hub.snapshot.sessions.count
            if count == 0 { desired = 342 }
            if count == 1 { desired = 243 }
            if count == 2 { desired = 370 }
            if !hub.message.isEmpty || !hub.snapshot.notice.isEmpty {
                desired = min(510, desired + 52)
            }
        }
        let height = min(max(200, visible.height - 90), desired)
        if hub.cameraGap != gap { hub.cameraGap = gap }
        if hub.panelWidth != width { hub.panelWidth = width }
        if hub.cardHeight != height { hub.cardHeight = height }

        var target: NSRect
        switch hub.placement {
        case .top:
            let h = 45 + (hub.expanded ? height : 0)
            target = NSRect(x: screen.frame.midX - width / 2, y: screen.frame.maxY - h, width: width, height: h)
        case .left, .right:
            let w = hub.expanded ? 111 + width : 51
            let h = hub.expanded ? max(296, height) : 368
            let x = hub.placement == .left ? visible.minX + margin : visible.maxX - w - margin
            target = NSRect(x: x, y: visible.midY - h / 2, width: w, height: h)
        case .floating:
            let w = hub.expanded ? width : min(width, 490)
            let h: CGFloat = hub.expanded ? 58 + height : 49
            let anchor = freeTopCenter ?? NSPoint(x: visible.midX, y: visible.maxY - 40)
            let rect = NSRect(x: anchor.x - w / 2, y: anchor.y - h, width: w, height: h)
            target = confined(rect, to: visible.insetBy(dx: 4, dy: 4))
        }
        let level: NSWindow.Level = top ? .statusBar : .floating
        if panel.level != level { panel.level = level }
        if panel.frame != target.integral { panel.setFrame(target.integral, display: true) }
        if !panel.isVisible { panel.orderFrontRegardless() }
        placePet()
    }

    private func placePet() {
        guard hub.pet && !asleep else {
            companion?.orderOut(nil)
            companion = nil
            return
        }
        if companion == nil {
            let pet = FloatingPanel(name: "AgentHub 桌宠")
            let view = NSHostingView(rootView: Companion(hub: hub))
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
