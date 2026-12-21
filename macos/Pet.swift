import AppKit
import ImageIO
import SwiftUI
import UniformTypeIdentifiers

enum PetMood: Int, CaseIterable {
    // The first five raw values are persisted in existing per-pet preferences.
    case idle, working, waiting, done, celebrate, sleep, upgrade
    var title: String { ["空闲", "进行中", "等待中", "完成", "庆祝", "睡眠", "升级"][rawValue] }
    var defaultClip: Int { [0, 7, 6, 3, 4, 0, 4][rawValue] }

    static func current(_ pose: UInt8, celebrating: Bool = false) -> PetMood {
        switch pose {
        case 1...3: return .working
        case 4, 7: return .waiting
        case 5: return celebrating ? .celebrate : .done
        case 6: return .sleep
        default: return .idle
        }
    }
}

@MainActor enum CompanionSheet {
    static let key="AgentHub.selectedSheet"
    static var revision=0
    static let counts = [6,8,8,4,5,8,6,6,6]
    static let sheetNames = ["待机", "向右跑", "向左跑", "挥手", "跳跃", "失败", "等待", "工作", "审核"]
    static let characters = ["水獭", "大肥鱼", "小码", "橘团", "双星"]
    private static var character = -1
    private static var preferenceKey: String {
        let id = image == nil ? "builtin-\(character)" : UserDefaults.standard.url(forKey: key)?.path ?? ""
        return "AgentHub.petClips." + id
    }
    private static var bindings = loadBindings()

    private static func loadBindings() -> [String: Int] {
        guard !CommandLine.arguments.contains("--smoke-test") else { return [:] }
        return (UserDefaults.standard.dictionary(forKey: preferenceKey) as? [String: Int] ?? [:])
            .filter { counts.indices.contains($0.value) }
    }

    static func syncCharacter(_ value: Int) {
        guard character != value else { return }
        character = value
        if image == nil { bindings = loadBindings(); revision &+= 1 }
        else { migrateIdleRow() }
    }

    static func row(_ mood: PetMood) -> Int {
        bindings[String(mood.rawValue)] ?? mood.defaultClip
    }

    static var animatedSleep: Bool { bindings[String(PetMood.sleep.rawValue)] != nil }
    static func selectedRow(_ mood: PetMood) -> Int? {
        if mood == .sleep && image == nil && !animatedSleep { return nil }
        return row(mood)
    }

    static func bind(_ mood: PetMood, to index: Int?) {
        if let index, !counts.indices.contains(index) { return }
        bindings[String(mood.rawValue)] = index
        if !CommandLine.arguments.contains("--smoke-test") {
            UserDefaults.standard.set(bindings, forKey: preferenceKey)
        }
        revision &+= 1
    }

    private static func migrateIdleRow() {
        let defaults = UserDefaults.standard
        guard image != nil, !CommandLine.arguments.contains("--smoke-test"),
              let old = defaults.object(forKey: "AgentHub.idleRow") as? Int else { return }
        if bindings["0"] == nil { bind(.idle, to: old) }
        defaults.removeObject(forKey: "AgentHub.idleRow")
    }
    static var image:CGImage? = {
        guard !CommandLine.arguments.contains("--smoke-test"),
              let url=UserDefaults.standard.url(forKey:key) else {return nil}
        return try? read(url)
    }()
    nonisolated static func bytesForSheet(_ url:URL) throws -> Data {
        let bad=CocoaError(.fileReadCorruptFile)
        func bytes(_ file:URL,_ limit:Int)throws -> Data {
            let attrs=try file.resourceValues(forKeys:[.isRegularFileKey,.isSymbolicLinkKey,.fileSizeKey])
            guard file.isFileURL,attrs.isRegularFile==true,attrs.isSymbolicLink != true,
                  let size=attrs.fileSize,size>0,size<=limit else {throw bad}
            return try Data(contentsOf:file)
        }
        var sheet=url
        if url.pathExtension.lowercased()=="json" {
            guard let info=try JSONSerialization.jsonObject(with:bytes(url,131072)) as? [String:Any] else {throw bad}
            let name=info["spritesheetPath"] as? String ?? "spritesheet.webp"
            guard !name.contains("/"),!name.contains("\\"),!name.contains("..") else {throw bad}
            sheet=url.deletingLastPathComponent().appendingPathComponent(name)
        }
        guard ["webp","png"].contains(sheet.pathExtension.lowercased()) else {throw bad}
        return try bytes(sheet,16777216)
    }
    nonisolated static func read(_ url: URL) throws -> CGImage {
        try decode(bytesForSheet(url))
    }
    nonisolated static func decode(_ data:Data)throws -> CGImage {
        let bad=CocoaError(.fileReadCorruptFile)
        guard let src=CGImageSourceCreateWithData(data as CFData,nil),
              let meta=CGImageSourceCopyPropertiesAtIndex(src,0,nil) as? [CFString:Any],
              let type = CGImageSourceGetType(src), [UTType.png.identifier, UTType.webP.identifier].contains(type as String),
              let w=meta[kCGImagePropertyPixelWidth] as? Int,let h=meta[kCGImagePropertyPixelHeight] as? Int,
              w%8==0,h%9==0,w>=128,h>=144,w<=3072,h<=3744,
              let cg=CGImageSourceCreateImageAtIndex(src,0,nil) else {throw bad}
        return cg
    }
    static func select(_ url:URL?) throws {
        image=try url.map {try read($0)}
        if let url {UserDefaults.standard.set(url,forKey:key)}
        else {UserDefaults.standard.removeObject(forKey:key)}
        bindings = loadBindings()
        revision += 1
    }

