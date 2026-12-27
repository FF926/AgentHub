import AppKit
import SwiftUI

/// Status, agent icons, the inbox and the pet are drag handles. Input fields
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
        private var pressAction: (() -> Void)?

        override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
        override func resetCursorRects() { addCursorRect(bounds, cursor: NSCursor.openHand) }
        override func mouseDown(with event: NSEvent) {
            pressAction = clicked
            start = NSEvent.mouseLocation
            origin = window?.frame.origin ?? .zero
        }
        override func mouseDragged(with event: NSEvent) {
            let point = NSEvent.mouseLocation
            guard pressAction != nil, hypot(point.x - start.x, point.y - start.y) >= 5,
                  let panel = window as? FloatingPanel else { return }
            pressAction = nil
            panel.beginDrag(start: start, origin: origin, moved: moved)
            panel.trackDrag(to: point)
        }
        override func mouseUp(with event: NSEvent) {
            let action = pressAction
            pressAction = nil
            action?()
        }
    }
}

/// A first mouse down in an inactive panel must reach the actual control.
@MainActor final class HUDHost<Content: View>: NSHostingView<Content> {
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    var acceptsScreenPoint: ((CGPoint) -> Bool)?
    override func hitTest(_ point: NSPoint) -> NSView? {
        if let acceptsScreenPoint, let window {
            let local = superview?.convert(point, to: nil) ?? point
            guard acceptsScreenPoint(window.convertPoint(toScreen: local)) else { return nil }
        }
        return super.hitTest(point)
    }

    func usePanelGeometry() {
        sizingOptions = []
        // TopBand has already reserved the camera housing. Insetting a
        // second time here would push the strip down from the physical lip.
        if #available(macOS 13.3, *) { safeAreaRegions = [] }
    }
}

