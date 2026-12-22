import AppKit
import SwiftUI

/// Visual themes are local presentation preferences. A theme change must
/// not re-open a thread or send an operation through a provider's bridge.
enum HubTheme: Int, CaseIterable, Identifiable {
    case lake = 0, porcelain, dusk, obsidian

    var id: Int { rawValue }
    static let storageKey = "appearanceThemeV1"
    static func saved(in defaults: UserDefaults = .standard) -> HubTheme {
        guard let raw = defaults.object(forKey: storageKey) as? Int else { return .obsidian }
        return HubTheme(rawValue: raw) ?? .obsidian
    }
    var name: String {
        switch self {
        case .lake: return "湖光"
        case .porcelain: return "瓷白"
        case .dusk: return "暮色"
        case .obsidian: return "黑曜"
        }
    }
    var scheme: ColorScheme { Palette.isLight(NSColor(backdrop)) ? .light : .dark }
    var buttonInk: Color { Palette.isLight(NSColor(send)) ? .black : .white }
    var customBase: Color? { Palette.read(self,"base").map { Color(nsColor: $0) } }
    var backdrop: Color {
        if let customBase { return customBase }
        switch self {
        case .lake: return Color(rgb: 0x101f26)
        case .porcelain: return Color(rgb: 0xf6f9fe)
        case .dusk: return Color(rgb: 0x22212d)
        case .obsidian: return Color(rgb: 0x0d0d0e)
        }
    }
    var base: Color {
        if let customBase { return customBase }
        switch self {
        case .lake: return Color(rgb: 0x0c171e)
        case .porcelain: return Color(rgb: 0xffffff)
        case .dusk: return Color(rgb: 0x191920)
        case .obsidian: return Color(rgb: 0x0d0d0e)
        }
    }
    var send: Color {
        if let c = Palette.read(self,"button") { return Color(nsColor:c) }
        switch self {
        case .lake: return Color(rgb: 0x9df1cc)
        case .porcelain: return Color(rgb: 0x0066ee)
        case .dusk: return Color(rgb: 0xf8f8fb)
        case .obsidian: return Color(rgb: 0xf7f8fa)
        }
    }
    var detailWidth: CGFloat { 478 }
    func detailHeight(width: CGFloat, session: Session) -> CGFloat {
        let concise = session.history?.count == 1 &&
            (session.history?.first?.text.utf8.count ?? 1024) <= 500 && !session.pending
        if concise {
            // TextKit tables have cell insets and a terminating paragraph.
            // Budget for them before anchoring the transcript to its end,
            // so that a short summary above a small table stays in view.
            let rows = session.history?.first?.md?.tables?.reduce(0) { $0 + $1.count } ?? 0
            let tableRoom = min(80, CGFloat(rows) * 16)
            return 360 + tableRoom
        }
        return 450
    }
    var ink: Color {
        if let c = Palette.read(self,"ink") { return Color(nsColor:c) }
        if self == .obsidian && customBase == nil { return Color(rgb: 0xf5f5f6) }
        return scheme == .light ? .black : .white
    }
    var controlTint: Color {
        if let c = Palette.read(self, "button") { return Color(nsColor: c) }
        return self == .obsidian ? Color.primary.opacity(0.74) : .accentColor
    }
    var settingsFill: Color {
        self == .obsidian ? Color.primary.opacity(0.042) : .card
    }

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
    let light: Bool
    func makeNSView(context: Context) -> NSVisualEffectView {
        let view = NSVisualEffectView(frame: .zero)
        view.blendingMode = .behindWindow
        view.state = .active
        return view
    }
    func updateNSView(_ view: NSVisualEffectView, context: Context) {
        let material: NSVisualEffectView.Material = light ? .popover : .hudWindow
        if view.material != material { view.material = material }
        let name: NSAppearance.Name = light ? .aqua : .darkAqua
        if view.appearance?.name != name { view.appearance = NSAppearance(named: name) }
    }
}