    static func clip(_ row: Int, tick: Int) -> NSImage? {
        if let image { return tile(image, row, tick) }
        return nativeClip(row, tick: tick)
    }

    static func nativeClip(_ row: Int, tick: Int) -> NSImage? {
        PetArtwork.nativeClip(UInt8(row), UInt8(tick % counts[row]))
    }

    static func assignment(_ mood: PetMood) -> Int? {
        if image != nil || [PetMood.celebrate, .done, .sleep, .upgrade].contains(mood) { return selectedRow(mood) }
        return bindings[String(mood.rawValue)]
    }
    static func tile(_ image:CGImage,_ row:Int,_ tick:Int)->NSImage? {
        let count=counts[row]
        let col=tick%count
        let w=image.width/8,h=image.height/9
        guard let tile=image.cropping(to:CGRect(x:col*w,y:row*h,width:w,height:h)) else {return nil}
        return NSImage(cgImage:tile,size:NSSize(width:w,height:h))
    }

    nonisolated static func exportData(from url: URL? = nil) throws -> Data {
        let data: Data
        if let url {
            data = try bytesForSheet(url)
        } else {
            data = PetPacks.builtinSheet()
        }
        _ = try decode(data)
        return data
    }

    // A tile cropped directly from the sheet retains the full image. Store
    // only an independent 64 px thumbnail for each visible library card.
    nonisolated static func thumbnail(_ url: URL) -> CGImage? {
        guard let sheet = try? read(url),
              let frame = sheet.cropping(to: CGRect(x: 0, y: 0, width: sheet.width / 8, height: sheet.height / 9)),
              let canvas = CGContext(data: nil, width: 64, height: 64, bitsPerComponent: 8, bytesPerRow: 0,
                                     space: CGColorSpaceCreateDeviceRGB(),
                                     bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return nil }
        let scale = 64 / CGFloat(max(frame.width, frame.height))
        let w = CGFloat(frame.width) * scale, h = CGFloat(frame.height) * scale
        canvas.interpolationQuality = .none
        canvas.draw(frame, in: CGRect(x: (64 - w) / 2, y: (64 - h) / 2, width: w, height: h))
        return canvas.makeImage()
    }
}

/// The core selects the pose. Only the native window knows when the user
/// interacted with it, whether it is visible and what motion is appropriate.
enum MotionPolicy: Equatable {
    case normal, economical, still

    static func resolve(mode: String, reduced: Bool, lowPower: Bool) -> Self {
        if reduced || mode == "reduced" { return .still }
        return lowPower || mode == "eco" ? .economical : .normal
    }

    @MainActor static func current(_ pet: PetStatus?) -> Self {
        resolve(mode: pet?.mode ?? "auto",
                reduced: NSWorkspace.shared.accessibilityDisplayShouldReduceMotion,
                lowPower: ProcessInfo.processInfo.isLowPowerModeEnabled)
    }

    var period: UInt64 { self == .economical ? 160_000_000 : 80_000_000 }

    func frames(pose: UInt8) -> [UInt8] {
        switch self {
        case .normal: return Array(1...12)
        case .economical: return [4, 5, 7].contains(pose) ? [2, 6, 10] : []
        case .still: return []
        }
    }

    func frameIndex(elapsed: UInt64, count: Int) -> Int? {
        guard count > 0, self != .still else { return nil }
        let tick = Int(elapsed / period)
        if self == .normal { return tick % count }
        return tick < count ? tick : nil
    }
}

/// A badge-only change does not restart the animation. Switching to another
/// pending request with the same badge count does, even in the same session.
struct PetPlayback: Equatable {
    let pose: UInt8
    let cue: String
    let revision: UInt64
    let policy: MotionPolicy
    let muted: Bool

    init(_ pet: PetStatus, policy: MotionPolicy, muted: Bool) {
        pose = pet.pose
        cue = pet.cue
        revision = pet.revision
        self.policy = policy
        self.muted = muted
    }

    func clip(after old: Self?, resuming: Bool = false) -> (pose: UInt8, frames: [UInt8]) {
        // Only a confirmed completion from the core can trigger pose 5.
        // Losing a connection or dismissing a running row must stay quiet.
        let changed = pose != old?.pose || cue != old?.cue
        let alert = [4, 5, 7].contains(pose)
        let animate = (1...3).contains(pose) || (alert && !muted && !cue.isEmpty)
        // Resume an active loop after sleep, a theme/power change or showing
        // the pet again. Economical reminders are still strictly one-shot.
        let restart = changed || (policy == .normal && (resuming || old != self))
        return (pose, restart && animate ? policy.frames(pose: pose) : [])
    }
}

