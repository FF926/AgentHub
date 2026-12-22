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

/// Preserve the 0...2 preference. The small-radius end needs finer steps
/// than the end where even large shapes are already out of focus.
struct GlassTuning: Equatable {
    let fraction: Double
    let radius: Double
    init(strength: Double, compact: Bool = false) {
        let x = min(1, max(0, strength / 2))
        fraction = x
        radius = (compact ? 22 : 48) * x * (0.38 + 0.62 * x)
    }
    // Bring in the system tint smoothly at the low end. Once it is fully
    // present, the darkness stays fixed as the Gaussian radius increases.
    var material: Double {
        let t = min(1, fraction / 0.32)
        return t * t * (3 - 2 * t)
    }
    func tintAlpha(_ opacity: Double) -> Double { opacity * (1 - 0.36 * material) }
}

/// AppKit can rebuild its backdrop during layout, display and appearance
/// changes. Reapply only to this empty view, never to its text or controls.
@MainActor
final class AdjustableGlass: NSVisualEffectView {
    private(set) var appliedRadius: Double?
    private(set) var tuning = GlassTuning(strength: 0)

    func configure(_ next: GlassTuning, light: Bool) {
        let style: NSVisualEffectView.Material = light ? .popover : .hudWindow
        let name: NSAppearance.Name = light ? .aqua : .darkAqua
        tuning = next
        if material != style { material = style }
        if appearance?.name != name { appearance = NSAppearance(named: name) }
        refreshRadius()
    }
    override func layout() {
        super.layout()
        refreshRadius()
    }
    override func updateLayer() {
        super.updateLayer()
        refreshRadius()
    }
    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        guard window != nil else { return }
        // AppKit may install the backdrop after the first display pass.
        DispatchQueue.main.async { [weak self] in self?.refreshRadius() }
    }
    func refreshRadius() {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        let value = layer.map { hub_material_radius($0, tuning.radius) } ?? -1
        appliedRadius = value < 0 ? nil : value
        // Future system materials may not expose a Gaussian filter. Blend
        // the actual visual effect progressively, keeping the tint separate.
        let weight = CGFloat(value < 0 ? tuning.fraction : tuning.material)
        if abs(alphaValue - weight) > 0.00001 { alphaValue = weight }
    }
}

@MainActor
private final class GlassHost: NSView {
    let effect = AdjustableGlass(frame: .zero)
    override func layout() {
        super.layout()
        if effect.frame != bounds { effect.frame = bounds }
        effect.refreshRadius()
    }
}

