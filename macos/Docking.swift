import AppKit
import SwiftUI

/// The two auxiliary screen rectangles live in the top band beside the
/// camera. Use their *widths*, not global coordinates from another display.
struct TopBand: Equatable {
    let center: CGFloat
    let gap: CGFloat
    let height: CGFloat
    let wing: CGFloat
    let slot: CGFloat
    var width: CGFloat { gap + 2 * wing }

    init(frame: CGRect, safeTop: CGFloat, leftWidth: CGFloat?, rightWidth: CGFloat?, numbers: Bool) {
        let w = frame.width
        let left = leftWidth ?? 0, right = rightWidth ?? 0
        let camera = w - left - right
        let measured = left > 0 && right > 0 && camera > 0 && camera < w * 0.55
        let hardware = safeTop > 0 || measured
        // If AppKit temporarily omits either area during a display change,
        // keep a conservative, empty center until both metrics return.
        let reserve = measured ? camera : (hardware ? min(248, w * 0.38) : 0)
        center = measured ? frame.minX + left + camera / 2 : frame.midX
        gap = reserve > 0 ? ceil(reserve) + 12 : 4
        height = safeTop > 0 ? safeTop : 38
        let room = floor(min(center - frame.minX, frame.maxX - center) - gap / 2)
        let ideal: CGFloat = numbers ? 216 : 138
        wing = min(ideal, max(1,room))
        slot = max(26, floor((wing - 80) / 2))
    }

    @MainActor init(screen: NSScreen, numbers: Bool) {
        self.init(frame: screen.frame, safeTop: screen.safeAreaInsets.top,
                  leftWidth: screen.auxiliaryTopLeftArea?.width,
                  rightWidth: screen.auxiliaryTopRightArea?.width, numbers: numbers)
    }

    func frame(in screen: CGRect, cardWidth: CGFloat, extraHeight: CGFloat) -> CGRect {
        let w = max(width, cardWidth)
        let h = height + extraHeight
        return CGRect(x: max(screen.minX, min(center - w / 2, screen.maxX - w)),
                      y: screen.maxY - h, width: w, height: h)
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
        .frame(width: 54, height: 34).clipped()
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
        let split = agents.count / 2
        return HStack(spacing: 0) {
            HStack(spacing: 4) {
                if let row = hub.focusedConversation {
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
                        Quota(hub: hub, item: item, width: band.slot)
                    }
                }
            }
            .padding(.leading, 12).frame(width: band.wing,alignment: .trailing).clipped()
            Color.clear.frame(width: band.gap).allowsHitTesting(false)
            HStack(spacing: 4) {
                if let row = hub.focusedConversation {
                    Label(row.statusTitle, systemImage: row.symbol)
                        .font(.system(size: 12, weight: .medium)).foregroundColor(row.tint)
                        .lineLimit(1).padding(.leading, 9)
                } else {
                    ForEach(Array(agents.dropFirst(split))) { item in
                        Quota(hub: hub, item: item, width: band.slot)
                    }
                }
                Spacer(minLength: 0)
                Button { hub.openList(nil) } label: {
                    Image(systemName: "list.bullet").font(.system(size: 13, weight: .semibold))
                        .foregroundColor(.primary.opacity(0.78)).frame(width: 36,height: 26)
                }.buttonStyle(.plain).help("全部智能体")
            }
            .padding(.trailing, 15).frame(width: band.wing,alignment: .leading).clipped()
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
    static func run(_ hub: HubState, panel: FloatingPanel) throws {
        let fail = HubClient.Failure(message: "顶部灵动岛或侧边吸附位置不正确。")
        for screen in [CGRect(x: 0,y: 0,width: 1512,height: 982),
                       CGRect(x: -1728,y: 90,width: 1728,height: 1117)] {
            for gap: CGFloat in [0, 180, 226] {
                let left = (screen.width - gap) / 2 - 3
                let right = screen.width - left - gap
                for numbers in [false, true] {
                    let band = TopBand(frame: screen, safeTop: gap > 0 ? 36 : 0,
                                       leftWidth: gap > 0 ? left : nil, rightWidth: gap > 0 ? right : nil,
                                       numbers: numbers)
                    for extra: CGFloat in [0, 34, 514] {
                        let rect = band.frame(in: screen, cardWidth: extra > 0 ? 560 : 0, extraHeight: extra)
                        guard rect.maxY == screen.maxY, rect.midX == band.center,
                              screen.contains(rect), band.height == (gap > 0 ? 36 : 38), band.wing >= 2 * band.slot + 80
                        else { throw fail }
                        if gap > 0 {
                            guard rect.midX - band.gap/2 <= screen.minX + left,
                                  rect.midX + band.gap/2 >= screen.maxX - right else { throw fail }
                        }
                    }
                }
            }
            let safe = screen.insetBy(dx: 0, dy: 30)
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

        let band = TopBand(frame: CGRect(x:0,y:0,width:1512,height:982), safeTop:37,
                           leftWidth:666,rightWidth:666,numbers:true)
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