@MainActor
enum PetArtwork {
    static let side = 96

    static func pixels(_ pose: UInt8, _ frame: UInt8) -> Data {
        var data = Data(count: side * side * 4)
        data.withUnsafeMutableBytes { (bytes: UnsafeMutableRawBufferPointer) in
            guard let rgba = bytes.bindMemory(to: UInt8.self).baseAddress else { return }
            hub_pet(pose, frame, rgba)
        }
        return data
    }

    static func image(_ pose: UInt8, _ frame: UInt8, celebrating: Bool = false) -> NSImage? {
        let mood = PetMood.current(pose, celebrating: celebrating)
        if let row = CompanionSheet.assignment(mood) {
            return CompanionSheet.clip(row, tick: max(0, Int(frame) - 1))
        }
        return native(pose, frame)
    }

    static func native(_ pose: UInt8, _ frame: UInt8) -> NSImage? {
        makeImage(pixels(pose, frame))
    }

    static func nativeClip(_ row: UInt8, _ tick: UInt8) -> NSImage? {
        var data = Data(count: side * side * 4)
        data.withUnsafeMutableBytes { (bytes: UnsafeMutableRawBufferPointer) in
            guard let rgba = bytes.bindMemory(to: UInt8.self).baseAddress else { return }
            hub_pet_clip(row, tick, rgba)
        }
        return makeImage(data)
    }

    private static func makeImage(_ data: Data) -> NSImage? {
        guard let source = CGDataProvider(data: data as CFData),
              let cg = CGImage(width: side, height: side, bitsPerComponent: 8, bitsPerPixel: 32,
                               bytesPerRow: side * 4, space: CGColorSpaceCreateDeviceRGB(),
                               bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.last.rawValue),
                               provider: source, decode: nil, shouldInterpolate: false, intent: .defaultIntent)
        else { return nil }
        return NSImage(cgImage: cg, size: NSSize(width: 96, height: 96))
    }
}

/// One cancellable loop for the current action, one-shot timer for idle.
/// All frames are local to this small window; no hub reads or main HUD redraws.
@MainActor final class PetPlayer: ObservableObject {
    @Published private(set) var image: NSImage?
    @Published private(set) var badge = Snapshot.Badge(count: 0, waiting: false)
    @Published private(set) var policy: MotionPolicy = .normal
    private var sheetRevision = -1
    private var playback: PetPlayback?
    private var active = false
    private var animation: Task<Void, Never>?
    private var sleep: Task<Void, Never>?
    private var celebration: Task<Void, Never>?
    private var celebrateUntil: UInt64 = 0
    private var lastCompletion: String?
    private var frames: [UInt8: NSImage] = [:]
    private(set) var sleeping = false
    private(set) var rendered = 0
    var celebrating: Bool { celebration != nil }
    var scheduled: Bool { animation != nil || sleep != nil || celebrating }

    private func cancelAnimation() {
        animation?.cancel()
        animation = nil
        frames.removeAll()
    }

    func stop() {
        celebration?.cancel()
        celebration = nil
        cancelAnimation()
        sleep?.cancel()
        sleep = nil
        active = false
        sleeping = false
    }

    private func paint(_ pose: UInt8, _ frame: UInt8 = 0) {
        // Cache at most one 12-frame action, invalidated on any pose, skin
        // or policy change. Never re-rasterize a repeating cycle.
        let next = frames[frame] ?? PetArtwork.image(pose, frame, celebrating: celebrating)
        if policy == .normal && frame != 0 { frames[frame] = next }
        image = next
        rendered &+= 1
    }

    func update(_ status: PetStatus, policy: MotionPolicy, muted: Bool) {
        let badge = Snapshot.Badge(count: status.count, waiting: status.count > 0)
        if self.badge != badge { self.badge = badge }
        let next = PetPlayback(status, policy: policy, muted: muted)
        let changedSheet = sheetRevision != CompanionSheet.revision
        guard !active || next != playback || changedSheet else { return }
        sheetRevision=CompanionSheet.revision
        let clip = next.clip(after: playback, resuming: !active || changedSheet)
        let now = DispatchTime.now().uptimeNanoseconds
        // Consuming muted cues keeps old celebrations from replaying on settings changes.
        let confirmed = next.pose == 5 && !next.cue.isEmpty
        let fresh = confirmed && next.cue != lastCompletion
        if confirmed { lastCompletion = next.cue }
        if !confirmed || policy != .normal || muted {
            celebrateUntil = 0
        } else if fresh {
            celebrateUntil = now + 3_000_000_000
        }
        let wasResting = sleeping
        stop()
        playback = next
        active = true
        if self.policy != policy { self.policy = policy }
        if wasResting && next.pose == 0 { rest(); return }
        if now < celebrateUntil {
            let remaining = celebrateUntil - now
            celebration = Task { @MainActor [weak self] in
                do { try await Task.sleep(nanoseconds: remaining) } catch { return }
                guard !Task.isCancelled, let self else { return }
                self.cancelAnimation()
                self.celebration = nil
                self.begin(next, fallback: self.policy.frames(pose: 5))
            }
        }
        begin(next, fallback: clip.frames)
        if next.pose == 0 { armSleep() }
    }