// The popup and the strip have independent settings. Leave text, badges and
// input controls at full contrast, including during a live slider drag.
private struct MaterialAlphaKey: EnvironmentKey {
    static let defaultValue: Double = 1
}
extension EnvironmentValues {
    var materialAlpha: Double {
        get { self[MaterialAlphaKey.self] }
        set { self[MaterialAlphaKey.self] = min(1, max(0.3, newValue)) }
    }
}

@MainActor
private struct BlackGlass: View {
    @ObservedObject private var pictures = ThemePictures.shared
    @Environment(\.accessibilityReduceTransparency) private var opaque
    @AppStorage("glassStrength") private var strength = 1.0
    @Environment(\.materialAlpha) private var alpha
    let compact: Bool
    let swatch: Bool

    init(compact: Bool = false, swatch: Bool = false) {
        self.compact = compact
        self.swatch = swatch
    }

    // Leave the live blur at full coverage. Fading the NSVisualEffectView
    // itself makes sharp text behind the window bleed through the blur.
    var body: some View {
        let amount = opaque ? 0 : min(2, max(0, strength))
        let theme = HubTheme.obsidian
        let custom = theme.customBase
        let live = !swatch && amount > 0
        let tint = live ? (custom ?? Color.black) : theme.backdrop
        let transmission = live ? amount * (compact ? 0.25 : 0.30) : 0
        let density = opaque || swatch ? 1 : alpha * (1 - transmission)
        ZStack {
            if live { GlassMaterial(light: theme.scheme == .light) }
            tint.opacity(density)
            if let image = pictures.pictures[.obsidian] {
                GeometryReader { geo in
                    let radius: CGFloat = (compact ? 9 : 20) * CGFloat(amount)
                    Image(nsImage: image).resizable().scaledToFill()
                        .frame(width: geo.size.width + radius * 4, height: geo.size.height + radius * 4)
                        .clipped().blur(radius: radius)
                        .frame(width: geo.size.width, height: geo.size.height)
                        .clipped().opacity(opaque ? 0.08 : 0.22)
                }
            }
        }
        .allowsHitTesting(false).accessibilityHidden(true)
    }
}

@MainActor
struct HubBarSurface: View {
    let theme: HubTheme
    @ObservedObject private var pictures = ThemePictures.shared
    @Environment(\.materialAlpha) private var alpha
    @Environment(\.accessibilityReduceTransparency) private var opaque
    var body: some View {
        if theme == .obsidian { BlackGlass(compact: true) }
        else { theme.backdrop.opacity(opaque ? 1 : alpha) }
    }
}

/// One material beneath the header, content and controls. The crisp lake
/// image stays inside the header. Only defocused artwork sits behind text.
@MainActor
struct HubSurface: View {
    let theme: HubTheme
    @Environment(\.materialAlpha) private var alpha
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
            } else if let base = theme.customBase { base }
            else {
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
        .opacity(opaque || theme == .obsidian ? 1 : alpha)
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
            Group {
                if theme == .obsidian { BlackGlass(swatch: true) }
                else { HubSurface(theme: theme, coverHeight: theme == .lake ? 78 : 0) }
            }
                .frame(maxWidth: .infinity).frame(height: hub.theme == .obsidian ? 48 : 78)
                .overlay(alignment: .bottomLeading) {
                    HStack(spacing: 4) {
                        Text(theme.name).font(.system(size: 14, weight: .semibold))
                        Spacer(minLength: 0)
                        if chosen { Image(systemName: "checkmark.circle.fill") }
                    }.foregroundColor(theme.ink).padding(10)
                }
                .clipShape(tile)
                .overlay(tile.strokeBorder(chosen ? hub.theme.controlTint : Color.primary.opacity(0.13),
                                           lineWidth: chosen ? 1.5 : 0.75))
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
            shape.stroke(tint.opacity(min(1, power * (0.22 + 0.53 * level))), lineWidth: spread)
                .blur(radius: spread * 0.42)
                .clipShape(shape)
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    var body: some View {
        if power > 0, !hub.expanded, !hub.muted, !hub.panelAsleep, !reduceMotion, hub.rimMotionAllowed,
           let activity = hub.strip.activity,
           activity.phase.breathRadius(when: hub.option("breath_when"), size: hub.option("breath_size")) != nil {
            edge(activity.accent, CGFloat(hub.adjustment(.radius)))
        }
    }
}

