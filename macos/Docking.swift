import AppKit
import SwiftUI

/// The two auxiliary screen rectangles live in the top band beside the
/// camera. Use their *widths*, not global coordinates from another display.
struct TopBand: Equatable {
    let lens: CGFloat
    let center: CGFloat
    let gap: CGFloat
    let height: CGFloat
    let leftWing, rightWing: CGFloat
    let split: Int
    let slots: [CGFloat]
    var width: CGFloat { leftWing + gap + rightWing }

    init(frame: CGRect, safeTop: CGFloat, leftWidth: CGFloat?, rightWidth: CGFloat?,
         meters: [CGFloat]) {
        let w = frame.width
        let left = leftWidth ?? 0, right = rightWidth ?? 0
        let camera = w - left - right
        let measured = left > 0 && right > 0 && camera > 0 && camera < w * 0.55
        let hardware = safeTop > 0 || measured
        // If AppKit temporarily omits either area during a display change,
        // keep a conservative, empty center until both metrics return.
        let reserve = measured ? camera : (hardware ? min(248, w * 0.38) : 0)
        let cameraCenter = measured ? frame.minX + left + camera / 2 : frame.midX
        gap = reserve > 0 ? ceil(reserve) + 12 : 4
        height = safeTop > 0 ? safeTop : 38
        let room = floor(min(cameraCenter - frame.minX, frame.maxX - cameraCenter) - gap / 2)
        // Split by occupied width, not by provider count. A provider with
        // no reading still needs only its icon even when numbers are on.
        // No activity title in the camera band. A session owns exactly
        // one clickable ring. Reserve a neutral dial if there is no account.
        func fit(_ widths: [CGFloat]) -> (Int, CGFloat, CGFloat) {
            var a: CGFloat = widths.isEmpty ? 48 : 16
            var b = widths.reduce(CGFloat(16)) { $0 + 4 + $1 }
            var best = (0, a, b)
            for (index, item) in widths.enumerated() {
                a += item + 4
                b -= item + 4
                if max(a, b) <= max(best.1, best.2) { best = (index + 1, a, b) }
            }
            return best
        }
        var widths = meters
        var best = fit(widths)
        if max(best.1, best.2) > room {
            widths = Array(repeating: 30, count: meters.count)
            best = fit(widths)
        }
        slots = widths
        split = best.0
        leftWing = best.1
        rightWing = best.2
        // The empty gap, not the bounding box, is centered on the lens.
        // An odd number of meters never needs a matching empty slot.
        lens = cameraCenter
        center = hardware ? cameraCenter + (rightWing - leftWing) / 2 : frame.midX
    }

    // A details page and the list both collapse to the full meter row.
    // Switching pages must not move the compact endpoint or its hit area.
    @MainActor init(screen: NSScreen, strip: StripMetrics) {
        self.init(frame: screen.frame, safeTop: screen.safeAreaInsets.top,
                  leftWidth: screen.auxiliaryTopLeftArea?.width,
                  rightWidth: screen.auxiliaryTopRightArea?.width,
                  meters: strip.notchWidths)
    }

    // AppKit supplies the safe area, not a camera mask. Derive a small
    // concave shoulder and a wider lower corner from the actual band height.
    // Only the lower corners grow as the panel opens.
    static func shoulder(_ height: CGFloat) -> CGFloat {
        min(8, max(5, height * 0.1875))
    }

    // Keep the dial circular, including on a 24pt menu bar. Scale each
    // slot separately so neither wing moves towards the camera.
    func slotScale(width: CGFloat) -> CGFloat {
        min(1, max(0, height - 2) / 34, width / 34)
    }
    /// Camera alignment is absolute on the screen. A popup clamped to a
    /// display edge can have two different usable widths above its content.
    func expandedWings(in popup: CGRect) -> (left: CGRect, right: CGRect)? {
        guard gap > 4 else { return nil }
        let center = lens - popup.minX
        let margin = Self.shoulder(height) + 20
        let end = floor(center - gap / 2) - 6
        let start = ceil(center + gap / 2) + 6
        return (
            CGRect(x: margin, y: 0, width: max(0, end - margin), height: height),
            CGRect(x: start, y: 0, width: max(0, popup.width - start - margin), height: height)
        )
    }
    static func contour(height: CGFloat, expansion: CGFloat = 0, bow: CGFloat = 0) -> FluidShellShape {
        let lower = min(12, height * 0.30)
        return FluidShellShape(form: .notch, earR: shoulder(height),
                               cornerR: lower + (22 - lower) * expansion, meniscusBow: bow)
    }