    private func begin(_ next: PetPlayback, fallback: [UInt8]) {
        let mood = PetMood.current(next.pose, celebrating: celebrating)
        let activeCue = (1...3).contains(next.pose) || next.pose == 0 || (!next.muted && !next.cue.isEmpty)
        if let row = CompanionSheet.assignment(mood), policy == .normal, activeCue {
            let count = CompanionSheet.counts[row]
            play(next.pose, frames: Array(1...UInt8(count)))
        } else { play(next.pose, frames: fallback) }
    }

    private func play(_ pose: UInt8, frames: [UInt8]) {
        guard let first = frames.first else { paint(pose); return }
        paint(pose, first)
        let start = DispatchTime.now().uptimeNanoseconds
        let timing = policy
        let period: UInt64 = pose == 6 ? 500_000_000 :
            (CompanionSheet.image == nil ? timing.period : (pose == 0 ? 320_000_000 : 125_000_000))
        animation = Task { @MainActor [weak self] in
            // A delayed frame never causes a backlog on the main thread.
            var painted = 0
            while !Task.isCancelled && self != nil {
                let elapsed = DispatchTime.now().uptimeNanoseconds - start
                guard let index = timing.frameIndex(elapsed: elapsed / period * timing.period, count: frames.count) else { break }
                if index != painted {
                    self?.paint(pose, frames[index])
                    painted = index
                }
                do { try await Task.sleep(nanoseconds: period - elapsed % period) } catch { return }
            }
            guard !Task.isCancelled else { return }
            self?.paint(pose)
            self?.animation = nil
        }
    }

    private func armSleep() {
        sleep?.cancel()
        sleep = Task { @MainActor [weak self] in
            do { try await Task.sleep(nanoseconds: 45_000_000_000) } catch { return }
            guard !Task.isCancelled else { return }
            self?.rest()
        }
    }

    func rest() {
        guard active, playback?.pose == 0, !sleeping else { return }
        cancelAnimation()
        sleep?.cancel()
        sleep = nil
        sleeping = true
        let row = CompanionSheet.row(.sleep)
        if policy == .normal && CompanionSheet.animatedSleep {
            play(6, frames: Array(1...UInt8(CompanionSheet.counts[row])))
        } else { paint(6) }
    }

    func wake() {
        guard active, playback?.pose == 0 else { return }
        if sleeping {
            cancelAnimation()
            sleeping = false
            if let playback { begin(playback, fallback: []) }
        }
        armSleep()
    }
}

@MainActor
struct Companion: View {
    @ObservedObject var hub: HubState
    @ObservedObject var player: PetPlayer
    @Environment(\.accessibilityReduceMotion) private var reducedMotion
    @State private var lifted = false

    private func open(_ activity: IslandActivity?) {
        player.wake()
        hub.openCompanion(activity)
    }

    var body: some View {
        let activity = IslandActivity(hub.snapshot)
        let badge = player.badge
        let animate = !reducedMotion && player.policy == .normal
        let tint: Color = hub.snapshot.pet?.pose == 4 ? .sky : .honey
        let hint = activity.map { "查看 \($0.agent) · \($0.phase.label)" } ?? "查看会话"
        // Leave the upper-right signal visible while the count changes.
        return ZStack(alignment: .topLeading) {
            Image(nsImage: player.image ?? hub.icon).resizable().interpolation(.none).scaledToFit()
                .frame(width: 96, height: 96)
                .offset(y: lifted && animate ? -4 : 0)
                .animation(animate ? .easeOut(duration: 0.15) : nil, value: lifted)
            if badge.count > 0 && !hub.snapshot.options.showCounts {
                Circle().fill(tint).frame(width: 10, height: 10)
                    .overlay(Circle().strokeBorder(Color.onAccent, lineWidth: 1))
            } else if badge.count > 0 {
                Text(badge.count > 99 ? "99+" : String(badge.count))
                    .font(.system(size: 12, weight: .bold)).monospacedDigit()
                    .foregroundColor(.onAccent).padding(.horizontal, 6).frame(minWidth: 22, minHeight: 22)
                    .background(tint, in: Capsule())
            }
        }
        .frame(width: 102, height: 102)
        .overlay(DragSurface(click: { open(activity) }, moved: { player.wake(); hub.moveHUD(true) }))
        .onHover { inside in
            lifted = inside
            if inside { player.wake() }
        }
        .help("点击\(hint)，拖动可移动桌宠")
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(hint))
        .accessibilityAddTraits(.isButton)
        .accessibilityAction { open(activity) }
    }
}