@MainActor final class FloatingPanel: NSPanel {
    /// Resize and lay out the transparent surface as one non-animated update.
    /// Only SwiftUI animates the attached card. Avoid ordering a new panel in
    /// front with its initial (420 × 49) backing store and then resizing it.
    func present(_ rect: NSRect, on screen: NSScreen) {
        let scale = max(screen.backingScaleFactor, 1)
        let target = aligned(rect, scale: scale)
        let resize = frame != target
        guard resize || !isVisible else { return }
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0
            context.allowsImplicitAnimation = false
            if resize { setFrame(target, display: false, animate: false) }
            contentView?.layoutSubtreeIfNeeded()
            // Flush the final layout and window background together, never
            // displaying the intermediate, transparent size of the host.
            if resize { contentView?.needsDisplay = true }
            displayIfNeeded()
            if !isVisible { orderFrontRegardless() }
        }
    }


    // A session button can disappear during a refresh. Once the threshold
    // is crossed the window owns the gesture, including its release callback.
    private struct Drag {
        let start, origin: NSPoint
        let moved: () -> Void
    }
    private var drag: Drag?
    private var releaseWatch: Task<Void, Never>?
    var draggingHUD: Bool { drag != nil }
    var onDragBegan: ((NSPoint) -> Void)?
    var onDragCancelled: (() -> Void)?

    func beginDrag(start: NSPoint, origin: NSPoint, moved: @escaping () -> Void) {
        guard drag == nil else { return }
        drag = Drag(start: start, origin: origin, moved: moved)
        onDragBegan?(start)
        // AppKit may divert mouseUp to a modal event loop or another app.
        releaseWatch = Task { @MainActor [weak self] in
            while !Task.isCancelled {
                do { try await Task.sleep(nanoseconds: 100_000_000) }
                catch { return }
                guard let self, self.draggingHUD, !Task.isCancelled else { return }
                if NSEvent.pressedMouseButtons & 1 == 0 {
                    self.endDrag()
                    return
                }
            }
        }
    }

    func trackDrag(to point: NSPoint) {
        guard let drag else { return }
        var target = NSPoint(x: drag.origin.x + point.x - drag.start.x,
                             y: drag.origin.y + point.y - drag.start.y)
        if let display = NSScreen.screens.first(where: { $0.frame.contains(point) }) ?? screen {
            let safe = display.visibleFrame.insetBy(dx: 8, dy: 8)
            target.x = max(safe.minX - frame.width * 0.4, min(safe.maxX - frame.width * 0.6, target.x))
            target.y = max(safe.minY, min(safe.maxY - min(frame.height, 52), target.y))
        }
        setFrameOrigin(target)
    }

    func endDrag(cancelled: Bool = false) {
        guard let active = drag else { return }
        drag = nil
        releaseWatch?.cancel()
        releaseWatch = nil
        if cancelled {
            setFrameOrigin(active.origin)
            onDragCancelled?()
        } else {
            active.moved()
        }
    }

    var handleInteractionKey: ((NSEvent) -> Bool)?
    weak var listScroll: ListScrollProbe?
    override func sendEvent(_ event: NSEvent) {
        if draggingHUD {
            switch event.type {
            case .leftMouseDragged: trackDrag(to: NSEvent.mouseLocation); return
            case .leftMouseUp:
                super.sendEvent(event)
                endDrag()
                return
            case .keyDown where event.keyCode == 53: endDrag(cancelled: true); return
            case .leftMouseDown: endDrag(cancelled: true)
            default: break
            }
        }
        if event.type == .scrollWheel && listScroll?.handle(event) == true { return }
        if event.type == .leftMouseDown || event.type == .rightMouseDown { listScroll?.stopWheel() }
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
        // Pure Flat Zero Shadow: unconditionally disable AppKit window shadow.
        hasShadow = false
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

/// Use the screen's backing grid, preserving logical size on Retina.
func aligned(_ rect: NSRect, scale: CGFloat) -> NSRect {
    func snap(_ value: CGFloat) -> CGFloat { (value * scale).rounded() / scale }
    return NSRect(x: snap(rect.minX), y: snap(rect.minY),
                  width: snap(rect.width), height: snap(rect.height))
}

private func confined(_ rect: NSRect, to area: NSRect) -> NSRect {
    let x = max(area.minX, min(area.maxX - rect.width, rect.minX))
    let y = max(area.minY, min(area.maxY - rect.height, rect.minY))
    return NSRect(x: x, y: y, width: rect.width, height: rect.height)
}

/// Critically damped dual-axis liquid spring engine (`stiffness = 175`, `damping = 1.00`,
/// `leadExpand = 28ms`, `leadCollapse = 32ms`, `< 0.02pt` float settle with zero `.rounded()` jump).
struct LiquidSpring {
    static let stiffness: Double = 175.0
    static let damping: Double = 1.00
    static let leadExpand: TimeInterval = 0.028
    static let leadCollapse: TimeInterval = 0.032
    static let settlePosEps: Double = 0.02
    static let settleVelEps: Double = 0.08

    var value: Double
    var velocity: Double = 0
    var target: Double

    mutating func step(dt rawDt: TimeInterval, boost: Double = 1.0, axisScale: Double = 1.0) -> Bool {
        let dt = min(0.032, max(0, rawDt))
        let hdt = dt * 0.5
        let k = Self.stiffness * axisScale * boost
        let d = 2.0 * Self.damping * sqrt(k)
        for _ in 0..<2 {
            velocity += (-k * (value - target) - d * velocity) * hdt
            value += velocity * hdt
        }
        if abs(target - value) < Self.settlePosEps && abs(velocity) < Self.settleVelEps {
            // Lock directly to exact floating-point target (never `.rounded()` on settle).
            value = target
            velocity = 0
            return true
        }
        return false
    }

    /// Analytic critical damping keeps both axes in sync across 60/120 Hz
    /// displays. Normalize the short tail so the AppKit frame lands exactly.
    static func response(at elapsed: TimeInterval, duration: TimeInterval,
                         expanded: Bool, verticalAxis: Bool) -> CGFloat {
        guard elapsed > 0 else { return 0 }
        guard elapsed < duration else { return 1 }
        let omega = sqrt(stiffness * (verticalAxis ? 0.90 : 1) * (expanded ? 1 : 1.15))
        func sample(_ t: TimeInterval) -> Double {
            let x = omega * t
            return 1 - (1 + x) * exp(-x)
        }
        return CGFloat(min(1, max(0, sample(elapsed) / max(1e-12, sample(duration)))))
    }

    static func meniscusBow(velocity: Double, expanded: Bool) -> CGFloat {
        let bowGate = smoothstep(8.0, 70.0, abs(velocity))
        var raw = min(8.0, max(-3.0, velocity * 0.014 * bowGate))
        if damping >= 0.96 && expanded && raw < 0 { raw = 0 }
        return CGFloat(raw)
    }
}

/// Watertight 6-form shell clip driven by the exact same `FluidShellShape` contour
/// as the OLED background fill and 3-layer silk rim.
/// - `top` / `notch`: expands downward from top edge
/// - `bottom`: expands upward from bottom edge
/// - `left` / `right`: expands horizontally from docked edge
/// - `floating`: expands **symmetrically outward from center** on both axes
struct PanelReveal: Shape {
    let placement: Placement
    var progress: CGFloat
    var crossProgress: CGFloat = 1
    var meniscusBow: CGFloat = 0
    // Compact bar bounds in the expanded view's coordinates, including ears.
    var notch: CGRect? = nil
    var strip: CGRect? = nil
    var edgeForm: ShellForm? = nil

    var animatableData: AnimatablePair<CGFloat, AnimatablePair<CGFloat, CGFloat>> {
        get { AnimatablePair(progress, AnimatablePair(crossProgress, meniscusBow)) }
        set {
            progress = newValue.first
            crossProgress = newValue.second.first
            meniscusBow = newValue.second.second
        }
    }

    func visible(in rect: CGRect) -> CGRect {
        let amount = min(1, max(0, progress))
        let cross = min(1, max(0, crossProgress))
        if let notch {
            let ear = TopBand.shoulder(notch.height)
            let start = notch.insetBy(dx: ear, dy: 0)
            let end = rect.insetBy(dx: ear, dy: 0)
            let dx = start.minX * (1 - cross) + ear * cross
            return CGRect(x: rect.minX + dx, y: rect.minY,
                          width: start.width * (1 - cross) + end.width * cross,
                          height: start.height * (1 - amount) + end.height * amount)
        }
        if let strip, let edgeForm {
            let start = strip.offsetBy(dx: rect.minX, dy: rect.minY)
            let x = edgeForm.isVertical ? amount : cross
            let y = edgeForm.isVertical ? cross : amount
            let frame = CGRect(x: start.minX + (rect.minX - start.minX) * x,
                               y: start.minY + (rect.minY - start.minY) * y,
                               width: start.width + (rect.width - start.width) * x,
                               height: start.height + (rect.height - start.height) * y)
            return edgeForm.bodyRect(in: frame)
        }
        var area = rect
        let minimum = StripMetrics.dial + 2 * StripMetrics.inset
        if placement.vertical {
            let height = min(minimum, rect.height)
            area.size.height = height + (rect.height - height) * cross
            area.origin.y = rect.midY - area.height * 0.5
        } else {
            let width = min(minimum, rect.width)
            area.size.width = width + (rect.width - width) * cross
            area.origin.x = rect.midX - area.width * 0.5
        }
        switch placement {
        case .left:
            area.size.width = rect.width * amount
        case .right:
            area.size.width = rect.width * amount
            area.origin.x = rect.maxX - area.width
        case .bottom:
            area.size.height = rect.height * amount
            area.origin.y = rect.maxY - area.height
        case .floating:
            area.size.height = rect.height * amount
            area.origin.y = rect.midY - area.height * 0.5
        case .top:
            area.size.height = rect.height * amount
        }
        return area
    }

    func shell(in rect: CGRect) -> FluidShellShape {
        if let notch {
            return TopBand.contour(height: notch.height, expansion: min(1, max(0, crossProgress)), bow: meniscusBow)
        }
        if let edgeForm {
            var shape = edgeForm.stripShell
            shape.cornerR += (24 - edgeForm.stripCorner) * min(1, max(0, crossProgress))
            shape.meniscusBow = meniscusBow
            return shape
        }
        let form = ShellForm.from(placement: placement, hasNotch: false)
        let r: CGFloat = min(24, min(rect.width, rect.height) * 0.5)
        return FluidShellShape(form: form, earR: 0, cornerR: r, meniscusBow: meniscusBow)
    }

    // A long labelled strip can extend past a card's sides, and a floating
    // strip may be off centre when the card clamps to a screen margin.
    func fillSize(card: CGSize, visible: CGRect) -> CGSize {
        guard let edgeForm else { return card }
        let outer = edgeForm.outerSize(for: visible.size)
        return CGSize(width: max(card.width, outer.width + 2 * abs(visible.midX - card.width / 2)),
                      height: max(card.height, outer.height + 2 * abs(visible.midY - card.height / 2)))
    }

    func path(in rect: CGRect) -> Path {
        let area = visible(in: rect)
        guard !area.isEmpty else { return Path() }
        return shell(in: area).path(in: area)
    }
}

enum PanelCurve { case edge, cross, content }

struct PanelTravel {
    let from: CGFloat
    let expanded: Bool
    var start: TimeInterval? = nil
    var contentFrom: CGFloat? = nil
    var crossFrom: CGFloat? = nil
    var sideDocked = false
    var end: CGFloat { expanded ? 1 : 0 }

    private var distance: Double {
        Double(max(abs(end - from), abs(end - (contentFrom ?? from)), abs(end - (crossFrom ?? from))))
    }
    var moving: Bool { distance > 0 }
    var duration: TimeInterval { (expanded ? 0.480 : 0.425) * sqrt(distance) }

    func position(at now: TimeInterval, layer: PanelCurve = .edge) -> CGFloat {
        let initial: CGFloat
        switch layer {
        case .edge: initial = from
        case .cross: initial = crossFrom ?? from
        case .content: initial = contentFrom ?? from
        }
        guard moving, let start, now > start else { return initial }
        let elapsed = now - start
        guard elapsed < duration else { return end }
        let lead = expanded ? LiquidSpring.leadExpand : LiquidSpring.leadCollapse
        let delayed = expanded ? layer == .edge : layer == .cross
        let delay = delayed ? min(lead, duration * 0.25) : 0
        let vertical = layer == .cross ? sideDocked : !sideDocked
        let amount = LiquidSpring.response(at: elapsed - delay, duration: duration - delay,
                                           expanded: expanded, verticalAxis: vertical)
        return initial + (end - initial) * amount
    }

    func retarget(_ opening: Bool, at now: TimeInterval) -> PanelTravel {
        PanelTravel(from: position(at: now), expanded: opening,
                    contentFrom: position(at: now, layer: .content),
                    crossFrom: position(at: now, layer: .cross), sideDocked: sideDocked)
    }
}

/// A page switch can be interrupted by a second selection or a history
/// load. Work in display coordinates to preserve the top or rail anchor.
struct PanelGlide {
    static let duration: TimeInterval = 0.420
    let from: CGRect
    let target: CGRect
    let start: TimeInterval

    func rect(at now: TimeInterval) -> CGRect {
        let elapsed = now - start
        if elapsed <= 0 { return from }
        if elapsed >= Self.duration { return target }
        let x = LiquidSpring.response(at: elapsed, duration: Self.duration, expanded: true, verticalAxis: false)
        let y = LiquidSpring.response(at: elapsed, duration: Self.duration, expanded: true, verticalAxis: true)
        return CGRect(x: from.minX + (target.minX - from.minX) * x,
                      y: from.minY + (target.minY - from.minY) * y,
                      width: from.width + (target.width - from.width) * x,
                      height: from.height + (target.height - from.height) * y)
    }
}

/// The moving edge catches a short highlight and a fade over the last
/// lines of text. Both layers disappear completely once the panel stops.
private struct MovingPanelEdge: View {
    let placement: Placement
    let area: CGRect
    let tint: Color
    let strength: Double

    private var anchor: CGPoint {
        switch placement {
        case .top, .floating: return CGPoint(x: area.midX, y: area.maxY - 40)
        case .bottom: return CGPoint(x: area.midX, y: area.minY + 40)
        case .left: return CGPoint(x: area.maxX - 40, y: area.midY)
        case .right: return CGPoint(x: area.minX + 40, y: area.midY)
        }
    }
    private var rotation: Angle {
        switch placement {
        case .left: return .degrees(-90)
        case .right: return .degrees(90)
        case .bottom: return .degrees(180)
        default: return .zero
        }
    }
    var body: some View {
        ZStack(alignment: .bottom) {
            EllipticalGradient(colors: [tint, tint.opacity(0)], center: UnitPoint(x: 0.5, y: 0.6),
                               startRadiusFraction: 0, endRadiusFraction: 0.46)
                .opacity(strength * 0.24).blendMode(.screen)
            LinearGradient(colors: [Color.clear, HubTheme.oled.backdrop], startPoint: .top, endPoint: .bottom)
                .frame(height: 58).opacity(strength * 0.88)
        }
        .frame(width: placement.vertical ? area.height : area.width, height: 80)
        .rotationEffect(rotation)
        .position(anchor)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

/// Keep the editor and scroll view mounted. Watertight `FluidShellShape` clipping
/// + velocity-gated meniscus bow + 3-layer silk rim + reverse siphon fade (zero text scaling).
struct PanelPresentation: ViewModifier {
    @AppStorage("contrastBorder") private var contrastBorder = false
    @AppStorage("stripAlpha") private var stripAlpha = 1.0
    @Environment(\.materialAlpha) private var cardAlpha
    let travel: PanelTravel
    let placement: Placement
    let size: CGSize
    let glide: PanelGlide?
    let notch: CGRect?
    let strip: CGRect?
    let edgeForm: ShellForm?
    let theme: HubTheme
    @ObservedObject var rimController: RimFlowController

    func body(content: Content) -> some View {
        TimelineView(.animation(paused: !travel.moving && glide == nil && !rimController.active)) { _ in
            let now = ProcessInfo.processInfo.systemUptime
            let progress = travel.position(at: now)
            let crossProgress = travel.position(at: now, layer: .cross)
            let dtSample: TimeInterval = 0.008
            let span = Double(placement.vertical ? size.width : size.height)
            let target = glide?.target ?? CGRect(origin: .zero, size: size)
            let card = glide?.rect(at: now) ?? target
            let next = glide?.rect(at: now + dtSample) ?? card
            let change = placement.vertical ? next.width - card.width : next.height - card.height
            let velocity = travel.moving
                ? Double(travel.position(at: now + dtSample) - progress) / dtSample * span
                : Double(change) / dtSample
            let bow = LiquidSpring.meniscusBow(velocity: velocity, expanded: travel.expanded)
            let strength = smoothstep(0, 150, abs(velocity)) * (1 - abs(Double(progress) - 0.5) * 1.15)
            let shift = 10 * (1 - travel.position(at: now, layer: .content))
            let siphonOpacity = min(1, Double(progress) * (travel.expanded ? 2.1 : 1.2))
            let clip = PanelReveal(placement: placement, progress: progress,
                                   crossProgress: crossProgress, meniscusBow: bow,
                                   notch: notch, strip: strip, edgeForm: edgeForm)
            let liveArea = clip.visible(in: CGRect(origin: .zero, size: card.size))
            let shell = clip.shell(in: liveArea)
            let fill = clip.fillSize(card: card.size, visible: liveArea)
            content
                .opacity(siphonOpacity)
                .offset(x: placement == .left ? -shift : placement == .right ? shift : 0,
                        y: placement.vertical ? 0 : (placement == .bottom || notch != nil ? shift : -shift))
                .padding(.top, notch?.height ?? 0)
                .padding(.horizontal, notch.map { TopBand.shoulder($0.height) } ?? 0)
                .padding(edgeForm?.shoulderAxis ?? .horizontal, edgeForm?.shoulder ?? 0)
                .frame(width: card.width, height: card.height)
                .background {
                    // The camera and the entire panel share one opaque black
                    // fill. Other placements blend the two user opacities.
                    if notch != nil {
                        Color.black
                    } else {
                        HubSurface(theme: theme)
                            .frame(width: fill.width, height: fill.height)
                            .environment(\.materialAlpha, stripAlpha + (cardAlpha - stripAlpha) * Double(progress))
                    }
                }
                .overlay {
                    if strength > 0 && !liveArea.isEmpty && rimController.active {
                        MovingPanelEdge(placement: placement, area: liveArea,
                                        tint: rimController.state.palette.highlight, strength: strength)
                    }
                }
                .clipShape(clip)
                .overlay {
                    if contrastBorder {
                        ExposedRim(shell: shell, drawRect: liveArea)
                            .stroke(Color.white.opacity(0.24), lineWidth: 1).allowsHitTesting(false)
                    }
                    SilkRimView(controller: rimController, shell: shell, drawRect: liveArea, panelTime: now)
                }
                .offset(x: card.midX - target.midX, y: target.midY - card.midY)
        }
    }
}

@MainActor final class PanelMotion: ObservableObject {
    @Published private(set) var travel: PanelTravel
    @Published private(set) var layout: HUDLayout?
    @Published private(set) var glide: PanelGlide?
    private var completion: Task<Void, Never>?
    private var hasEndpoint = false
    private(set) var closingPage: Page?
    private var movement: Task<Void, Never>?
    var moving: Bool { travel.moving }
    var revealed: Bool { travel.expanded }
    var holdingFrame: Bool { moving && !revealed }

    init(expanded: Bool = false) {
        travel = PanelTravel(from: expanded ? 1 : 0, expanded: expanded)
    }

    private func cancelGlide() {
        completion?.cancel()
        completion = nil
        if glide != nil { glide = nil }
    }

    func present(_ target: HUDLayout, animated: Bool, at now: TimeInterval,
                 onResize: (RimFlowMode) -> Void = { _ in },
                 onSettled: @escaping () -> Void) {
        defer { hasEndpoint = true }
        var next = target
        // Carry the compact contour into the reveal, including a partially
        // grown rail. A second snapshot must not replace it mid-flight.
        if animated, moving, revealed, hasEndpoint, target.card != nil,
           let prior = layout, prior.notched == target.notched, prior.edgeForm == target.edgeForm {
            let source = prior.card == nil ? (glide?.rect(at: now) ?? prior.bar) : prior.bar
            next = HUDLayout(bar: source, card: target.card, notched: target.notched,
                             edgeForm: target.edgeForm)
        }
        // At the end of a collapse, glide any pending strip change from
        // the compact endpoint that the closing animation actually reached.
        if !revealed, layout?.card != nil { cancelGlide() }
        if animated, hasEndpoint, let prior = layout,
           prior.notched == target.notched, prior.edgeForm == target.edgeForm,
           (!revealed || prior.card != nil), (target.card != nil) == revealed {
            let old = revealed ? (prior.card ?? prior.bar) : prior.bar
            let destination = target.card ?? target.bar
            if old != destination {
                // Reserve both endpoints while the visible contour moves.
                // Repeated refreshes leave a running animation untouched.
                let current = glide?.rect(at: now) ?? old
                cancelGlide()
                if current != destination {
                    glide = PanelGlide(from: current, target: destination, start: now)
                    if current.size != destination.size && !moving {
                        onResize(destination.width * destination.height >= current.width * current.height ? .expand : .collapse)
                    }
                    completion = Task { @MainActor [weak self] in
                        do { try await Task.sleep(nanoseconds: UInt64(PanelGlide.duration * 1e9)) }
                        catch { return }
                        guard let self, !Task.isCancelled else { return }
                        self.completion = nil
                        self.glide = nil
                        onSettled()
                    }
                }
            }
            next.reservedFrame = glide?.from.integral
        } else {
            cancelGlide()
        }
        if layout != next { layout = next }
    }

    func visibleLayout(at now: TimeInterval) -> HUDLayout? {
        guard let layout, layout.card == nil, let glide else { return layout }
        return HUDLayout(bar: glide.rect(at: now), card: nil, notched: layout.notched,
                         edgeForm: layout.edgeForm, reservedFrame: layout.frame)
    }

    func settle(_ expanded: Bool) {
        cancelGlide()
        hasEndpoint = false
        movement?.cancel()
        movement = nil
        closingPage = nil
        if moving || revealed != expanded {
            travel = PanelTravel(from: expanded ? 1 : 0, expanded: expanded)
        }
    }

    func update(expanded: Bool, animated: Bool, page: Page = .list, sideDocked: Bool = false,
                onSettled: @escaping () -> Void) {
        guard animated else { settle(expanded); return }
        guard expanded != revealed else { return }
        var next = travel.retarget(expanded, at: ProcessInfo.processInfo.systemUptime)
        next.sideDocked = sideDocked
        // A reversal before the first frame has nothing left to animate.
        guard next.moving else { settle(expanded); return }
        movement?.cancel()
        // Submission resets hub.page immediately. Keep the outgoing route
        // until the panel is hidden; never delay the actual state change.
        closingPage = expanded ? nil : page
        travel = next
        movement = Task { @MainActor [weak self] in
            // The synchronous layout in present() has mounted the card at
            // its initial position. Start on the next main-actor turn.
            guard !Task.isCancelled else { return }
            self?.travel.start = ProcessInfo.processInfo.systemUptime
            do { try await Task.sleep(nanoseconds: UInt64(next.duration * 1e9)) }
            catch { return }
            guard !Task.isCancelled, let self else { return }
            self.closingPage = nil
            self.travel = PanelTravel(from: next.end, expanded: expanded)
            self.movement = nil
            onSettled()
        }
    }
}

@MainActor final class Windows: NSObject, NSWindowDelegate {
    private let hub: HubState
    let panel = FloatingPanel(name: "AgentHub")
    private let cameraBand: @MainActor (NSScreen, StripMetrics) -> TopBand?
    private let motion = PanelMotion()
    private let player = PetPlayer()
    private var companion: FloatingPanel?
    private var noticePanel: FloatingPanel?
    private var presented: HubAlert?
    private var preferredScreen: NSScreen?
    private var railGrip: CGFloat?
    private var freeCenter: NSPoint? = {
        let d = UserDefaults.standard
        guard d.object(forKey: "freeAnchorX") != nil, d.object(forKey: "freeAnchorY") != nil else { return nil }
        return NSPoint(x: d.double(forKey: "freeAnchorX"), y: d.double(forKey: "freeAnchorY"))
    }()
    private var petPosition: NSPoint?
    private(set) var preferences: NSWindow?
    static func settingsWindow(for hub: HubState) -> NSWindow {
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 970, height: 640),
                              styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
                              backing: .buffered, defer: false)
        window.title = "AgentHub 设置"
        window.titlebarAppearsTransparent = true
        window.titleVisibility = .hidden
        // AppKit centers the three native controls in the sidebar header.
        // The compact, title-only bar would put them on its 10 pt border.
        let toolbar = NSToolbar(identifier: "AgentHub.Settings")
        toolbar.displayMode = .iconOnly
        toolbar.allowsUserCustomization = false
        window.toolbarStyle = .unified
        window.toolbar = toolbar
        window.titlebarSeparatorStyle = .none
        window.isOpaque = false
        window.backgroundColor = .clear
        window.appearance = NSAppearance(named: hub.theme.scheme == .light ? .aqua : .darkAqua)
        window.isReleasedWhenClosed = false
        // The inset sidebar provides the space for native window controls.
        let host = HUDHost(rootView: SettingsPane(hub: hub))
        host.usePanelGeometry()
        window.contentView = host
        window.minSize = NSSize(width: 700, height: 460)
        window.center()
        return window
    }

    func windowDidDeminiaturize(_ notification: Notification) {
        // A minimized Settings window can be restored from the Dock after
        // opening a new conversation. Cancel pending hover work as well.
        hub.collapse()
    }

    private func showSettings() {
        // The settings window is independent. Let the HUD finish its
        // outgoing collapse, including its reverse filament pass.
        if preferences == nil {
            preferences = Self.settingsWindow(for: hub)
            preferences?.delegate = self
        } else {
            NotificationCenter.default.post(name: PetPreferences.refresh, object: nil)
        }
        NSApp.activate(ignoringOtherApps: true)
        if preferences?.isMiniaturized == true { preferences?.deminiaturize(nil) }
        preferences?.makeKeyAndOrderFront(nil)
    }
    private var outsideMonitor: Any?
    private var clickTimer: Timer?
    private var lastButtons = 0
    private func hitsHUD(_ point:NSPoint) -> Bool {
        let frame = panel.frame
        guard frame.contains(point) else { return false }
        guard let layout = motion.visibleLayout(at: ProcessInfo.processInfo.systemUptime) else { return true }
        let anchored = CGPoint(x: point.x + layout.frame.minX - frame.minX,
                               y: point.y + layout.frame.maxY - frame.maxY)
        return layout.contains(anchored, expanded: hub.expanded)
    }
    private func checkOutsidePress() {
        // SwiftUI can deliver a transient exit when the composer is rebuilt.
        // Reuse the existing outside-click sampler, including for a key panel.
        if hub.followingReply && !panel.draggingHUD {
            hub.hover(hitsHUD(NSEvent.mouseLocation))
        }
        let buttons = NSEvent.pressedMouseButtons
        let pressed = buttons & ~lastButtons
        lastButtons = buttons
        guard pressed != 0 else { return }
        let point = NSEvent.mouseLocation
        if hitsHUD(point) || noticePanel?.frame.contains(point) == true { return }
        dismissOutside()
    }
    private var localMonitor: Any?
    private var displayAsleep = false
    private var asleep: Bool { displayAsleep || NSApp.isHidden }
    var onChange: () -> Void = {}

    init(_ hub: HubState, cameraBand: @escaping @MainActor (NSScreen, StripMetrics) -> TopBand? = { screen, strip in
        guard screen.safeAreaInsets.top > 0 || screen.auxiliaryTopLeftArea != nil else { return nil }
        return TopBand(screen: screen, strip: strip)
    }) {
        self.hub = hub
        self.cameraBand = cameraBand
        super.init()
        let view = HUDHost(rootView: HUD(hub: hub, motion: motion))
        view.acceptsScreenPoint = { [weak self] point in self?.hitsHUD(point) ?? true }
        view.usePanelGeometry()
        panel.contentView = view
        panel.onDragBegan = { [weak self] start in
            guard let self else { return }
            self.railGrip = self.motion.visibleLayout(at: ProcessInfo.processInfo.systemUptime)?.railGrip(at: start)
        }
        panel.onDragCancelled = { [weak self] in
            guard let self else { return }
            self.railGrip = nil
            if !self.asleep { self.place() }
        }
        hub.showPreferences = { [weak self] in self?.showSettings() }
        hub.preferencesVisible = { [weak self] in
            guard let window = self?.preferences else { return false }
            return window.isVisible && !window.isMiniaturized
        }
        hub.hidePreferences = { [weak self] in self?.preferences?.orderOut(nil) }
        hub.choosePlacement = { [weak self] in self?.dock($0) }
        hub.layout = { [weak self] in self?.place() }
        hub.moveHUD = { [weak self] pet in self?.didDrag(pet: pet) }
        hub.activateEditor = { [weak self] in
            guard let self, !self.hub.preferencesVisible() else { return }
            self.panel.makeKeyAndOrderFront(nil)
        }
        hub.resignEditor = { [weak self] in
            guard let self, self.panel.isKeyWindow else { return }
            self.panel.makeFirstResponder(nil)
            // Escape clears the search editor first. The panel still owns
            // the next Escape until the user actually closes it.
            if !self.hub.expanded { self.panel.resignKey() }
        }
        panel.handleInteractionKey = { [weak self] event in
            guard let self, event.modifierFlags.intersection([.shift, .command, .option, .control]).isEmpty else { return false }
            let editor = self.panel.firstResponder as? NSTextView
            guard editor?.hasMarkedText() != true else { return false }
            if self.hub.page == .list && self.hub.searching && event.keyCode == 53 {
                self.hub.searchSessions(false)
                return true
            }
            if let editor, editor.isEditable, event.keyCode == 36 || event.keyCode == 76,
               self.hub.replyReturn(editor.string, repeated: event.isARepeat) { return true }
            if self.motion.moving && editor?.isEditable != true {
                if event.keyCode == 53 && self.hub.expanded { self.hub.collapse() }
                return true
            }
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
        let safe = screen.visibleFrame.insetBy(dx: 16, dy: 16)
        let visible = motion.visibleLayout(at: ProcessInfo.processInfo.systemUptime)
        let anchor = visible.map { $0.local($0.card ?? $0.bar) }
        let rawX = panel.frame.minX + (anchor?.midX ?? panel.frame.width / 2)
        let rawY = panel.frame.maxY - (anchor?.midY ?? panel.frame.height / 2)
        motion.settle(hub.expanded)
        let next = EdgeDock.snap(cursor: mouse, in: screen.visibleFrame)
        var clamped = NSPoint(x: max(safe.minX, min(safe.maxX, rawX)),
                              y: max(safe.minY, min(safe.maxY, rawY)))
        if next == .floating, let railGrip {
            clamped = HUDLayout.detachedCenter(grip: railGrip, cursor: mouse, in: screen.visibleFrame,
                                               strip: hub.strip, scale: max(1, screen.backingScaleFactor))
        }
        railGrip = nil
        freeCenter = clamped
        if next == .floating {
            UserDefaults.standard.set(Double(clamped.x), forKey: "freeAnchorX")
            UserDefaults.standard.set(Double(clamped.y), forKey: "freeAnchorY")
        }
        hub.setPlacement(next)
    }

    private func defaultDisplay() -> NSScreen? {
        if hub.placement == .top && hub.snapshot.options.island,
           let builtIn = NSScreen.screens.first(where: { $0.safeAreaInsets.top > 0 }) {
            return builtIn
        }
        return NSScreen.main ?? NSScreen.screens.first
    }

    func dock(_ side: Placement) {
        if side == .top {
            preferredScreen = NSScreen.screens.first(where: { $0.safeAreaInsets.top > 0 }) ?? panel.screen ?? NSScreen.main
        } else {
            preferredScreen = panel.screen ?? NSScreen.main
        }
        motion.settle(hub.expanded)
        hub.setPlacement(side)
    }

    func screensChanged() {
        motion.settle(hub.expanded)
        let old = preferredScreen?.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber
        preferredScreen = NSScreen.screens.first(where: {
            old != nil && ($0.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber) == old
        }) ?? defaultDisplay()
        place()
    }
    func sleep(_ value: Bool) {
        displayAsleep = value
        visibilityChanged()
    }

    // Nonactivating panels can already be in the background when a prompt
    // appears. A resign-key notification alone misses the next desktop click.
    private func watchOutsideClicks() {
        guard !asleep && (hub.expanded || hub.compact != nil) else {
            clickTimer?.invalidate()
            clickTimer = nil
            if let token = outsideMonitor { NSEvent.removeMonitor(token); outsideMonitor = nil }
            if let token = localMonitor { NSEvent.removeMonitor(token); localMonitor = nil }
            return
        }
        let buttons: NSEvent.EventTypeMask = [.leftMouseDown, .rightMouseDown, .otherMouseDown]
        if clickTimer == nil {
            lastButtons = NSEvent.pressedMouseButtons
            let timer = Timer(timeInterval:0.04,repeats:true) { [weak self] _ in
                Task { @MainActor in self?.checkOutsidePress() }
            }
            RunLoop.main.add(timer,forMode:.common)
            clickTimer = timer
        }
        if outsideMonitor == nil {
            outsideMonitor = NSEvent.addGlobalMonitorForEvents(matching: buttons) { [weak self] _ in
                self?.dismissOutside()
            }
        }
        if localMonitor == nil {
            localMonitor = NSEvent.addLocalMonitorForEvents(matching: buttons) { [weak self] event in
                guard let self else { return event }
                let window = event.window
                if window === self.panel && !self.hitsHUD(NSEvent.mouseLocation) {
                    self.dismissOutside()
                } else if window !== self.panel && (window == nil || window !== self.noticePanel) {
                    self.dismissOutside()
                }
                if window === self.panel, let event = self.hub.compact { self.hub.closeCompact(event) }
                return event
            }
        }
    }

    private var stripReturn: Task<Void, Never>?

    private func watchStripReturn() {
        guard stripReturn == nil, let layout = motion.layout else { return }
        stripReturn = Task { @MainActor [weak self] in
            // An explicit click to collapse while already on the strip
            // must not open it again until there is a fresh entry.
            var wasInside = layout.contains(NSEvent.mouseLocation, expanded: false)
            while !Task.isCancelled {
                do { try await Task.sleep(nanoseconds: 16_000_000) }
                catch { return }
                guard let self, self.motion.holdingFrame, !self.asleep else { return }
                let inside = layout.contains(NSEvent.mouseLocation, expanded: false)
                guard inside != wasInside else { continue }
                wasInside = inside
                self.hub.closingHUD = false
                self.hub.hover(inside)
                self.hub.closingHUD = self.motion.holdingFrame
            }
        }
    }

    private func dismissOutside() {
        guard !asleep, !panel.draggingHUD, NSApp.modalWindow == nil, panel.attachedSheet == nil else { return }
        if let event = hub.compact { hub.closeCompact(event) }
        if hub.expanded { hub.collapse() }
    }

    func visibilityChanged() {
        watchOutsideClicks()
        hub.panelAsleep = asleep
        if asleep {
            panel.endDrag(cancelled: true)
            companion?.endDrag(cancelled: true)
            motion.settle(hub.expanded)
            stripReturn?.cancel()
            stripReturn = nil
            player.stop()
            panel.orderOut(nil)
            companion?.orderOut(nil)
            if let event = hub.compact { hub.closeCompact(event) }
            clearNotice()
        } else { screensChanged() }
    }

    func place() {
        let style: NSAppearance.Name = hub.theme.scheme == .light ? .aqua : .darkAqua
        if preferences?.appearance?.name != style { preferences?.appearance = NSAppearance(named: style) }
        if panel.appearance?.name != style { panel.appearance = NSAppearance(named: style) }
        watchOutsideClicks()
        onChange()
        guard !asleep, !panel.draggingHUD, let screen = preferredScreen ?? defaultDisplay() else { return }
        preferredScreen = screen
        let policy = MotionPolicy.current(hub.snapshot.pet)
        let allowMotion = policy == .normal && SessionWheel.advanced
        if hub.rimMotionAllowed != allowMotion { hub.rimMotionAllowed = allowMotion }
        if policy != .normal { hub.stopPulse() }
        let animated = panel.isVisible && allowMotion
        motion.update(expanded: hub.expanded, animated: animated,
                      page: hub.page, sideDocked: hub.placement.vertical) {
            [weak self] in self?.place()
        }
        hub.closingHUD = motion.holdingFrame
        panel.ignoresMouseEvents = motion.holdingFrame
        if motion.holdingFrame {
            // History close, a notification, or an island expiry may change
            // the desired card size. Hold the SwiftUI layout as well as the
            // panel frame until the clip finishes.
            // When the user leaves and comes back during the roll-up,
            // the transparent panel no longer receives SwiftUI hover events.
            // Sample just the strip until the roll-up finishes.
            watchStripReturn()
            placePet()
            placeNotice(on: screen)
            return
        }
        stripReturn?.cancel()
        stripReturn = nil
        let visible = screen.visibleFrame
        let strip = hub.strip
        let form = hub.stripForm
        let band = form == .notch ? cameraBand(screen, strip) : nil
        // Pure Flat Zero Shadow across all 6 adaptive forms.
        if panel.hasShadow { panel.hasShadow = false }
        if hub.topBand != band { hub.topBand = band }
        let sheet = hub.preferredPanelSize
        let scale = CGFloat(UserDefaults.standard.object(forKey: "popupScale") as? Double ?? 1)
        let margin: CGFloat = band.map { 2 * TopBand.shoulder($0.height) } ?? 36
        let width = min(max(340, visible.width - margin), max(420, sheet.width * scale))
        let height = min(max(240, visible.height - 42), max(345, sheet.height * scale))
        let backing = max(1, screen.backingScaleFactor)
        let size = aligned(CGRect(x: 0, y: 0, width: width, height: height), scale: backing).size
        if hub.panelWidth != size.width { hub.panelWidth = size.width }
        if hub.cardHeight != size.height { hub.cardHeight = size.height }

        // Hover and click use the same conversation surface and geometry.
        let card: CGSize? = hub.expanded ? size : nil
        let layout: HUDLayout
        if let band {
            layout = band.layout(in: screen.frame, card: card, scale: backing)
        } else {
            let anchor = freeCenter ?? NSPoint(x: visible.midX, y: visible.midY)
            layout = HUDLayout.docked(in: visible, form: form, center: anchor,
                                      strip: strip, card: card, scale: backing)
        }
        // Above the menu bar only for the attached strip. Floating windows
        // and side rails respect menu items and the Dock's visible work area.
        let level: NSWindow.Level = band == nil ? .floating :
            NSWindow.Level(rawValue: NSWindow.Level.statusBar.rawValue + 1)
        if panel.level != level { panel.level = level }
        let now = ProcessInfo.processInfo.systemUptime
        motion.present(layout, animated: animated, at: now, onResize: { mode in
            self.hub.resizeRim(mode, at: now)
        }) {
            [weak self] in self?.place()
        }
        panel.present(motion.layout?.frame ?? layout.frame, on: screen)
        placePet()
        placeNotice(on: screen)
    }

    private func clearNotice() {
        noticePanel?.orderOut(nil)
        noticePanel = nil
        presented = nil
    }

    private func placeNotice(on screen: NSScreen) {
        guard let event = hub.compact, !hub.muted, hub.snapshot.options.banner,
              event.resolve(hub.snapshot) != nil else {
            clearNotice()
            return
        }
        let notice = noticePanel ?? FloatingPanel(name: "AgentHub 提醒")
        if event != presented {
            let view = HUDHost(rootView: NoticeView(hub: hub, event: event))
            view.sizingOptions = []
            notice.contentView = view
            noticePanel = notice
            presented = event
        }
        var area = screen.visibleFrame.insetBy(dx: 16, dy: 16)
        area.size.height = max(0, min(area.maxY, screen.frame.maxY - screen.safeAreaInsets.top - 16) - area.minY)
        let w = min(365, area.width)
        let h: CGFloat = 108
        // Pick a free corner. Never place a toast over the user's draft.
        let candidates = [area.maxX - w, area.minX].flatMap { x in
            [area.maxY - h, area.minY].map { y in NSRect(x: x, y: y, width: w, height: h) }
        }
        let avoidSettings = hub.preferencesVisible() ? preferences?.frame : nil
        let available = candidates.filter { !panel.frame.intersects($0) && companion?.frame.intersects($0) != true }
        let target = available.first { avoidSettings?.intersects($0) != true }
        notice.present(target ?? available.first ?? candidates[0], on: screen)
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
            let view = HUDHost(rootView: Companion(hub: hub, player: player))
            view.sizingOptions = []
            pet.contentView = view
            companion = pet
        }
        guard let pet = companion else { return }
        let chosen = petPosition.flatMap { point in NSScreen.screens.first { $0.frame.contains(point) } }
        guard let screen = chosen ?? preferredScreen ?? NSScreen.main else { return }
        let area = screen.visibleFrame
        let anchor = petPosition ?? NSPoint(x: area.maxX - 150, y: area.minY + 42)
        let rect = confined(NSRect(origin: anchor, size: Companion.size), to: area)
        pet.present(rect, on: screen)
    }
}