    func layout(in screen: CGRect, card: CGSize?, scale: CGFloat) -> HUDLayout {
        var strip = HUDLayout.horizontal(in: screen, anchor: CGPoint(x: center, y: screen.maxY),
                                         size: CGSize(width: width, height: height),
                                         card: nil, scale: scale)
        strip.notched = true
        guard let card else { return strip }
        // One shell reaches the display edge. The camera band is part of its
        // fill, but outside the content area. Reserve both concave shoulders
        // inside the transparent window so the rim cannot get cut off.
        let halfStrip = max(lens - strip.bar.minX, strip.bar.maxX - lens)
        let outer = max(card.width + Self.shoulder(strip.bar.height) * 2, 2 * halfStrip)
        let w = min(screen.width, HUDLayout.snap(outer, scale))
        let h = min(screen.height, strip.bar.height + HUDLayout.snap(card.height, scale))
        let x = max(screen.minX, min(HUDLayout.snap(lens - w / 2, scale), screen.maxX - w))
        let shell = CGRect(x: x, y: screen.maxY - h, width: w, height: h)
        return HUDLayout(bar: strip.bar, card: shell, notched: true)
    }
}

/// AppKit screen coordinates. Snap the strip and popup independently before
/// computing their union. Rounding a shared frame and then centering its
/// children again in SwiftUI can shift the camera gap by one physical pixel.
struct HUDLayout: Equatable {
    let bar: CGRect
    let card: CGRect?
    var notched = false
    var joinedNotch: Bool { notched && card?.maxY == bar.maxY }
    var notchOrigin: CGRect? {
        guard joinedNotch, let card else { return nil }
        return bar.offsetBy(dx: -card.minX, dy: -bar.minY)
    }
    // A docked or floating HUD morphs the compact strip into a single
    // panel, just as the camera housing does. Coordinates are SwiftUI-local.
    var edgeForm: ShellForm? = nil
    var stripOrigin: CGRect? {
        guard edgeForm != nil, let card else { return nil }
        return CGRect(x: bar.minX - card.minX, y: card.maxY - bar.maxY, width: bar.width, height: bar.height)
    }
    // Reserve the old card extent during a resize. Hit testing continues to
    // use only the destination card and the fixed strip.
    var reservedCard: CGRect? = nil
    var frame: CGRect {
        let target = card.map { bar.union($0) } ?? bar
        return reservedCard.map { target.union($0) } ?? target
    }

    func local(_ rect: CGRect) -> CGRect {
        CGRect(x: rect.minX - frame.minX, y: frame.maxY - rect.maxY,
               width: rect.width, height: rect.height)
    }

    // Use the painted contour for both SwiftUI hover and AppKit outside
    // clicks. The transparent space beside a shoulder belongs to the desktop.
    func hitPath(expanded: Bool) -> Path {
        if expanded, let card, let notchOrigin {
            return PanelReveal(placement: .top, progress: 1, notch: notchOrigin).path(in: local(card))
        }
        if let form = edgeForm {
            var shape = form.stripShell
            if expanded, let card {
                shape.cornerR = 24
                return shape.path(in: form.bodyRect(in: local(card)))
            }
            return shape.path(in: form.bodyRect(in: local(bar)))
        }
        var path = notched ? TopSilhouette().path(in: local(bar)) : Path(local(bar))
        if expanded, let card { path.addRect(local(card)) }
        return path
    }

    func contains(_ point: CGPoint, expanded: Bool = true) -> Bool {
        if !notched && edgeForm == nil { return bar.contains(point) || (expanded && card?.contains(point) == true) }
        return hitPath(expanded: expanded).contains(CGPoint(x: point.x - frame.minX, y: frame.maxY - point.y))
    }