@MainActor
private struct PetChoice<Artwork: View>: View {
    let title: String
    let selected: Bool
    let action: () -> Void
    let artwork: (Bool) -> Artwork
    @State private var hovering = false

    var body: some View {
        let outline = RoundedRectangle(cornerRadius: 12, style: .continuous)
        Button(action: action) {
            VStack(spacing: 3) {
                artwork(hovering).frame(width: 53, height: 53)
                Text(title).font(.caption.weight(.medium)).lineLimit(1)
                    .foregroundColor(selected ? .primary : .dim)
            }
            .padding(.horizontal, 5).frame(maxWidth: .infinity).frame(height: 81)
            .contentShape(outline)
            .background(selected ? Color.accentColor.opacity(0.14) : Color.primary.opacity(hovering ? 0.08 : 0.015), in: outline)
            .overlay(outline.strokeBorder(selected ? Color.accentColor : Color.primary.opacity(0.14), lineWidth: selected ? 2 : 0.75))
        }
        .buttonStyle(.plain).onHover { hovering = $0 }
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

@MainActor
private struct PetThumbnail: View {
    let path: String
    @State private var tile: CGImage?
    @State private var failed = false
    var body: some View {
        Group {
            if let tile {
                Image(decorative: tile, scale: 1).resizable().interpolation(.none).scaledToFit()
            } else if failed {
                Image(systemName: "exclamationmark.triangle").foregroundColor(.honey)
            } else { ProgressView().controlSize(.small) }
        }.task(id: path) {
            let url = URL(fileURLWithPath: path)
            let result = await Task.detached(priority: .utility) { CompanionSheet.thumbnail(url) }.value
            guard !Task.isCancelled else { return }
            tile = result
            failed = result == nil
        }
    }
}

@MainActor
private struct ClipPreview: View {
    let index: Int
    let playing: Bool
    var sleeping = false
    @Environment(\.accessibilityReduceMotion) private var reduce
    @ViewBuilder private func frame(_ tick: Int) -> some View {
        if let image = CompanionSheet.clip(index, tick: tick) {
            Image(nsImage: image).resizable().interpolation(.none).scaledToFit()
        }
    }
    var body: some View {
        Group {
            if playing && !reduce {
                let interval = sleeping ? 0.5 : 0.125
                TimelineView(.periodic(from: .now, by: interval)) { time in
                    frame(Int(time.date.timeIntervalSince1970 / interval))
                }
            } else { frame(0) }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity).contentShape(Rectangle())
    }
}

@MainActor
private struct LivePetPreview: View {
    @Environment(\.dismiss) private var dismiss
    @State private var mood: PetMood
    @State private var cycle = true
    private let sequence: [PetMood] = [.idle, .working, .waiting, .celebrate, .done, .sleep, .upgrade]

    init(initial: PetMood) {
        _mood = State(initialValue: initial)
    }

    var body: some View {
        VStack(spacing: 18) {
            HStack {
                Text("实时预览").font(.title2.bold())
                Spacer()
                Button("关闭") { dismiss() }.keyboardShortcut(.cancelAction)
            }
            VStack(spacing: 6) {
                if let row = CompanionSheet.selectedRow(mood) {
                    ClipPreview(index: row, playing: mood != .sleep || CompanionSheet.animatedSleep, sleeping: mood == .sleep)
                        .frame(width: 138, height: 138)
                    Text(CompanionSheet.sheetNames[row]).font(.callout).foregroundColor(.dim)
                } else if let still = PetArtwork.native(6, 0) {
                    Image(nsImage: still).resizable().interpolation(.none).scaledToFit().frame(width: 138, height: 138)
                    Text("睡眠").font(.callout).foregroundColor(.dim)
                }
            }
            Picker("模拟状态", selection: Binding(get: { mood }, set: { mood = $0; cycle = false })) {
                ForEach(PetMood.allCases, id: \.self) { item in Text(item.title).tag(item) }
            }.pickerStyle(.segmented).labelsHidden()
            HStack {
                Toggle("自动演示", isOn: $cycle).toggleStyle(.switch)
                Spacer()
                Text("仅在此处模拟，不发送请求。").font(.caption).foregroundColor(.dim)
            }
        }.padding(20).frame(width: 506)
        .task(id: cycle) {
            guard cycle else { return }
            while !Task.isCancelled {
                do { try await Task.sleep(nanoseconds: 2_000_000_000) } catch { return }
                mood = sequence[((sequence.firstIndex(of: mood) ?? 0) + 1) % sequence.count]
            }
        }
    }
}

@MainActor
private struct CreatePet: View {
    let apply: (InstalledPet) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var title = ""
    @State private var data: Data?
    @State private var preview: CGImage?
    @State private var issue = ""

    private func choose() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.webP, .png, .json]
        panel.title = "选择 8×9 透明精灵图或 pet.json"
        panel.resolvesAliases = false
        guard panel.runModal() == .OK, let file = panel.url else { return }
        do {
            let bytes = try CompanionSheet.bytesForSheet(file)
            preview = try CompanionSheet.decode(bytes)
            data = bytes
            if title.isEmpty {
                title = file.pathExtension.lowercased() == "json" ? file.deletingLastPathComponent().lastPathComponent :
                    file.deletingPathExtension().lastPathComponent
            }
            issue = ""
        } catch { issue = "无法读取图集，请检查图片格式和尺寸。"; preview = nil; data = nil }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 15) {
            Text("创建宠物").font(.title2.bold())
            TextField("宠物名称", text: $title)
            HStack(spacing: 16) {
                Group {
                    if let preview, let frame = CompanionSheet.tile(preview, 0, 0) {
                        Image(nsImage: frame).resizable().interpolation(.none).scaledToFit()
                    } else { Image(systemName: "photo").font(.title2).foregroundColor(.dim) }
                }.frame(width: 86, height: 86).background(Color.card, in: RoundedRectangle(cornerRadius: 12))
                VStack(alignment: .leading, spacing: 7) {
                    Button(preview == nil ? "选择图集…" : "更换图集…") { choose() }
                    Text("支持 8×9 PNG、WebP 或含图集路径的 pet.json。").foregroundColor(.dim).font(.callout)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            if !issue.isEmpty { Text(issue).foregroundColor(.honey) }
            HStack {
                Spacer()
                Button("取消") { dismiss() }.keyboardShortcut(.cancelAction)
                Button("创建并使用") {
                    guard let data else { return }
                    do { apply(try PetPacks.create(name: title.trimmingCharacters(in: .whitespacesAndNewlines), data: data)) }
                    catch { issue = error.localizedDescription }
                }.keyboardShortcut(.defaultAction)
                    .disabled(data == nil || title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
        }.padding(22).frame(width: 420)
    }
}

@MainActor
struct PetPreferences: View {
    @ObservedObject var hub: HubState
    private enum Modal: Int, Identifiable {
        case gallery, create, preview
        var id: Int { rawValue }
    }
    @State private var modal: Modal?
    @State private var mood = PetMood.idle
    @State private var installed: [InstalledPet] = []
    @State private var update = 0
    @State private var notice = ""
    @State private var errorText = ""
    @State private var exporting = false

    private var selection: String? {
        CompanionSheet.image == nil ? nil : UserDefaults.standard.url(forKey: CompanionSheet.key)?.path
    }
    private var character: String { CompanionSheet.characters[hub.option("character")] }
    private var choices: [InstalledPet] {
        guard let selection else { return installed }
        if installed.contains(where: { $0.path == selection }) { return installed }
        let folder = URL(fileURLWithPath: selection).deletingLastPathComponent().lastPathComponent
        return [InstalledPet(name: folder, path: selection, source: "本地")] + installed
    }

    private func redraw() {
        hub.objectWillChange.send()
        hub.layout()
    }

    private func select(_ pet: InstalledPet?, idle: Int? = nil) {
        do {
            try CompanionSheet.select(pet.map { URL(fileURLWithPath: $0.path) })
            if let idle { CompanionSheet.bind(.idle, to: idle) }
            if let pet, !installed.contains(where: { $0.path == pet.path }) { installed.insert(pet, at: 0) }
            modal = nil
            notice = ""
            errorText = ""
            redraw()
        } catch { errorText = "宠物图集损坏或已移动，请重新选择。"; modal = nil }
    }

    private func export(_ target: String) {
        guard !exporting else { return }
        let selectedName = choices.first(where: { $0.path == selection })?.name
        let name = selectedName ?? "AgentHub " + character
        let origin = selection.map { URL(fileURLWithPath: $0) }
        exporting = true
        errorText = ""
        notice = ""
        Task {
            defer { exporting = false }
            do {
                let result = try await Task.detached(priority: .userInitiated) {
                    let bytes = try CompanionSheet.exportData(from: origin)
                    return try PetPacks.create(name: name, data: bytes, target: target)
                }.value
                notice = "已添加到 \(target == "codex" ? "Codex" : "AgentPet")，可在该应用中选择「\(result.name)」。"
                update += 1
            } catch { errorText = error.localizedDescription }
        }
    }

    private func importSkin() {
        NSApp.activate(ignoringOtherApps: true)
        let panel = NSOpenPanel()
        panel.title = "导入 AgentHub 内置配色"
        panel.prompt = "导入"
        panel.allowedContentTypes = [.json]
        panel.resolvesAliases = false
        if panel.runModal() == .OK, let url = panel.url, url.isFileURL {
            if hub.perform("petSettings", ["importPath": url.path]) { select(nil) }
        }
    }

    private var chooser: some View {
        VStack(alignment: .leading, spacing: 10) {
            ScrollView(.horizontal, showsIndicators: true) {
                LazyHStack(spacing: 10) {
                    PetChoice(title: character, selected: selection == nil, action: { select(nil) }) { _ in
                        Image(nsImage: PetArtwork.native(0,0) ?? hub.icon)
                            .resizable().interpolation(.none).scaledToFit()
                    }.frame(width: 92).help("AgentHub 内置宠物")
                    ForEach(choices, id: \.path) { item in
                        PetChoice(title: item.name, selected: selection == item.path, action: { select(item) }) { _ in
                            PetThumbnail(path: item.path)
                        }.frame(width: 92).help(item.name + " · " + item.source)
                    }
                }.padding(.bottom, 4)
            }.frame(height: 89)
            HStack(spacing: 8) {
                Button { modal = .gallery } label: { Label("浏览宠物…", systemImage: "square.grid.2x2") }
                Button { modal = .create } label: { Label("创建宠物…", systemImage: "square.and.pencil") }
                Spacer(minLength: 0)
                Menu("添加到…") {
                    Button("AgentPet") { export("agentpet") }
                    Button("Codex") { export("codex") }
                }.fixedSize().disabled(exporting)
                Button { update += 1 } label: { Image(systemName: "arrow.clockwise") }
                    .help("重新扫描本机的 AgentPet、Codex 和 AgentHub 宠物")
            }
            if exporting { ProgressView().controlSize(.small) }
            if !notice.isEmpty { Text(notice).font(.callout).foregroundColor(.running) }
            if !errorText.isEmpty { Text(errorText).font(.callout).foregroundColor(.honey) }
        }
        .padding(12).background(Color.card, in: RoundedRectangle(cornerRadius: 13))
        .task(id: update) {
            guard !CommandLine.arguments.contains("--smoke-test") else { return }
            let pets = await Task.detached(priority: .utility) { PetPacks.discover() }.value
            guard !Task.isCancelled else { return }
            if let selection, let selected = pets.first(where: { $0.path == selection }) {
                installed = [selected] + pets.filter { $0.path != selection }
            } else { installed = pets }
        }
    }

    private var animations: some View {
        VStack(alignment: .leading, spacing: 10) {
            Picker("状态", selection: $mood) {
                ForEach(PetMood.allCases, id: \.self) { item in Text(item.title).tag(item) }
            }.pickerStyle(.segmented).labelsHidden()
            HStack {
                Text("悬停预览，点击为「\(mood.title)」指定动作。")
                    .font(.caption).foregroundColor(.dim)
                Spacer()
                Button("恢复此项") { CompanionSheet.bind(mood, to: nil); redraw() }
                    .buttonStyle(.link).font(.caption)
            }
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 73), spacing: 9)], spacing: 9) {
                ForEach(CompanionSheet.counts.indices, id: \.self) { index in
                    PetChoice(title: CompanionSheet.sheetNames[index], selected: CompanionSheet.selectedRow(mood) == index, action: {
                        CompanionSheet.bind(mood, to: index)
                        redraw()
                    }) { hovering in
                        ClipPreview(index: index, playing: hovering, sleeping: mood == .sleep)
                    }
                }
            }.id(CompanionSheet.revision)
        }
        .padding(12).background(Color.card, in: RoundedRectangle(cornerRadius: 13))
    }

    @ViewBuilder private func options(_ pet: PetStatus) -> some View {
        Picker("动效", selection: Binding(get: { pet.mode }, set: { value in
            _ = hub.perform("petSettings", ["mode": value])
        })) {
            Text("自动").tag("auto")
            Text("低功耗").tag("eco")
            Text("减少动态").tag("reduced")
        }.pickerStyle(.segmented)
        if selection == nil {
            DisplayChoices(hub: hub, section: 2)
            Picker("配色", selection: Binding(get: { pet.theme }, set: { value in
                _ = hub.perform("petSettings", ["theme": value])
            })) {
                Text("经典").tag("classic")
                Text("海洋").tag("ocean")
                Text("莓果").tag("berry")
                if pet.hasCustom { Text(pet.name).tag("custom") }
            }.pickerStyle(.segmented)
            HStack {
                Button("导入配色…") { importSkin() }
                Spacer()
                Button("恢复内置默认") {
                    if hub.perform("petSettings", ["reset": true]) {
                        for item in PetMood.allCases { CompanionSheet.bind(item, to: nil) }
                        redraw()
                    }
                }
            }
        }
    }

    var body: some View {
        if let pet = hub.snapshot.pet {
            VStack(alignment: .leading, spacing: 11) {
                Text("选择宠物").font(.headline)
                chooser
                Text("动画").font(.headline).padding(.top, 4)
                animations
                HStack {
                    Button { modal = .preview } label: { Label("实时预览", systemImage: "sparkles") }
                        .buttonStyle(.borderedProminent)
                    Text(mood == .upgrade ? "升级动作仅在预览中播放。" : "从当前状态开始预览，空闲 45 秒后入睡。")
                        .font(.callout).foregroundColor(.dim).fixedSize(horizontal: false, vertical: true)
                }
                Divider()
                options(pet)
            }
            .sheet(item: $modal) { item in
                switch item {
                case .gallery: SkinGallery { pack, pin in select(pack, idle: pin) }
                case .create: CreatePet { select($0) }
                case .preview: LivePetPreview(initial: mood)
                }
            }
        }
    }
}

