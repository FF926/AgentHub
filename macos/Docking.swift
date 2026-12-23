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
    let statusWidth: CGFloat
    let split: Int
    let slots: [CGFloat]
    var width: CGFloat { leftWing + gap + rightWing }

    init(frame: CGRect, safeTop: CGFloat, leftWidth: CGFloat?, rightWidth: CGFloat?,
         meters: [CGFloat], active: Bool, focus: (agent: CGFloat, status: CGFloat)? = nil) {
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
        let status: CGFloat = active ? 54 : 32
        statusWidth = status
        func fit(_ widths: [CGFloat]) -> (Int, CGFloat, CGFloat) {
            var a = 16 + status
            var b = widths.reduce(CGFloat(16 + 32)) { $0 + 4 + $1 }
            var best = (0, a, b)
            for (index, item) in widths.enumerated() {
                a += item + 4
                b -= item + 4
                if max(a, b) < max(best.1, best.2) { best = (index + 1, a, b) }
            }
            return best
        }
        if let focus {
            split = 0
            slots = []
            leftWing = min(room, 16 + focus.agent)
            rightWing = min(room, 16 + focus.status + 4 + 32)
        } else {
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
        }
        // The empty gap, not the bounding box, is centered on the lens.
        // An odd number of meters never needs a matching empty slot.
        lens = cameraCenter
        center = hardware ? cameraCenter + (rightWing - leftWing) / 2 : frame.midX
    }

    @MainActor init(screen: NSScreen, strip: StripMetrics, focused: Session?) {
        let focus = focused.map { row -> (agent: CGFloat, status: CGFloat) in
            let font = NSFont.systemFont(ofSize: 12, weight: .semibold)
            let agent = (row.agent as NSString).size(withAttributes: [.font: font]).width
            let status = (row.statusTitle as NSString).size(withAttributes: [.font: font]).width
            return (ceil(agent) + 36, ceil(status) + 36)
        }
        self.init(frame: screen.frame, safeTop: screen.safeAreaInsets.top,
                  leftWidth: screen.auxiliaryTopLeftArea?.width,
                  rightWidth: screen.auxiliaryTopRightArea?.width,
                  meters: strip.agents.map { strip.showUsage ? $0.stripWidth : 30 },
                  active: strip.activity != nil, focus: focus)
    }

    func layout(in screen: CGRect, card: CGSize?, scale: CGFloat) -> HUDLayout {
        // The body can be much wider on either side of the camera. Changes
        // to the meter row must not move the popup away from the lens.
        return HUDLayout.horizontal(in: screen, anchor: CGPoint(x: center, y: screen.maxY),
                                    size: CGSize(width: width, height: height),
                                    card: card, scale: scale, cardCenter: lens)
    }
}

/// AppKit screen coordinates. Snap the strip and popup independently before
/// computing their union. Rounding a shared frame and then centering its
/// children again in SwiftUI can shift the camera gap by one physical pixel.
struct HUDLayout: Equatable {
    let bar: CGRect
    let card: CGRect?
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

    func contains(_ point: CGPoint, expanded: Bool = true) -> Bool {
        bar.contains(point) || (expanded && card?.contains(point) == true)
    }

    private static func snap(_ value: CGFloat, _ scale: CGFloat) -> CGFloat {
        // Tie toward +infinity on both sides of a display's global origin.
        floor(value * scale + 0.5) / scale
    }

