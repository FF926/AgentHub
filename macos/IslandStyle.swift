import AppKit
import SwiftUI

/// Visual themes are local presentation preferences. A theme change must
/// not re-open a thread or send an operation through a provider's bridge.
enum HubTheme: Int, CaseIterable, Identifiable {
    case lake = 0, porcelain, dusk, obsidian

    var id: Int { rawValue }
    static let storageKey = "appearanceThemeV1"
    static func saved(in defaults: UserDefaults = .standard) -> HubTheme {
        guard let raw = defaults.object(forKey: storageKey) as? Int else { return .dusk }
        return HubTheme(rawValue: raw) ?? .dusk
    }
    var name: String {
        switch self {
        case .lake: return "湖光"
        case .porcelain: return "瓷白"
        case .dusk: return "暮色"
        case .obsidian: return "黑曜"
        }
    }
    var scheme: ColorScheme { self == .porcelain ? .light : .dark }
    var backdrop: Color {
        switch self {
        case .lake: return Color(rgb: 0x101f26)
        case .porcelain: return Color(rgb: 0xf6f9fe)
        case .dusk: return Color(rgb: 0x22212d)
        case .obsidian: return Color(rgb: 0x17181b)
        }
    }
    var base: Color {
        switch self {
        case .lake: return Color(rgb: 0x0c171e)
        case .porcelain: return Color(rgb: 0xffffff)
        case .dusk: return Color(rgb: 0x191920)
        case .obsidian: return Color(rgb: 0x0d0e10)
        }
    }
    var send: Color {
        switch self {
        case .lake: return Color(rgb: 0x9df1cc)
        case .porcelain: return Color(rgb: 0x0066ee)
        case .dusk: return Color(rgb: 0xf8f8fb)
        case .obsidian: return Color(rgb: 0xf7f8fa)
        }
    }
    var detailWidth: CGFloat { self == .dusk ? 586 : 478 }
    func detailHeight(width: CGFloat, session: Session) -> CGFloat {
        let concise = session.history?.count == 1 &&
            (session.history?.first?.text.utf8.count ?? 1024) <= 500 && !session.pending
        if concise {
            // TextKit tables have cell insets and a terminating paragraph.
            // Budget for them before anchoring the transcript to its end,
            // so that a short summary above a small table stays in view.
            let rows = session.history?.first?.md?.tables?.reduce(0) { $0 + $1.count } ?? 0
            let tableRoom = min(80, CGFloat(rows) * 16)
            switch self {
            case .lake: return 448 + max(0, tableRoom - 48)
            case .porcelain, .obsidian: return 360 + tableRoom
            case .dusk: return (width < 560 ? 370 : 346) + tableRoom
            }
        }
        switch self {
        case .lake: return 554
        case .porcelain, .obsidian: return 450
        case .dusk: return width < 560 ? 468 : 402
        }
    }
    var ink: Color { self == .porcelain ? Color(rgb: 0x131722) : Color(rgb: 0xf7f8fa) }

    /// This is bundled decorative artwork. Never fetch session attachments
    /// from the network or represent the scenery as an agent's output.
    @MainActor static let scenery: NSImage? = {
        guard let url = Bundle.main.url(forResource: "Lake", withExtension: "jpg"),
              let image = NSImage(contentsOf: url), image.isValid else { return nil }
        return image
    }()
}

/// AppKit owns the live blur. No desktop captures or screen-reading
/// permissions are involved, and the foreground always stays sharp.
@MainActor
private struct GlassMaterial: NSViewRepresentable {
    func makeNSView(context: Context) -> NSVisualEffectView {
        let view = NSVisualEffectView(frame: .zero)
        view.material = .hudWindow
        view.blendingMode = .behindWindow
        view.state = .active
        view.appearance = NSAppearance(named: .darkAqua)
        return view
    }
    func updateNSView(_ nsView: NSVisualEffectView, context: Context) {}
}

@MainActor
private struct BlackGlass: View {
    @ObservedObject private var pictures = ThemePictures.shared
    @Environment(\.accessibilityReduceTransparency) private var opaque
    let compact: Bool