private struct GalleryItem:Decodable,Identifiable {
    let slug:String
    let name:String?
    var id:String {slug}
    var title:String {name ?? slug}
}
@MainActor private struct SkinGallery:View {
    let apply:(InstalledPet, Int?)->Void
    @Environment(\.dismiss) private var dismiss
    @State private var list:[GalleryItem]=[]
    @State private var query=""
    @State private var page=0
    @State private var action=0
    @State private var pin=false
    @State private var error=false
    @State private var retry=0
    var body:some View {
        let matches=list.filter {query.isEmpty || $0.title.localizedCaseInsensitiveContains(query) || $0.slug.localizedCaseInsensitiveContains(query)}
        VStack(spacing:14) {
            HStack {Text("AgentPet 皮肤库").font(.title2.bold()); Spacer(); Button("关闭"){dismiss()} }
            TextField("搜索名称",text:$query).onChange(of:query){_ in page=0}
            Picker("动作",selection:$action){
                ForEach(Array(CompanionSheet.sheetNames.enumerated()),id:\.offset){ i,label in Text(label).tag(i) }
            }.pickerStyle(.segmented)
            if error { Button("图库加载失败，点击重试"){error=false;retry+=1} }
            else if list.isEmpty { ProgressView() }
            else if matches.isEmpty {Text("没有找到相关皮肤")}
            LazyVGrid(columns:Array(repeating:GridItem(.flexible()),count:3),spacing:12) {
                ForEach(Array(matches.dropFirst(page*6).prefix(6))) {item in
                    GalleryTile(item:item,action:action){pack in
                        apply(pack, pin ? action : nil)
                    }.id(item.slug)
                }
            }
            Spacer()
            Toggle("将当前预览动作设为闲置动作",isOn:$pin)
            HStack {Button("上一页"){page-=1}.disabled(page==0);Spacer()
                Text("\(page+1) / \(max(1,(matches.count+5)/6))").foregroundColor(.secondary)
                Spacer();Button("下一页"){page+=1}.disabled((page+1)*6>=matches.count)}
        }.padding(20).frame(width:570,height:580)
        .task(id:retry){
            struct Catalog:Decodable {let pets:[GalleryItem]}
            do {
                let bytes=try await galleryData("pets.json")
                var seen=Set<String>()
                list=try JSONDecoder().decode(Catalog.self,from:bytes).pets.filter {
                    $0.slug.range(of:"^[A-Za-z0-9][A-Za-z0-9._-]{0,80}$",options:.regularExpression) != nil && seen.insert($0.slug).inserted
                }
                error=list.isEmpty
            } catch {self.error=true}
        }
    }
}
private func galleryData(_ path:String) async throws -> Data {
    let url=URL(string:"https://agentpet.thenightwatcher.online/api/"+path)!
    let (stream,response)=try await URLSession.shared.bytes(for:URLRequest(url:url,timeoutInterval:20))
    guard (response as? HTTPURLResponse)?.statusCode==200,response.url?.host==url.host,response.url?.scheme=="https",
          response.expectedContentLength<=16777216 else {throw URLError(.badServerResponse)}
    var data=Data()
    for try await byte in stream {
        if data.count>=16777216 {throw URLError(.dataLengthExceedsMaximum)}
        data.append(byte)
    }
    return data
}
@MainActor private struct GalleryTile:View {
    let item:GalleryItem
    let action:Int
    let apply:(InstalledPet)->Void
    @State private var image:CGImage?
    @State private var pending:Data?
    @State private var saveError=false
    @State private var failed=false
    @State private var retry=0
    var body:some View {
        VStack(spacing:5){
            Group {
                if let image {
                    TimelineView(.periodic(from:.now,by:0.15)){ context in
                        if let tile=CompanionSheet.tile(image,action,Int(context.date.timeIntervalSince1970/0.15)){
                            Image(nsImage:tile).resizable().scaledToFit()
                        }
                    }
                } else if failed {Button("重新加载"){failed=false;retry+=1}}
                else {ProgressView()}
            }.frame(width:94,height:94)
            Text(item.title).lineLimit(1)
            Button(saveError ? "保存失败，重试" : "下载并使用"){
                guard let pending else {return}
                do {
                    apply(try PetPacks.create(name:item.title,data:pending))
                } catch {saveError=true}
            }.disabled(pending==nil)
        }.padding(8).frame(maxWidth:.infinity).background(Color.primary.opacity(0.055),in:RoundedRectangle(cornerRadius:14))
        .task(id:retry){
            do {
                let data=try await galleryData("sprite/"+item.slug)
                try Task.checkCancellation()
                image=try CompanionSheet.decode(data)
                pending=data
            } catch {failed=true}
        }
    }
}