    static func horizontal(in area: CGRect, anchor: CGPoint, size: CGSize,
                           card: CGSize?, scale: CGFloat, cardCenter: CGFloat? = nil) -> Self {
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
        let popup = CGRect(x: origin(cardCenter ?? anchor.x, w),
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
}

enum EdgeDock {
    static func snap(cursor: CGPoint, in area: CGRect) -> Placement {
        let distances: [(Placement,CGFloat)] = [
            (.left,cursor.x - area.minX),(.right,area.maxX - cursor.x),(.top,area.maxY - cursor.y)
        ]
        guard let (side, distance) = distances.min(by: { $0.1 < $1.1 }),
              distance <= 42 else { return .floating }
        return side
    }

    static func rail(in area: CGRect, right: Bool, width: CGFloat, height: CGFloat) -> CGRect {
        CGRect(x: right ? area.maxX-width : area.minX, y: area.midY-height/2, width: width, height: height)
    }
}

/// Flush upper lip with rounded shoulders and a continuous black center.
struct TopSilhouette: Shape {
    func path(in r: CGRect) -> Path {
        var path = Path()
        let lip: CGFloat = 7, radius: CGFloat = 16
        path.move(to: CGPoint(x:r.minX,y:r.minY))
        path.addLine(to: CGPoint(x:r.maxX,y:r.minY))
        path.addQuadCurve(to: CGPoint(x:r.maxX-lip,y:r.minY+lip), control: CGPoint(x:r.maxX-lip,y:r.minY))
        path.addLine(to: CGPoint(x:r.maxX-lip,y:r.maxY-radius))
        path.addQuadCurve(to: CGPoint(x:r.maxX-lip-radius,y:r.maxY),control: CGPoint(x:r.maxX-lip,y:r.maxY))
        path.addLine(to: CGPoint(x:r.minX+lip+radius,y:r.maxY))
        path.addQuadCurve(to: CGPoint(x:r.minX+lip,y:r.maxY-radius),control: CGPoint(x:r.minX+lip,y:r.maxY))
        path.addLine(to: CGPoint(x:r.minX+lip,y:r.minY+lip))
        path.addQuadCurve(to: CGPoint(x:r.minX,y:r.minY),control: CGPoint(x:r.minX+lip,y:r.minY))
        path.closeSubpath()
        return path
    }
}

@MainActor
struct NotchStrip: View {
    @ObservedObject var hub: HubState
    let band: TopBand
    let focused: Session?

    private var status: some View {
        let state = hub.strip.activity
        return Group {
            if let state {
                VStack(spacing: 1) {
                    HStack(spacing: 3) {
                        Image(systemName: state.phase.symbol).font(.system(size: 10,weight: .bold))
                        Text(state.phase.label).font(.system(size: 11,weight: .semibold))
                    }.foregroundColor(state.phase.tint)
                    Text(state.fraction ?? state.agent)
                        .foregroundColor(.primary.opacity(0.82)).font(.system(size: 10,weight: .medium))
                }.lineLimit(1).minimumScaleFactor(0.7)
            } else {
                Image(nsImage: hub.icon).resizable().scaledToFit().frame(width: 28,height: 28)
            }
        }
        .frame(width: band.statusWidth, height: 34).clipped()
        .contentShape(Rectangle())
        .overlay(DragSurface(click: {
            if let state { hub.openIsland(state) } else { hub.openList(nil) }
        }, moved: { hub.moveHUD(false) }))
        .help("点按查看会话，拖动可贴靠屏幕边缘")
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(state?.phase.label ?? "显示会话"))
        .accessibilityAddTraits(.isButton)
        .accessibilityAction {
            if let state { hub.openIsland(state) } else { hub.openList(nil) }
        }
    }

    var body: some View {
        let agents = hub.strip.agents
        let split = min(band.split, agents.count)
        let widths = Dictionary(uniqueKeysWithValues: zip(agents.map(\.agent), band.slots))
        return HStack(spacing: 0) {
            HStack(spacing: 4) {
                if let row = focused {
                    HStack(spacing: 8) {
                        AgentLogo(agent: row.agent, side: 19)
                        Text(row.agent).font(.system(size: 12, weight: .semibold)).lineLimit(1)
                    }
                    .padding(.trailing, 9)
                    .overlay(DragSurface(click: { hub.collapse() }, moved: { hub.moveHUD(false) }))
                    .accessibilityElement(children: .combine)
                    .accessibilityAction { hub.collapse() }
                } else {
                    status
                    ForEach(Array(agents.prefix(split))) { item in
                        Quota(hub: hub, item: item, width: widths[item.agent] ?? 30)
                    }
                }
            }
            .padding(.leading, 16).frame(width: band.leftWing,alignment: .trailing).clipped()
            Color.clear.frame(width: band.gap).allowsHitTesting(false)
            HStack(spacing: 4) {
                if let row = focused {
                    Label(row.statusTitle, systemImage: row.symbol)
                        .font(.system(size: 12, weight: .medium)).foregroundColor(row.tint)
                        .lineLimit(1).padding(.leading, 9)
                } else {
                    ForEach(Array(agents.dropFirst(split))) { item in
                        Quota(hub: hub, item: item, width: widths[item.agent] ?? 30)
                    }
                }
                Button { hub.openList(nil) } label: {
                    Image(systemName: "list.bullet").font(.system(size: 13, weight: .semibold))
                        .foregroundColor(.primary.opacity(0.78)).frame(width: 32,height: 26)
                }.buttonStyle(.plain).help("全部智能体")
            }
            .padding(.trailing, 16).frame(width: band.rightWing,alignment: .leading).clipped()
        }
        .scaleEffect(x: 1, y: min(1,band.height / 34), anchor: .center)
        .frame(width: band.width,height: band.height)
        // Keep a physical camera cutout continuous, even in the light theme.
        .background {
            if band.gap > 4 { Color.black.clipShape(TopSilhouette()) }
            else { HubBarSurface(theme: hub.theme).clipShape(TopSilhouette()) }
        }
        .foregroundColor(band.gap > 4 ? Color.white : hub.theme.ink)
        .environment(\.colorScheme, band.gap > 4 ? .dark : hub.theme.scheme)
        .overlay(IslandRim(hub: hub, shape: TopSilhouette()))
        .contentShape(TopSilhouette())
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
                let layout = band.layout(in: screen, card: size, scale: scale)
                guard let popup = layout.card, screen.contains(layout.frame),
                      layout.bar == resting.bar, layout.bar.minY - popup.maxY == 4,
                      aligned(layout.frame, scale: scale) == layout.frame,
                      abs(popup.midX - (lens ?? screen.midX)) <= 0.5 / scale,
                      !layout.contains(CGPoint(x: popup.midX, y: popup.maxY + 2)),
                      !layout.contains(CGPoint(x: popup.midX, y: popup.midY), expanded: false),
                      layout.contains(CGPoint(x: popup.midX, y: popup.midY)) else { throw fail }
                let local = layout.local(layout.bar)
                let leading = layout.frame.minX + local.minX + band.leftWing
                guard local.minY == 0, leading == resting.bar.minX + band.leftWing else { throw fail }
                if let lens, abs(leading + band.gap / 2 - lens) > 0.5 / scale { throw fail }
            }
        }
    }

    static func run(_ hub: HubState, panel: FloatingPanel) throws {
        let fail = HubClient.Failure(message: "顶部灵动岛或侧边吸附位置不正确。")
        for screen in [CGRect(x: 0,y: 0,width: 1512,height: 982),
                       CGRect(x: -1728,y: 90,width: 1728,height: 1117),
                       CGRect(x: -683,y: -143,width: 1365,height: 901)] {
            for gap: CGFloat in [0, 180, 193, 226] {
                let left = (screen.width - gap) / 2 - 3
                let right = screen.width - left - gap
                let lens: CGFloat? = gap > 0 ? screen.minX + left + gap / 2 : nil
                let samples: [[CGFloat]] = [[], [30], [30,30], [30,30,30], [30,30,30,30], [73,30,88,30]]
                var last: CGFloat = 0
                for meters in samples {
                    let band = TopBand(frame: screen, safeTop: gap > 0 ? 36 : 0,
                                       leftWidth: gap > 0 ? left : nil, rightWidth: gap > 0 ? right : nil,
                                       meters: meters, active: false)
                    guard band.slots == meters, band.width > last,
                          band.width == band.gap + meters.reduce(CGFloat(96), { $0 + $1 + 4 })
                    else { throw fail }
                    last = band.width
                    guard band.height == (gap > 0 ? 36 : 38) else { throw fail }
                    try checkPixels(band, in: screen, lens: lens)
                }
                if gap > 0 {
                    let active = TopBand(frame: screen, safeTop: 36, leftWidth: left, rightWidth: right,
                                         meters: [73, 30, 88], active: true)
                    try checkPixels(active, in: screen, lens: lens)
                    let focused = TopBand(frame: screen, safeTop: 36, leftWidth: left, rightWidth: right,
                                          meters: [], active: true, focus: (109, 84))
                    try checkPixels(focused, in: screen, lens: lens)
                }
            }
            let safe = screen.insetBy(dx: 0, dy: 30)
            for scale: CGFloat in [1, 2] {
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
                      EdgeDock.snap(cursor: CGPoint(x:safe.midX,y:safe.midY),in:safe) == .floating
                else { throw fail }
            }
        }

        let strip = hub.strip
        let band = TopBand(frame: CGRect(x:0,y:0,width:1512,height:982), safeTop:37,
                           leftWidth:666,rightWidth:666,
                           meters:strip.agents.map { strip.showUsage ? $0.stripWidth : 30 },
                           active:strip.activity != nil)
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
