import AppKit
import SwiftUI

/// These are loose, signed bundle resources, not Xcode asset-catalog names.
/// Resolve each file once. Never turn an untrusted session label into a path.
@MainActor
enum AppArtwork {
    private static let images: [String: NSImage] = {
        var loaded = [String: NSImage]()
        for name in ["codex", "claude", "zcode", "antigravity", "otter"] {
            loaded[name] = load(name, type: "png")
        }
        return loaded
    }()
    private static let finder = load("AgentHub", type: "icns")
    static let otter = images["otter"] ?? PetArtwork.image(0, 0)
        ?? NSWorkspace.shared.icon(forFile: Bundle.main.bundlePath)
    static let application = finder ?? otter

    static func provider(_ agent: String) -> NSImage? {
        switch agent.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "codex": return images["codex"]
        case "claude", "claude code": return images["claude"]
        case "zcode": return images["zcode"]
        case "antigravity", "antigravity app", "antigravity ide": return images["antigravity"]
        default: return nil
        }
    }

    private static func load(_ name: String, type: String) -> NSImage? {
        guard let url = Bundle.main.url(forResource: name, withExtension: type),
              let image = NSImage(contentsOf: url), image.isValid,
              let bitmap = image.cgImage(forProposedRect: nil, context: nil, hints: nil),
              visible(bitmap) else { return nil }
        image.isTemplate = false
        return image
    }

    /// Check actual contrast on the dark HUD. A valid but empty PNG would
    /// otherwise make both the quota ring and the session button anonymous.
    private static func visible(_ image: CGImage) -> Bool {
        guard image.width >= 12, image.height >= 12 else { return false }
        let bitmap = NSBitmapImageRep(cgImage: image)
        var lit = 0
        for y in 0..<12 {
            for x in 0..<12 {
                guard let p = bitmap.colorAt(x: (2 * x + 1) * image.width / 24,
                                             y: (2 * y + 1) * image.height / 24)?.usingColorSpace(.sRGB)
                else { continue }
                if p.alphaComponent > 0.35 && max(p.redComponent, p.greenComponent, p.blueComponent) > 0.40 {
                    lit += 1
                }
            }
        }
        return lit >= 8
    }

    static func menuImage() -> NSImage {
        // Never change the shared 192px image's point size to fit the menu bar.
        let icon = NSImage(size: NSSize(width: 18, height: 18))
        for rep in otter.representations { icon.addRepresentation(rep) }
        icon.isTemplate = false
        icon.accessibilityDescription = "AgentHub"
        return icon
    }

    static func check() throws {
        guard Bundle.main.object(forInfoDictionaryKey: "CFBundleIconFile") as? String == "AgentHub.icns",
              finder != nil, images["otter"] != nil,
              AgentInfo.names.allSatisfy({ provider($0) != nil }),
              provider("Antigravity App") === provider("Antigravity"),
              provider("OpenCode") == nil else {
            throw HubClient.Failure(message: "安装包没有可见的应用、桌宠或智能体图标。")
        }
        let status = menuImage()
        guard let bitmap = status.cgImage(forProposedRect: nil, context: nil, hints: nil),
              visible(bitmap), !status.isTemplate, status.size.width == 18 else {
            throw HubClient.Failure(message: "菜单栏水獭图标为空。")
        }
        for agent in AgentInfo.names + ["OpenCode"] {
            for size: CGFloat in [16, 23] {
                let logo = AgentLogo(agent: agent, side: size)
                let scale: CGFloat = size == 16 ? 1 : 2
                let host = NSHostingView(rootView: logo)
                guard host.fittingSize == NSSize(width: size, height: size) else {
                    throw HubClient.Failure(message: "智能体图标布局尺寸异常。")
                }
                if let source = provider(agent) {
                    guard let original = source.cgImage(forProposedRect: nil, context: nil, hints: nil),
                          let pixels = FeedbackChecks.bitmap(side: Int(size * scale), paint: { ctx, bounds in
                              ctx.interpolationQuality = .high
                              ctx.draw(original, in: bounds)
                          }), visible(pixels) else {
                        throw HubClient.Failure(message: "缩放后的智能体图标不可见。")
                    }
                } else if logo.monogram != "OC" {
                    throw HubClient.Failure(message: "OpenCode 图标回退不可用。")
                }
                guard FeedbackChecks.useSnapshot else { continue }
                let renderer = ImageRenderer(content: logo)
                renderer.scale = scale
                guard let image = renderer.cgImage, visible(image) else {
                    throw HubClient.Failure(message: "\(agent) 图标在 \(Int(size)) 点下不可见。")
                }
            }
        }
        print("AgentHub macOS signed Finder icon, otter, scaled pixels and fallback layout passed")
        print(FeedbackChecks.useSnapshot ? "Extra SwiftUI logo snapshots passed" :
              "Using CoreGraphics raster checks on the hosted Intel runner")
    }
}