@MainActor
private struct GlassMaterial: NSViewRepresentable {
    let light: Bool
    let tuning: GlassTuning
    func makeNSView(context: Context) -> GlassHost {
        // Keep SwiftUI's opacity and the backdrop's opacity independent.
        let host = GlassHost(frame: .zero)
        let effect = host.effect
        effect.blendingMode = .behindWindow
        effect.state = .active
        effect.wantsLayer = true
        effect.autoresizingMask = [.width, .height]
        host.addSubview(effect)
        return host
    }
    func updateNSView(_ view: GlassHost, context: Context) {
        view.effect.configure(tuning, light: light)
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

    var body: some View {
        let tuning = GlassTuning(strength: opaque ? 0 : strength, compact: compact)
        let theme = HubTheme.obsidian
        ZStack {
            if !swatch && tuning.fraction > 0 {
                GlassMaterial(light: theme.scheme == .light, tuning: tuning)
            }
            theme.backdrop.opacity(opaque || swatch ? 1 : tuning.tintAlpha(alpha))
            if let image = pictures.pictures[.obsidian] {
                GeometryReader { geo in
                    // A fixed crop avoids zooming the picture during a drag.
                    let radius = CGFloat(tuning.radius) * (swatch ? 0.16 : 1)
                    Image(nsImage: image).resizable().scaledToFill()
                        .frame(width: geo.size.width, height: geo.size.height)
                        .clipped().blur(radius: radius)
                        .clipped().opacity(opaque ? 0.08 : 0.22)
                }
            } else if swatch && !opaque {
                // A little detail makes the slider legible even on a solid desktop.
                HStack(spacing: 3) {
                    ForEach(0..<4, id: \.self) { index in
                        Capsule().fill(theme.ink.opacity(0.17 + Double(index) * 0.08))
                            .frame(width: 4, height: CGFloat([10, 20, 26, 16][index]))
                    }
                }.blur(radius: CGFloat(tuning.radius) * 0.18)
                    .offset(x: 9).accessibilityHidden(true)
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
        .background {
            // Diffuse the desktop beneath the entire translucent card. Keep
            // the title, transcript and editor on the same uninterrupted plane.
            if !opaque && theme != .obsidian && alpha < 1 {
                GlassMaterial(light: theme.scheme == .light, tuning: GlassTuning(strength: 1.4))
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
            Group {
                if theme == .obsidian { BlackGlass(swatch: true) }
                else { HubSurface(theme: theme, coverHeight: theme == .lake ? 78 : 0) }
            }
                .environment(\.materialAlpha, 1)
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

/// Limit the width of short choices, even when the settings window grows.
/// The selected background slides independently of the text and hit areas.
struct SettingSegments<Value: Hashable>: View {
    let title: String
    @Binding var selection: Value
    let options: [(Value, String)]
    let theme: HubTheme
    var symbols: [String] = []
    @Namespace private var highlight
    @State private var hover: Value?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @AppStorage("advancedMotion") private var motion = true

    private var custom: Bool { Palette.read(theme, "button") != nil }
    private var fill: Color {
        if custom { return theme.send }
        return theme.scheme == .dark ? Color.white.opacity(0.19) : .white
    }
    private func item(_ index: Int) -> some View {
        let (value, label) = options[index]
        let selected = selection == value
        let shape = RoundedRectangle(cornerRadius: 7, style: .continuous)
        return Button {
            if !selected { selection = value }
        } label: {
            HStack(spacing: 5) {
                if symbols.indices.contains(index) {
                    Image(systemName: symbols[index]).font(.system(size: 11)).accessibilityHidden(true)
                }
                Text(label).font(.system(size: 12, weight: selected ? .semibold : .regular))
                    .lineLimit(1).minimumScaleFactor(0.85)
            }
            .foregroundColor(selected && custom ? theme.buttonInk : theme.ink)
            .opacity(selected || hover == value ? 1 : 0.73)
            .frame(maxWidth: .infinity, minHeight: 26)
            .background {
                if selected {
                    shape.fill(fill)
                        .overlay(shape.strokeBorder(Color.primary.opacity(0.10), lineWidth: 0.5))
                        .shadow(color: .black.opacity(0.12), radius: 1, y: 1)
                        .matchedGeometryEffect(id: "selection", in: highlight)
                } else if hover == value {
                    shape.fill(Color.primary.opacity(0.065))
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { inside in
            if inside { hover = value } else if hover == value { hover = nil }
        }
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
    var body: some View {
        HStack(spacing: 10) {
            Text(title).fixedSize().accessibilityHidden(true)
            Spacer(minLength: 0)
            HStack(spacing: 2) {
                ForEach(options.indices, id: \.self) { item($0) }
            }
            .padding(3)
            .frame(maxWidth: options.count == 2 ? 168 : 296)
            .layoutPriority(1)
            .background(Color.black.opacity(theme.scheme == .dark ? 0.26 : 0.065),
                        in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .animation(motion && !reduceMotion ? .easeOut(duration: 0.15) : nil, value: selection)
            .onMoveCommand { direction in
                guard let index = options.firstIndex(where: { $0.0 == selection }),
                      direction == .left || direction == .right else { return }
                let next = index + (direction == .right ? 1 : -1)
                if options.indices.contains(next) { selection = options[next].0 }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(Text(title))
        }
    }
}

struct SettingSwitch: View {
    let title: String
    @Binding var isOn: Bool

    var body: some View {
        HStack(spacing: 10) {
            Text(title).frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle()).onTapGesture { isOn.toggle() }
                .accessibilityHidden(true)
            Toggle(title, isOn: $isOn).labelsHidden().toggleStyle(.switch).controlSize(.small)
        }
        .frame(minHeight: 24)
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
                Text("#" + components.map { String(format: "%02X", Int($0.rounded())) }.joined())
                    .font(.system(size: 12, design: .monospaced)).textSelection(.enabled)
                SettingSegments(title: "调色", selection: $field,
                                options: [("base", "背景"), ("button", "按钮"), ("ink", "文字")],
                                theme: hub.theme)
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
                              readout: glass <= 0 ? "关闭" : String(format: "%.0f%%", glass * 50))
                    .help("拖动可调节背景模糊程度。关闭后仍保留设定的不透明度。系统限制模糊时使用渐变混合。")
            }
        }.onChange(of: size) { _ in hub.layout() }
    }
}