    /// Preserve the point of attachment as the silhouette grows. The small
    /// bounds also drive pointer re-entry detection during a closing animation.
    func expanding(from compact: CGSize, at placement: Placement, scale: CGFloat) -> Self {
        let w = min(compact.width, bar.width)
        let h = min(compact.height, bar.height)
        var x = Self.snap(bar.midX - w / 2, scale)
        var y = Self.snap(bar.midY - h / 2, scale)
        switch placement {
        case .left: x = bar.minX
        case .right: x = bar.maxX - w
        case .top: y = bar.maxY - h
        case .bottom: y = bar.minY
        case .floating: break
        }
        return Self(bar: CGRect(x: x, y: y, width: w, height: h), card: bar)
    }

    fileprivate static func snap(_ value: CGFloat, _ scale: CGFloat) -> CGFloat {
        // Tie toward +infinity on both sides of a display's global origin.
        floor(value * scale + 0.5) / scale
    }

    static func horizontal(in area: CGRect, anchor: CGPoint, size: CGSize,
                           card: CGSize?, scale: CGFloat) -> Self {
        func origin(_ center: CGFloat, _ width: CGFloat) -> CGFloat {
            max(area.minX, min(snap(center - width / 2, scale), area.maxX - width))
        }
        let width = snap(size.width, scale), height = snap(size.height, scale)
        let x = origin(anchor.x, width)
        let top = max(area.minY + height, min(area.maxY, snap(anchor.y, scale)))
        var bar = CGRect(x: x, y: top - height, width: width, height: height)
        guard let card else { return Self(bar: bar, card: nil) }
        let w = snap(card.width, scale), h = snap(card.height, scale)
        let extra = h + 4
        bar.origin.y = max(bar.minY, area.minY + extra)
        let popup = CGRect(x: origin(anchor.x, w),
                           y: bar.minY - extra, width: w, height: h)
        return Self(bar: bar, card: popup)
    }

    static func vertical(in area: CGRect, right: Bool, size: CGSize,
                         card: CGSize?, scale: CGFloat) -> Self {
        let bar = aligned(EdgeDock.rail(in: area, right: right, width: size.width, height: size.height),
                          scale: scale)
        guard let card else { return Self(bar: bar, card: nil) }
        let w = snap(card.width, scale), h = snap(card.height, scale)
        let popup = CGRect(x: right ? bar.minX - 6 - w : bar.maxX + 6,
                           y: snap(area.midY - h / 2, scale), width: w, height: h)
        return Self(bar: bar, card: popup)
    }

    static func bottom(in area: CGRect, anchorX: CGFloat, size: CGSize,
                       card: CGSize?, scale: CGFloat) -> Self {
        func origin(_ center: CGFloat, _ width: CGFloat) -> CGFloat {
            max(area.minX, min(snap(center - width / 2, scale), area.maxX - width))
        }
        let width = snap(size.width, scale), height = snap(size.height, scale)
        let bar = CGRect(x: origin(anchorX, width), y: snap(area.minY, scale), width: width, height: height)
        guard let card else { return Self(bar: bar, card: nil) }
        let w = snap(card.width, scale), h = snap(card.height, scale)
        let popup = CGRect(x: origin(anchorX, w), y: min(area.maxY - h, bar.maxY + 4), width: w, height: h)
        return Self(bar: bar, card: popup)
    }

    /// Free Floating non-edge anchor: clamps safely inside screen margins and positions
    /// expanded card symmetrically around the anchor center.
    static func freeFloating(in area: CGRect, center: CGPoint, size: CGSize,
                             card: CGSize?, scale: CGFloat) -> Self {
        let safe = area.insetBy(dx: min(16, area.width * 0.1), dy: min(16, area.height * 0.1))
        func clampX(_ cx: CGFloat, _ w: CGFloat) -> CGFloat {
            max(safe.minX, min(snap(cx - w / 2, scale), safe.maxX - w))
        }
        let bw = snap(size.width, scale), bh = snap(size.height, scale)
        let cx = max(safe.minX + bw / 2, min(safe.maxX - bw / 2, center.x))
        let cy = max(safe.minY + bh / 2, min(safe.maxY - bh / 2, center.y))
        let bar = CGRect(x: clampX(cx, bw), y: snap(cy - bh / 2, scale), width: bw, height: bh)
        guard let card else { return Self(bar: bar, card: nil) }
        // Flip an auxiliary card above the strip near the bottom edge.
        let cw = snap(card.width, scale), ch = snap(card.height, scale)
        let below = bar.minY - 4 - ch
        let y = below >= safe.minY ? below : min(safe.maxY - ch, bar.maxY + 4)
        let popup = CGRect(x: clampX(cx, cw), y: y, width: cw, height: ch)
        return Self(bar: bar, card: popup)
    }
}