enum Palette {
    static func key(_ theme: HubTheme, _ field: String) -> String {
        "hud.palette.\(theme.rawValue).\(field)"
    }
    static func read(_ theme: HubTheme, _ field: String) -> NSColor? {
        guard let v = UserDefaults.standard.array(forKey:key(theme,field)) as? [Double], v.count == 3 else { return nil }
        return NSColor(srgbRed:v[0], green:v[1], blue:v[2], alpha:1)
    }
    static func isLight(_ color:NSColor) -> Bool {
        guard let c = color.usingColorSpace(.sRGB) else { return false }
        func linear(_ v:CGFloat) -> Double {
            let x = Double(v)
            return x <= 0.04045 ? x / 12.92 : pow((x + 0.055)/1.055, 2.4)
        }
        return 0.2126*linear(c.redComponent) + 0.7152*linear(c.greenComponent) + 0.0722*linear(c.blueComponent) > 0.179
    }
}

/// Keep the readout outside the track so dragging never shifts its endpoints.
/// Only fixed presets have tick marks. Fine controls snap in the binding.
struct SettingSlider: View {
    @Environment(\.hubButton) private var accent
    let title: String
    @Binding var value: Double
    let limits: ClosedRange<Double>
    var step: Double = 0.01
    var readout: String? = nil
    var tint: Color? = nil

    private var position: Binding<Double> {
        Binding(get: { min(limits.upperBound, max(limits.lowerBound, value)) }, set: { raw in
            let increment = ((raw - limits.lowerBound) / step).rounded()
            let next = min(limits.upperBound, max(limits.lowerBound, limits.lowerBound + increment * step))
            if abs(next - value) > 0.000001 { value = next }
        })
    }
    var body: some View {
        let label = readout ?? String(format: "%.0f%%", value * 100)
        return HStack(spacing: 10) {
            Text(title).frame(width: 98, alignment: .leading).accessibilityHidden(true)
            Group {
                if limits.upperBound - limits.lowerBound <= 6 * step {
                    Slider(value: position, in: limits, step: step)
                } else {
                    Slider(value: position, in: limits)
                }
            }
            .tint(tint ?? accent ?? .accentColor)
            .accentColor(tint ?? accent)
            .accessibilityLabel(Text(title))
            .accessibilityValue(Text(label))
            Text(label).font(.system(size: 12, weight: .medium)).monospacedDigit()
                .lineLimit(1).minimumScaleFactor(0.88)
                .frame(width: 66, alignment: .trailing).accessibilityHidden(true)
        }
    }
}