    init(compact: Bool = false) { self.compact = compact }

    var body: some View {
        ZStack {
            if opaque {
                HubTheme.obsidian.base
            } else {
                GlassMaterial()
                // Give the material a neutral black tint on bright desktops.
                Color.black.opacity(compact ? 0.61 : 0.55)
            }
            if let image = pictures.pictures[.obsidian] {
                GeometryReader { geo in
                    let radius: CGFloat = compact ? 9 : 20
                    Image(nsImage: image).resizable().scaledToFill()
                        .frame(width: geo.size.width + radius * 4, height: geo.size.height + radius * 4)
                        .clipped().blur(radius: radius)
                        .frame(width: geo.size.width, height: geo.size.height)
                        .clipped().opacity(opaque ? 0.14 : 0.32)
                }
                Color.black.opacity(0.25)
            }
            LinearGradient(colors: [.white.opacity(0.065), .clear, .black.opacity(0.15)],
                           startPoint: .topLeading, endPoint: .bottomTrailing)
        }
        .allowsHitTesting(false).accessibilityHidden(true)
    }
}

@MainActor
struct HubBarSurface: View {
    let theme: HubTheme
    var body: some View {
        if theme == .obsidian { BlackGlass(compact: true) }
        else { theme.backdrop }
    }
}

/// One material beneath the header, content and controls. The crisp lake
/// image stays inside the header. Only defocused artwork sits behind text.
@MainActor
struct HubSurface: View {
    let theme: HubTheme
    @ObservedObject private var pictures = ThemePictures.shared
    var accent: Color? = nil
    var coverHeight: CGFloat = 0
    @Environment(\.accessibilityReduceTransparency) private var opaque

    init(theme: HubTheme, accent: Color? = nil, coverHeight: CGFloat = 0) {
        self.theme = theme
        self.accent = accent
        self.coverHeight = coverHeight
    }