enum EdgeDock {
    static func snap(cursor: CGPoint, in area: CGRect) -> Placement {
        let distances: [(Placement, CGFloat)] = [
            (.left, cursor.x - area.minX),
            (.right, area.maxX - cursor.x),
            (.top, area.maxY - cursor.y),
            (.bottom, cursor.y - area.minY),
        ]
        guard let (side, distance) = distances.min(by: { $0.1 < $1.1 }),
              distance <= 42 else { return .floating }
        return side
    }

    static func rail(in area: CGRect, right: Bool, width: CGFloat, height: CGFloat) -> CGRect {
        CGRect(x: right ? area.maxX-width : area.minX, y: area.midY-height/2, width: width, height: height)
    }
}

/// Concave top-notch silhouette matching native MacBook Pro hardware notch curvature.
struct TopSilhouette: Shape {
    func path(in r: CGRect) -> Path {
        let shell = TopBand.contour(height: r.height)
        return shell.path(in: r.insetBy(dx: shell.earR, dy: 0))
    }
}

@MainActor
struct NotchStrip: View {
    @ObservedObject var hub: HubState
    let band: TopBand

    private func slot<Content: View>(width: CGFloat, @ViewBuilder content: () -> Content) -> some View {
        content()
            .fixedSize()
            .scaleEffect(band.slotScale(width: width))
            .frame(width: width, height: band.height)
            .clipped()
    }

    var body: some View {
        let metrics = hub.strip
        let sessions = metrics.sessions
        let agents = sessions.isEmpty ? metrics.agents : []
        let split = min(band.split, sessions.isEmpty ? agents.count : sessions.count)
        let widths = Dictionary(uniqueKeysWithValues: zip(agents.map(\.agent), band.slots))
        let sessionWidth = band.slots.first ?? 34
        return HStack(spacing: 0) {
            HStack(spacing: 4) {
                if sessions.isEmpty && agents.isEmpty {
                    slot(width: 32) { EmptyMeter(hub: hub, compact: true) }
                } else if sessions.isEmpty {
                    ForEach(Array(agents.prefix(split))) { item in
                        let width = widths[item.agent] ?? 30
                        slot(width: width) { Quota(hub: hub, item: item, width: width, quotaOnly: metrics.quotaOnly) }
                    }
                } else {
                    ForEach(Array(sessions.prefix(split)), id: \.key) { row in
                        slot(width: sessionWidth) { SessionSlot(hub: hub, row: row, compact: true) }
                    }
                }
            }
            .padding(.leading, 16).frame(width: band.leftWing,alignment: .trailing).clipped()
            Color.clear.frame(width: band.gap).allowsHitTesting(false)
            HStack(spacing: 4) {
                if sessions.isEmpty {
                    ForEach(Array(agents.dropFirst(split))) { item in
                        let width = widths[item.agent] ?? 30
                        slot(width: width) { Quota(hub: hub, item: item, width: width, quotaOnly: metrics.quotaOnly) }
                    }
                } else {
                    ForEach(Array(sessions.dropFirst(split)), id: \.key) { row in
                        slot(width: sessionWidth) { SessionSlot(hub: hub, row: row, compact: true) }
                    }
                }
            }
            .padding(.trailing, 16).frame(width: band.rightWing,alignment: .leading).clipped()
        }
        .frame(width: band.width,height: band.height)
        .foregroundColor(Color(rgb: 0xF5F7FA))
        .environment(\.colorScheme, .dark)
        .clipShape(TopSilhouette())
        .contentShape(TopSilhouette())
    }
}

/// Only the settled, joined shell paints these non-interactive readouts.
/// Keep the hardware gap empty even for long names and localized quota labels.
@MainActor
struct ExpandedBand: View {
    @ObservedObject var hub: HubState
    let band: TopBand
    let popup: CGRect