@MainActor
struct PaletteControls: View {
    @ObservedObject var hub: HubState
    @State private var field = "base"
    @State private var expanded = false
    private func change(_ fields:[String], _ color:Color? = nil) {
        let defaults = UserDefaults.standard
        for field in fields {
            let key = Palette.key(hub.theme,field)
            if let color, let c = NSColor(color).usingColorSpace(.sRGB) {
                defaults.set([Double(c.redComponent),Double(c.greenComponent),Double(c.blueComponent)],forKey:key)
            } else { defaults.removeObject(forKey:key) }
        }
        // The same theme can change tint without changing its ID. Refresh
        // material views (including swatches) without re-laying out the HUD.
        if fields.contains("base") { ThemePictures.shared.objectWillChange.send() }
        hub.objectWillChange.send()
    }
    private func picker(_ label:String, _ field:String, _ value:Color) -> some View {
        ColorPicker(label,selection:Binding(get:{ value },set:{ change([field],$0) }),supportsOpacity:false).fixedSize()
    }
    private var components: [Double] {
        let color: Color
        switch field {
        case "button": color = hub.theme.send
        case "ink": color = hub.theme.ink
        default: color = hub.theme.backdrop
        }
        guard let c = NSColor(color).usingColorSpace(.sRGB) else { return [0, 0, 0] }
        return [c.redComponent, c.greenComponent, c.blueComponent].map { min(255, max(0, Double($0) * 255)) }
    }
    private func channel(_ title: String, _ index: Int, _ tint: Color) -> some View {
        let binding = Binding<Double>(get: { components[index] }, set: { value in
            var rgb = components
            rgb[index] = value
            change([field], Color(.sRGB, red: rgb[0] / 255, green: rgb[1] / 255, blue: rgb[2] / 255))
        })
        return SettingSlider(title: title, value: binding, limits: 0...255, step: 1,
                             readout: String(Int(components[index].rounded())), tint: tint)
    }
    private var mixer: some View {
        VStack(spacing: 10) {
            HStack {
                Picker("调节颜色", selection: $field) {
                    Text("背景").tag("base")
                    Text("按钮").tag("button")
                    Text("文字").tag("ink")
                }.labelsHidden().pickerStyle(.segmented)
                Text("#" + components.map { String(format: "%02X", Int($0.rounded())) }.joined())
                    .font(.system(size: 12, design: .monospaced)).textSelection(.enabled)
            }
            channel("红色", 0, .red)
            channel("绿色", 1, .green)
            channel("蓝色", 2, .blue)
        }.padding(.top, 8)
    }
    var body: some View {
        VStack(alignment: .leading, spacing: 11) {
            HStack(spacing: 10) {
                picker("背景", "base", hub.theme.backdrop)
                picker("按钮", "button", hub.theme.send)
                picker("文字", "ink", hub.theme.ink)
                Spacer(minLength: 0)
                Button("自动黑白") { change(["ink"]) }.buttonStyle(.link)
                    .disabled(Palette.read(hub.theme, "ink") == nil)
            }
            HStack {
                Button { expanded.toggle() } label: {
                    HStack(spacing: 6) {
                        Image(systemName: expanded ? "chevron.down" : "chevron.right")
                            .font(.caption).frame(width: 10)
                        Text("RGB 调色")
                    }.contentShape(Rectangle())
                }.buttonStyle(.plain).accessibilityValue(expanded ? "已展开" : "已折叠")
                Spacer()
                Button("恢复配色") { change(["base", "ink", "button"]) }.buttonStyle(.link)
            }
            if expanded { mixer }
        }.padding(14).background(hub.theme.settingsFill, in: RoundedRectangle(cornerRadius: 13, style: .continuous))
    }
}

private struct HubButtonKey: EnvironmentKey { static let defaultValue: Color? = nil }
extension EnvironmentValues {
    var hubButton:Color? {
        get { self[HubButtonKey.self] }
        set { self[HubButtonKey.self] = newValue }
    }
}
struct HubPrimary: ViewModifier {
    @Environment(\.hubButton) var custom
    func body(content:Content) -> some View {
        if let custom {
            content.buttonStyle(.borderedProminent).tint(custom)
                .foregroundColor(Palette.isLight(NSColor(custom)) ? .black : .white)
        } else { content.buttonStyle(.borderedProminent).tint(.blue) }
    }
}

@MainActor struct PopupControls: View {
    @ObservedObject var hub: HubState
    @AppStorage("popupScale") private var size = 1.0
    @AppStorage("cardAlpha") private var opacity = 1.0
    @AppStorage("glassStrength") private var glass = 1.0

    private func reset() {
        size = 1
        opacity = 1
        if hub.theme == .obsidian { glass = 1 }
        hub.setAdjustments([.enter: 70, .leave: 150, .dismiss: 0])
    }
    var body: some View {
        VStack(alignment: .leading, spacing: 11) {
            HStack {
                Text("弹窗与聊天").font(.headline)
                Spacer()
                Button("重置滑块", action: reset).buttonStyle(.link)
            }
            SettingSlider(title: "弹窗大小", value: $size, limits: 0.9...1.4)
            SettingSlider(title: "弹窗不透明度", value: $opacity, limits: 0.3...1)
            if hub.theme == .obsidian {
                // Keep the original 0...2 preference and show the same scale as Windows.
                SettingSlider(title: "毛玻璃强度", value: $glass, limits: 0...2, step: 0.02,
                              readout: String(format: "%.0f%%", glass * 50))
                    .help("桌面模糊由 macOS 控制。滑块调节玻璃材质的混合强度和背景图片的模糊程度。")
            }
        }.onChange(of: size) { _ in hub.layout() }
    }
}