@MainActor
struct AgentLogo: View {
    let agent: String
    let side: CGFloat
    var breathScale: CGFloat = 1.0
    var iconOpacity: Double = 1.0

    var monogram: String {
        let name = agent.trimmingCharacters(in: .whitespacesAndNewlines)
        if let short = Self.initials[name] { return short }
        return name.lowercased() == "opencode" ? "OC" : (name.first.map { String($0).uppercased() } ?? "?")
    }
    private static let initials = [
        "OpenCode": "OC",
        "MiMo Code": "Mi",
        "Gajae Code": "Gj",
        "CodeWhale": "CW",
        "Gemini CLI": "G",
        "Qwen Code": "Q",
        "Cursor": "Cu",
        "Copilot CLI": "Co",
        "CodeBuddy": "CB",
        "WorkBuddy": "WB",
        "WorkBuddy AI": "WA",
        "Pi": "π",
        "Oh My Pi": "Oπ",
        "OpenClaw": "Cl",
        "Droid": "D",
        "Grok Build": "Gr",
        "Kimi Code": "K",
        "Auggie": "Au",
        "Kilo Code": "Kl",
        "MiniMax Code": "MM",
        "Goose": "Go",
        "Qoder": "Qo",
        "Qoder CN": "QC",
        "Step Code": "St",
        "Raft": "Ra",
        "Cindy": "Ci",
        "Hermes": "H",
        "Amp": "A",
        "Mistral Vibe": "M",
        "Cline": "C",
        "Roo Code": "R",
        "DeepSeek Harness": "DS",
        "TRAE": "Tr",
        "TRAE CN": "TC",
        "TRAE CLI": "TL",
        "Kiro CLI": "Ki",
        "Devin CLI": "De",
        "iFlow CLI": "iF",
        "QoderWork": "QW",
        "QwenWork": "Qw",
    ]
    private var initialTint: Color {
        let colors: [UInt32] = [0x435481, 0x246c72, 0x675097, 0x355f95, 0x8c4c51, 0x346752]
        let index = agent.utf8.reduce(0) { ($0 + Int($1)) % colors.count }
        return Color(rgb: colors[index])
    }

    var body: some View {
        // 3× supersampled blur-free downsampling: render at 3× logical size and
        // scale smoothly by `(1/3) * breathScale` with zero blur filter.
        let superSide = side * 3
        let scale = (1.0 / 3.0) * breathScale
        return Group {
            if let image = AppArtwork.provider(agent) {
                Image(nsImage: image)
                    .renderingMode(.original)
                    .resizable()
                    .interpolation(.high)
                    .antialiased(true)
                    .scaledToFit()
                    .frame(width: superSide, height: superSide)
                    .scaleEffect(scale)
            } else {
                Text(monogram)
                    .font(.system(size: superSide * 0.51, weight: .bold, design: .rounded))
                    .lineLimit(1).minimumScaleFactor(0.7).foregroundColor(.white)
                    .frame(width: superSide, height: superSide)
                    .background(initialTint, in: RoundedRectangle(cornerRadius: superSide * 0.26))
                    .scaleEffect(scale)
            }
        }
        .opacity(iconOpacity)
        .frame(width: side, height: side).fixedSize().accessibilityHidden(true)
    }
}