    private struct Metric {
        let symbol: String?
        let text: String
        let color: Color
        let percent: Int?
        init(_ symbol: String, _ text: String, _ color: Color) {
            self.symbol = symbol
            self.text = text
            self.color = color
            percent = nil
        }
        init(meter: AgentInfo?, showValue: Bool = true, showAgent: Bool = true) {
            let value = meter?.leading
            symbol = nil
            percent = value?.percent
            color = readingTint(value)
            let name = showAgent ? meter?.agent : nil
            if let meter, let value, showValue {
                let period = meter.primary == value ? meter.shortCaption : meter.longCaption
                text = [name, "\(period) 余 \(value.text)"].compactMap { $0 }.joined(separator: " ")
            } else {
                text = name ?? "额度"
            }
        }
    }

    private func metrics() -> (left: [Metric], right: [Metric]) {
        switch hub.page {
        case .detail(let key), .interaction(let key):
            if let row = hub.snapshot.find(key) {
                let project = row.project.prefix(160).split(whereSeparator: { $0.isWhitespace }).joined(separator: " ")
                let left = Metric("folder.fill", project.isEmpty ? row.agent : project, .sky)
                var right = [Metric]()
                let agent = hub.account(for: row)
                if agent.leading != nil {
                    right.append(Metric(meter: agent, showAgent: false))
                }
                if let duration = row.turnDuration {
                    right.append(Metric("timer", duration, .dim))
                } else if let part = row.questionIndex, let count = row.questionCount,
                          count > 1, (1...count).contains(part) {
                    right.append(Metric("questionmark.bubble.fill", "\(part)/\(count)", row.tint))
                } else if row.total > 0, row.step > 0, row.step <= row.total {
                    right.append(Metric("list.number", "\(row.step)/\(row.total)", .sky))
                } else if let price = row.reportedCost {
                    right.append(Metric("dollarsign.circle", price, .dim))
                }
                if right.isEmpty { right.append(Metric("cpu", row.agent, row.agentTint)) }
                return ([left], right)
            }
        default: break
        }
        let rows = hub.page == .list ? hub.scopedRows : hub.snapshot.sorted
        let active = rows.filter(\.showsActivity).count
        let pending = rows.filter(\.pending).count
        let unread = rows.filter { hub.unread.contains($0.key) }.count
        var left = [Metric("square.grid.2x2.fill", "会话 \(rows.count)", .dim)]
        if active > 0 { left.append(Metric("waveform", "活跃 \(active)", .actionBlue)) }
        var right = [Metric]()
        if pending > 0 { right.append(Metric("tray.full.fill", "待回应 \(pending)", .honey)) }
        if unread > 0 { right.append(Metric("envelope.fill", "未读 \(unread)", AgentVisualState.unread.palette.color)) }
        if right.isEmpty {
            let scope = hub.page == .list ? hub.scope : nil
            let meters = hub.snapshot.idleMeters.filter { scope == nil || $0.agent == scope }
            right = meters.prefix(2).map { Metric(meter: $0, showValue: hub.snapshot.options.showUsage) }
            if right.isEmpty { right.append(Metric(meter: nil)) }
        }
        return (left, right)
    }

    private func label(_ metric: Metric) -> some View {
        HStack(spacing: 6) {
            if let symbol = metric.symbol {
                Image(systemName: symbol).foregroundColor(metric.color).accessibilityHidden(true)
            } else {
                WatchDialRing(percent: metric.percent).frame(width: 16, height: 16).accessibilityHidden(true)
            }
            Text(verbatim: metric.text).lineLimit(1).truncationMode(.middle)
        }
        .accessibilityElement(children: .combine)
    }

    private func wing(_ values: [Metric], in area: CGRect, alignment: Alignment) -> some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 17) {
                ForEach(values.indices, id: \.self) { i in label(values[i]) }
            }.fixedSize()
            if let first = values.first { label(first) }
        }
        .frame(width: area.width, height: area.height, alignment: alignment)
        .clipped()
        .offset(x: area.minX)
    }

    var body: some View {
        if let wings = band.expandedWings(in: popup) {
            let values = metrics()
            ZStack(alignment: .topLeading) {
                if wings.left.width >= 48 { wing(values.left, in: wings.left, alignment: .leading) }
                if wings.right.width >= 48 { wing(values.right, in: wings.right, alignment: .trailing) }
            }
            .frame(width: popup.width, height: band.height, alignment: .topLeading)
            .font(.system(size: 12, weight: .medium)).monospacedDigit()
            .foregroundColor(Color(rgb: 0xD9DCE3))
            .environment(\.colorScheme, .dark)
            .allowsHitTesting(false)
            .transition(.identity)
        }
    }
}