    private var light: Color { accent ?? Color(rgb: 0xb99aea) }
    private var wash: some View {
        ZStack {
            RadialGradient(colors: [light.opacity(0.31), .clear],
                           center: UnitPoint(x: 0.12, y: 0.03), startRadius: 0, endRadius: 244)
            RadialGradient(colors: [Color(rgb: 0xff9b94).opacity(0.34), .clear],
                           center: UnitPoint(x: 0.01, y: 0.02), startRadius: 0, endRadius: 118)
        }
    }
    var body: some View {
        ZStack(alignment: .top) {
            if theme == .obsidian {
                BlackGlass()
            } else {
                LinearGradient(colors: [theme.backdrop, theme.base],
                               startPoint: .topLeading, endPoint: .bottomTrailing)
                if theme == .lake, coverHeight > 0,
                   let image = pictures.pictures[.lake] ?? HubTheme.scenery {
                    GeometryReader { geometry in
                        Image(nsImage: image).resizable().scaledToFill()
                            .frame(width: geometry.size.width, height: coverHeight)
                            .clipped()
                            .overlay(LinearGradient(colors: [.black.opacity(0.72), .black.opacity(0.36), theme.backdrop],
                                                    startPoint: .top, endPoint: .bottom))
                    }
                } else if theme == .dusk {
                    wash.opacity(opaque ? 0.78 : 1)
                } else if !opaque {
                    RadialGradient(colors: [(theme == .lake ? Color(rgb: 0x3fada1) : Color(rgb: 0x8dc1fc))
                        .opacity(theme == .lake ? 0.18 : 0.12), .clear],
                        center: .topLeading, startRadius: 0, endRadius: 345)
                }
            }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

@MainActor
struct ThemeChoices: View {
    @ObservedObject var hub: HubState
    @ObservedObject private var pictures = ThemePictures.shared

    init(hub: HubState) { self.hub = hub }

    private func swatch(_ theme: HubTheme) -> some View {
        let chosen = hub.theme == theme
        let tile = RoundedRectangle(cornerRadius: 12, style: .continuous)
        return Button { hub.chooseTheme(theme) } label: {
            HubSurface(theme: theme, coverHeight: theme == .lake ? 78 : 0)
                .frame(maxWidth: .infinity).frame(height: 78)
                .overlay(alignment: .bottomLeading) {
                    HStack(spacing: 4) {
                        Text(theme.name).font(.system(size: 14, weight: .semibold))
                        Spacer(minLength: 0)
                        if chosen { Image(systemName: "checkmark.circle.fill") }
                    }.foregroundColor(theme.ink).padding(10)
                }
                .clipShape(tile)
                .overlay(tile.strokeBorder(chosen ? Color.blue : Color.primary.opacity(0.12),
                                           lineWidth: chosen ? 2 : 1))
                .contentShape(tile)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(Text(theme.name))
        .accessibilityAddTraits(chosen ? .isSelected : [])
    }

    var body: some View {
        VStack(spacing: 10) {
            HStack(spacing: 10) {
                ForEach(HubTheme.allCases) { theme in swatch(theme) }
            }
            if hub.theme == .lake || hub.theme == .obsidian {
                HStack(spacing: 10) {
                    Text(hub.theme == .lake ? "封面图片" : "毛玻璃背景")
                    Spacer()
                    if pictures.importing { ProgressView().controlSize(.small) }
                    if pictures.pictures[hub.theme] != nil {
                        Button("恢复默认") { pictures.reset(hub.theme) }.buttonStyle(.link)
                    }
                    Button("选择图片…") { pictures.choose(hub.theme) }
                }
                .disabled(pictures.importing)
            }
        }
        .alert("图片未更新", isPresented: Binding(
            get: { pictures.failure != nil },
            set: { if !$0 { pictures.failure = nil } }
        )) {
            Button("好", role: .cancel) { pictures.failure = nil }
        } message: {
            Text(pictures.failure ?? "")
        }
    }
}

extension IslandActivity.Phase {
    func breathRadius(when: Int, size: Int) -> CGFloat? {
        switch self {
        case .approval, .question: guard when == 1 || when == 3 else { return nil }
        case .running: guard when == 2 || when == 3 else { return nil }
        case .done: return nil
        }
        let radii: [CGFloat] = [4, 8, 13]
        return radii[min(2, max(0, size))]
    }
}

/// Animate only the clipped edge. Nothing changes the screen safe area,
/// hit targets, window bounds or progress readout.
@MainActor
struct IslandRim<S: Shape>: View {
    @ObservedObject var hub: HubState
    let shape: S
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    @AppStorage("rimPower") private var power = 1.0
    @AppStorage("rimPeriod") private var period = 2.8
    private func edge(_ tint: Color, _ radius: CGFloat) -> some View {
        TimelineView(.animation(minimumInterval: 1.0 / 24)) { _ in
            let t = ProcessInfo.processInfo.systemUptime.truncatingRemainder(dividingBy: period)
            let level = 0.5 - 0.5 * cos(2 * Double.pi * t / period)
            let spread = radius * CGFloat(0.52 + 0.48 * level)
            ZStack {
                shape.stroke(tint.opacity(0.22 + 0.53 * level), lineWidth: spread)
                    .blur(radius: spread * 0.42)
                shape.stroke(tint.opacity(0.16 + 0.46 * level), lineWidth: 2)
                shape.stroke(RadialGradient(colors: [Color.white.opacity(0.51), tint.opacity(0)],
                                            center: UnitPoint(x: CGFloat(0.15 + level * 0.7), y: 1),
                                            startRadius: 0, endRadius: 78), lineWidth: 2)
            }
            .clipShape(shape)
            .overlay(shape.stroke(tint.opacity(min(1, power * (0.12 + level * 0.48))), lineWidth: 2)
                .blur(radius: spread * 0.25))
            .opacity(min(1, power))
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    var body: some View {
        if power > 0, !hub.expanded, !hub.muted, !hub.panelAsleep, !reduceMotion, hub.rimMotionAllowed,
           let activity = hub.strip.activity,
           let radius = activity.phase.breathRadius(when: hub.option("breath_when"), size: hub.option("breath_size")) {
            edge(activity.accent, radius)
        }
    }
}