@MainActor
enum DockChecks {
    private static func checkPixels(_ band: TopBand, in screen: CGRect, lens: CGFloat?) throws {
        let fail = HubClient.Failure(message: "刘海或卡片在显示、收起时脱离像素锚点。")
        let cards = [CGSize(width: 276, height: 30), CGSize(width: 560, height: 510),
                     CGSize(width: 561, height: 469), CGSize(width: 478 * 1.05, height: 510 * 1.05)]
        for scale: CGFloat in [1, 2] {
            let resting = band.layout(in: screen, card: nil, scale: scale)
            guard resting.frame == resting.bar, resting.bar.maxY == screen.maxY,
                  abs(resting.bar.midX - band.center) <= 0.5 / scale else { throw fail }
            for size in cards {
                let joined = band.layout(in: screen, card: size, scale: scale)
                guard let shell = joined.card, let origin = joined.notchOrigin,
                      joined.bar == resting.bar, screen.contains(joined.frame),
                      shell.maxY == screen.maxY, origin.minY == 0, origin.height == resting.bar.height,
                      shell.height == resting.bar.height + HUDLayout.snap(size.height, scale),
                      abs(shell.midX - band.lens) <= 0.5 / scale,
                      aligned(joined.frame, scale: scale) == joined.frame,
                      joined.contains(CGPoint(x: band.lens, y: resting.bar.minY - 2)),
                      !joined.contains(CGPoint(x: shell.minX + 3, y: shell.midY)),
                      !joined.contains(CGPoint(x: shell.maxX - 3, y: shell.midY)),
                      joined.contains(CGPoint(x: band.lens, y: resting.bar.midY), expanded: false),
                      !joined.contains(CGPoint(x: resting.bar.minX + 4, y: resting.bar.midY), expanded: false),
                      !joined.contains(CGPoint(x: resting.bar.maxX - 4, y: resting.bar.midY), expanded: false),
                      !resting.contains(CGPoint(x: resting.bar.minX + 4, y: resting.bar.midY)) else { throw fail }
                let bounds = CGRect(origin: .zero, size: shell.size)
                for progress: CGFloat in [0, 0.25, 0.5, 0.75, 1] {
                    let clip = PanelReveal(placement: .top, progress: progress,
                                           crossProgress: progress, notch: origin)
                    let area = clip.visible(in: bounds)
                    guard area.minY == 0, area.height >= origin.height,
                          clip.shell(in: area).form == .notch,
                          clip.shell(in: area).earR == TopBand.shoulder(origin.height),
                          clip.shell(in: area).cornerR == TopBand.contour(height: origin.height, expansion: progress).cornerR,
                          clip.path(in: bounds).contains(CGPoint(x: band.lens - shell.minX, y: 1))
                    else { throw fail }
                    if progress == 0, area != origin.insetBy(dx: TopBand.shoulder(origin.height), dy: 0) { throw fail }
                    if progress == 1, area != bounds.insetBy(dx: TopBand.shoulder(origin.height), dy: 0) { throw fail }
                }
                let local = joined.local(joined.bar)
                let leading = joined.frame.minX + local.minX + band.leftWing
                guard local.minY == 0, leading == resting.bar.minX + band.leftWing else { throw fail }
                if let lens, abs(leading + band.gap / 2 - lens) > 0.5 / scale { throw fail }
            }
        }
    }

    static func run(_ hub: HubState, panel: FloatingPanel) throws {
        let fail = HubClient.Failure(message: "顶部灵动岛或侧边吸附位置不正确。")
        // Non-centered camera on an external screen with a negative desktop
        // origin, and a panel wide enough to be clamped to that screen.
        let edgeScreen = CGRect(x: -1000, y: 40, width: 1000, height: 800)
        let asymmetric = TopBand(frame: edgeScreen, safeTop: 37, leftWidth: 245, rightWidth: 555, meters: [30])
        let wide = asymmetric.layout(in: edgeScreen, card: CGSize(width: 880, height: 510), scale: 2)
        let plain = TopBand(frame: edgeScreen, safeTop: 0, leftWidth: nil, rightWidth: nil, meters: [])
        guard let popup = wide.card, let wings = asymmetric.expandedWings(in: popup),
              wings.left.width < wings.right.width, plain.expandedWings(in: popup) == nil,
              popup.minX + wings.left.maxX < asymmetric.lens - asymmetric.gap / 2,
              popup.minX + wings.right.minX > asymmetric.lens + asymmetric.gap / 2 else { throw fail }
        for screen in [CGRect(x: 0,y: 0,width: 1512,height: 982),
                       CGRect(x: -1728,y: 90,width: 1728,height: 1117),
                       CGRect(x: -683,y: -143,width: 1365,height: 901)] {
            for gap: CGFloat in [0, 180, 193, 226] {
                let left = (screen.width - gap) / 2 - 3
                let right = screen.width - left - gap
                let lens: CGFloat? = gap > 0 ? screen.minX + left + gap / 2 : nil
                let samples: [[CGFloat]] = [[], [30], [30,30], [30,30,30], [30,30,30,30], [73,30,88,30], [73,30,88,30,73], [88,88,88,88,88,88]]
                var last: CGFloat = 0
                for meters in samples {
                    let band = TopBand(frame: screen, safeTop: gap > 0 ? 36 : 0,
                                       leftWidth: gap > 0 ? left : nil, rightWidth: gap > 0 ? right : nil,
                                       meters: meters)
                    guard band.slots == meters, band.width > last,
                          band.width == band.gap + meters.reduce(CGFloat(meters.isEmpty ? 64 : 32), { $0 + $1 + 4 }),
                          meters.count != 1 || (band.split == 1 && band.rightWing == 16)
                    else { throw fail }
                    last = band.width
                    guard band.height == (gap > 0 ? 36 : 38) else { throw fail }
                    try checkPixels(band, in: screen, lens: lens)
                }
                if gap > 0 {
                    for height: CGFloat in [24, 32, 37, 44] {
                        let active = TopBand(frame: screen, safeTop: height, leftWidth: left, rightWidth: right,
                                             meters: [73, 30, 88])
                        let scale = active.slotScale(width: 34)
                        guard scale > 0, scale <= 1, scale * 34 <= height - 1,
                              active.slotScale(width: 30) * 34 <= 30.01 else { throw fail }
                        try checkPixels(active, in: screen, lens: lens)
                    }
                }
            }
            let safe = screen.insetBy(dx: 0, dy: 30)
            for scale: CGFloat in [1, 2] {
                // The collapsed hit region remains inside the same expanded
                // shell for every docking position, across both pixel scales.
                let full = CGRect(x: safe.midX - 420, y: safe.midY - 282.5, width: 840, height: 565)
                for edge: Placement in [.top, .left, .right, .bottom, .floating] {
                    let geometry = HUDLayout(bar: full, card: nil)
                    let compact = edge == .left || edge == .right ? StripMetrics.verticalSize : StripMetrics.horizontalSize
                    let layout = geometry.expanding(from: compact, at: edge, scale: scale)
                    guard layout.frame == full, layout.card == full, full.contains(layout.bar),
                          layout.bar.size == compact else { throw fail }
                    switch edge {
                    case .top: guard layout.bar.maxY == full.maxY else { throw fail }
                    case .bottom: guard layout.bar.minY == full.minY else { throw fail }
                    case .left: guard layout.bar.minX == full.minX else { throw fail }
                    case .right: guard layout.bar.maxX == full.maxX else { throw fail }
                    case .floating: guard abs(layout.bar.midY - full.midY) <= 0.5 / scale else { throw fail }
                    }
                }
                let size = CGSize(width: 151, height: 52)
                let popup = CGSize(width: 503.25, height: 460.7)
                for x in [safe.minX + 20, safe.midX, safe.maxX - 20] {
                    let anchor = CGPoint(x: x, y: safe.maxY)
                    let closed = HUDLayout.horizontal(in: safe, anchor: anchor, size: size, card: nil, scale: scale)
                    let open = HUDLayout.horizontal(in: safe, anchor: anchor, size: size, card: popup, scale: scale)
                    guard closed.bar == open.bar, safe.contains(open.frame),
                          open.frame.width == open.card?.width else { throw fail }
                }
                for right in [false, true] {
                    let rail = CGSize(width: 52, height: 183)
                    let closed = HUDLayout.vertical(in: safe, right: right, size: rail, card: nil, scale: scale)
                    let open = HUDLayout.vertical(in: safe, right: right, size: rail, card: popup, scale: scale)
                    guard closed.bar == open.bar, safe.contains(open.frame) else { throw fail }
                }
            }
            for w: CGFloat in [112, 596] {
                let left = EdgeDock.rail(in: safe,right: false,width: w,height: 330)
                let right = EdgeDock.rail(in: safe,right: true,width: w,height: 330)
                guard left.minX == safe.minX, right.maxX == safe.maxX,
                      EdgeDock.snap(cursor: CGPoint(x:left.minX+20,y:left.midY),in:safe) == .left,
                      EdgeDock.snap(cursor: CGPoint(x:right.maxX-20,y:right.midY),in:safe) == .right,
                      EdgeDock.snap(cursor: CGPoint(x:safe.midX,y:screen.maxY),in:safe) == .top,
                      EdgeDock.snap(cursor: CGPoint(x:safe.midX,y:safe.minY+10),in:safe) == .bottom,
                      EdgeDock.snap(cursor: CGPoint(x:safe.midX,y:safe.midY),in:safe) == .floating
                else { throw fail }
            }
            for y in [safe.minY, safe.midY, safe.maxY] {
                let anchor = CGPoint(x: safe.midX, y: y)
                let strip = StripMetrics.horizontalSize
                let rest = HUDLayout.freeFloating(in: safe, center: anchor, size: strip, card: nil, scale: 2)
                let peek = HUDLayout.freeFloating(in: safe, center: anchor, size: strip,
                                                  card: CGSize(width: 300, height: 122), scale: 2)
                guard peek.bar == rest.bar, safe.contains(peek.frame),
                      let popup = peek.card, !popup.intersects(peek.bar) else { throw fail }
            }
            let bot = HUDLayout.bottom(in: safe, anchorX: safe.midX, size: CGSize(width: 151, height: 52),
                                       card: CGSize(width: 480, height: 320), scale: 2)
            let free = HUDLayout.freeFloating(in: safe, center: CGPoint(x: safe.midX, y: safe.midY),
                                              size: CGSize(width: 151, height: 52),
                                              card: CGSize(width: 480, height: 320), scale: 2)
            guard safe.contains(bot.frame), bot.card?.minY == bot.bar.maxY + 4,
                  safe.contains(free.frame), free.card != nil else { throw fail }
        }

        let strip = hub.strip
        let band = TopBand(frame: CGRect(x:0,y:0,width:1512,height:982), safeTop:37,
                           leftWidth:666,rightWidth:666,
                           meters:strip.notchWidths)
        guard hub.snapshot.demo, hub.strip.agents.count == 4 else { throw fail }
        let previous = hub.topBand
        defer { hub.topBand = previous }
        hub.topBand = band
        let bar = HUDHost(rootView: Bar(hub: hub, vertical: false).environment(\.colorScheme, .dark))
        bar.usePanelGeometry()
        if #available(macOS 13.3, *), !bar.safeAreaRegions.isEmpty { throw fail }
        panel.contentView = bar
        panel.setContentSize(NSSize(width: band.width,height: band.height))
        bar.layoutSubtreeIfNeeded()
        guard bar.bounds.width == band.width && bar.bounds.height == band.height else { throw fail }
        // This is the app's isolated demo surface, never a screen capture.
        if FeedbackChecks.useSnapshot, let file = ProcessInfo.processInfo.environment["AGENTHUB_NOTCH_PREVIEW"],
           hub.placement == .top, let rep = bar.bitmapImageRepForCachingDisplay(in: bar.bounds) {
            bar.cacheDisplay(in: bar.bounds,to: rep)
            guard let data = rep.representation(using: .png, properties: [:]) else { throw fail }
            try data.write(to: URL(fileURLWithPath: file),options: .atomic)
        }
        print("AgentHub macOS camera clearance, top-edge placement and both side docks passed")
    }
}
