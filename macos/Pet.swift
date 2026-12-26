import AppKit
import Combine
import ImageIO
import SwiftUI
import UniformTypeIdentifiers

enum PetMood: Int, CaseIterable {
    // Persisted per pet and shared with the core. Never reorder these indices.
    case idle, working, waiting, done, celebrate, sleep, upgrade
    case thinking, reading, writing, executing, approval, failed, paused, cancelled

    var title: String {
        ["空闲", "工作中", "等待回复", "本轮完成", "全部完成", "睡眠", "升级",
         "思考规划", "阅读分析", "编写生成", "执行工具", "等待审批", "执行失败", "已暂停", "已取消"][rawValue]
    }
    var symbol: String {
        ["sun.max.fill", "gearshape.fill", "bubble.left.fill", "checkmark.circle.fill", "sparkles",
         "moon.fill", "arrow.up.circle.fill", "lightbulb.fill", "book.fill", "pencil", "terminal.fill",
         "shield.fill", "exclamationmark.triangle.fill", "pause.circle.fill", "xmark.circle.fill"][rawValue]
    }
    var ink: Color {
        switch self {
        case .approval, .paused, .upgrade: return .honey
        case .waiting: return AgentVisualState.question.palette.color
        case .failed: return .coral
        case .done, .celebrate: return .success
        case .idle, .sleep, .cancelled: return .dim
        default: return AgentVisualState.running.palette.color
        }
    }
    var defaultClip: Int { [0, 7, 6, 3, 4, 0, 4, 8, 8, 7, 7, 6, 5, 0, 0][rawValue] }
    static let sequence: [PetMood] = [
        .idle, .working, .thinking, .reading, .writing,
        .executing, .waiting, .approval, .done, .celebrate,
        .failed, .paused, .cancelled, .sleep, .upgrade
    ]

    static func current(_ pose: UInt8, reported: PetMood? = nil, celebrating: Bool = false) -> PetMood {
        if let reported, [PetMood.failed, .paused, .cancelled].contains(reported) { return reported }
        switch pose {
        case 1...3:
            if let reported, [PetMood.thinking, .reading, .writing, .executing].contains(reported) { return reported }
            return .working
        case 4: return .waiting
        case 7: return .approval
        case 5:
            return celebrating && (reported == nil || reported == .celebrate) ? .celebrate : .done
        case 6: return .sleep
        default: return .idle
        }
    }
}

@MainActor enum CompanionSheet {
    static let key="AgentHub.selectedSheet"
    static var revision=0
    static let counts = [6,8,8,4,5,8,6,6,6]
    static let sheetNames = ["待机", "向右跑", "向左跑", "挥手", "跳跃", "失败", "等待", "工作", "审阅"]
    private static var frames = image.map(SheetFrames.init)
    static var availableRows: [Int] { counts.indices.filter { frames?.has($0) ?? true } }
    static func frameCount(_ row: Int) -> Int { frames?.count(row) ?? counts[row] }
    static let characters = ["水獭", "大肥鱼", "小码", "橘团", "双星"]
    private static var character = -1
    private static var preferenceKey: String {
        let id = image == nil ? "builtin-\(character)" : UserDefaults.standard.url(forKey: key)?.path ?? ""
        return "AgentHub.petClips." + id
    }
    private static var bindings = loadBindings()

    // Copy explicit legacy choices once. Clearing one of the new bindings
    // later must restore its own default, even if working is still customized.
    static func migrated(_ values: [String: Int]) -> [String: Int] {
        var result = values.filter { Int($0.key).flatMap(PetMood.init(rawValue:)) != nil && counts.indices.contains($0.value) }
        if values["version"] == nil {
            for state in [PetMood.thinking, .reading, .writing, .executing, .approval] {
                let key = String(state.rawValue)
                let parent: PetMood = state == .approval ? .waiting : .working
                if result[key] == nil { result[key] = result[String(parent.rawValue)] }
            }
        }
        result["version"] = 2
        return result
    }

    private static func loadBindings() -> [String: Int] {
        guard !CommandLine.arguments.contains("--smoke-test") else { return [:] }
        let previous = UserDefaults.standard.dictionary(forKey: preferenceKey) as? [String: Int] ?? [:]
        let updated = migrated(previous)
        if !previous.isEmpty && previous != updated { UserDefaults.standard.set(updated, forKey: preferenceKey) }
        return updated
    }

    static func syncCharacter(_ value: Int) {
        guard character != value else { return }
        character = value
        if image == nil { bindings = loadBindings(); revision &+= 1 }
        else { migrateIdleRow() }
    }

    static func row(_ mood: PetMood) -> Int {
        let requested = bindings[String(mood.rawValue)] ?? mood.defaultClip
        return frames?.resolve(requested) ?? requested
    }

    static var animatedSleep: Bool { bindings[String(PetMood.sleep.rawValue)] != nil }
    static func selectedRow(_ mood: PetMood) -> Int? {
        if mood == .sleep && image == nil && !animatedSleep { return nil }
        return row(mood)
    }

    static func bind(_ mood: PetMood, to index: Int?) {
        if let index, !availableRows.contains(index) { return }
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
        let selected = try url.map { try read($0) }
        let map = selected.map(SheetFrames.init)
        if let map, !map.has(map.first) { throw CocoaError(.fileReadCorruptFile) }
        image = selected
        frames = map
        if let url {UserDefaults.standard.set(url,forKey:key)}
        else {UserDefaults.standard.removeObject(forKey:key)}
        bindings = loadBindings()
        revision += 1
    }

    static func clip(_ row: Int, tick: Int) -> NSImage? {
        if let image, let frames { return frames.tile(image, row, tick) }
        return nativeClip(row, tick: tick)
    }

    static func nativeClip(_ row: Int, tick: Int) -> NSImage? {
        PetArtwork.nativeClip(UInt8(row), UInt8(tick % counts[row]))
    }

    static func assignment(_ mood: PetMood) -> Int? {
        if image == nil && [PetMood.idle, .working, .waiting, .approval].contains(mood) {
            return bindings[String(mood.rawValue)]
        }
        return selectedRow(mood)
    }
    static func tile(_ image:CGImage,_ row:Int,_ tick:Int)->NSImage? {
        SheetFrames(image).tile(image, row, tick)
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
        guard let sheet = try? read(url) else { return nil }
        return thumbnail(sheet)
    }

    nonisolated static func thumbnail(_ sheet: CGImage) -> CGImage? {
        guard let frame = SheetFrames(sheet).crop(sheet, 0, 0),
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
    let reported: PetMood?
    let cue: String
    let revision: UInt64
    let policy: MotionPolicy
    let muted: Bool

    init(_ pet: PetStatus, policy: MotionPolicy, muted: Bool) {
        pose = pet.pose
        // Never infer success from the shared terminal pose alone if a
        // previous-version snapshot has an explicit non-success outcome.
        switch pet.state {
        case "error": reported = .failed
        case "paused": reported = .paused
        case "cancelled": reported = .cancelled
        default: reported = pet.mood.flatMap(PetMood.init(rawValue:))
        }
        cue = pet.cue
        revision = pet.revision
        self.policy = policy
        self.muted = muted
    }

    func clip(after old: Self?, resuming: Bool = false) -> (pose: UInt8, frames: [UInt8]) {
        // A task can change stages without changing its pose or request ID.
        let changed = pose != old?.pose || reported != old?.reported || cue != old?.cue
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

    static func image(_ pose: UInt8, _ frame: UInt8, mood: PetMood? = nil) -> NSImage? {
        if let row = CompanionSheet.assignment(mood ?? PetMood.current(pose)) {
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
    @Published private(set) var mood = PetMood.idle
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
        let next = frames[frame] ?? PetArtwork.image(pose, frame, mood: mood)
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
        let confirmed = next.pose == 5 && (next.reported == nil || next.reported == .celebrate) && !next.cue.isEmpty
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
        mood = PetMood.current(next.pose, reported: next.reported, celebrating: celebrating)
        let activeCue = (1...3).contains(next.pose) || next.pose == 0 || (!next.muted && !next.cue.isEmpty)
        if let row = CompanionSheet.assignment(mood), policy == .normal, activeCue {
            let count = CompanionSheet.frameCount(row)
            play(next.pose, frames: count > 1 ? Array(1...UInt8(count)) : [])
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
        mood = .sleep
        let row = CompanionSheet.row(.sleep)
        if policy == .normal && CompanionSheet.animatedSleep && CompanionSheet.frameCount(row) > 1 {
            play(6, frames: Array(1...UInt8(CompanionSheet.frameCount(row))))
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

private struct MoodTag: View {
    let mood: PetMood
    var pending = 0
    var showCounts = true

    var body: some View {
        HStack(spacing: 4) {
            Image(systemName: mood.symbol).foregroundColor(mood.ink)
            Text(mood.title).foregroundColor(.white)
            if pending > 0 {
                if showCounts {
                    Text(pending > 99 ? "99+" : String(pending))
                        .font(.system(size: 10, weight: .bold)).monospacedDigit()
                        .foregroundColor(.onAccent).padding(.horizontal, 4).frame(minWidth: 15, minHeight: 15)
                        .background(mood.ink, in: Capsule())
                } else {
                    Circle().fill(mood.ink).frame(width: 6, height: 6)
                }
            }
        }
        .font(.system(size: 11, weight: .semibold)).lineLimit(1)
        .padding(.horizontal, 8).frame(height: 21)
        .background(Color.shell.opacity(0.92), in: Capsule())
        .environment(\.colorScheme, .dark)
    }
}

@MainActor
struct Companion: View {
    static let size = NSSize(width: 120, height: 124)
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
        let hint = activity.map { "查看 \($0.agent) · \($0.phase.label)" } ?? "查看会话"
        let pending = badge.count > 0 && hub.snapshot.options.showCounts ? "，\(badge.count) 项待处理" : ""
        return VStack(spacing: 2) {
            Image(nsImage: player.image ?? hub.icon).resizable().interpolation(.none).scaledToFit()
                .frame(width: 96, height: 96)
                .offset(y: lifted && animate ? -4 : 0)
                .animation(animate ? .easeOut(duration: 0.15) : nil, value: lifted)
            MoodTag(mood: player.mood, pending: badge.count, showCounts: hub.snapshot.options.showCounts)
        }
        .frame(width: Self.size.width, height: Self.size.height, alignment: .bottom)
        .overlay(DragSurface(click: { open(activity) }, moved: { player.wake(); hub.moveHUD(true) }))
        .onHover { inside in
            lifted = inside
            if inside { player.wake() }
        }
        .help("\(player.mood.title)\(pending) · 点击\(hint)，拖动可移动桌宠")
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text("\(player.mood.title)\(pending)，\(hint)"))
        .accessibilityAddTraits(.isButton)
        .accessibilityAction { open(activity) }
    }
}

@MainActor
private struct PetChoice<Artwork: View>: View {
    let title: String
    var source: String? = nil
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
                if let source {
                    Text(source).font(.caption2).lineLimit(1).foregroundColor(.dim)
                }
            }
            .padding(.horizontal, 5).frame(maxWidth: .infinity).frame(height: source == nil ? 81 : 96)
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
private struct MoodPicker: View {
    @Binding var selection: PetMood
    var moods: [PetMood] = PetMood.sequence
    var columns = 5

    var body: some View {
        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 5), count: columns), spacing: 5) {
            ForEach(moods, id: \.self) { item in
                let selected = selection == item
                let rounded = RoundedRectangle(cornerRadius: 7, style: .continuous)
                Button { selection = item } label: {
                    HStack(spacing: 4) {
                        Image(systemName: item.symbol).frame(width: 14).foregroundColor(item.ink)
                        Text(item.title).lineLimit(1).minimumScaleFactor(0.9)
                    }
                    .font(.system(size: 11, weight: selected ? .semibold : .regular))
                    .frame(maxWidth: .infinity, minHeight: 27)
                    .background(selected ? Color.accentColor.opacity(0.15) : Color.card, in: rounded)
                    .overlay(rounded.strokeBorder(selected ? Color.accentColor : Color.clear, lineWidth: 1.5))
                    .contentShape(rounded)
                }
                .buttonStyle(.plain).accessibilityAddTraits(selected ? .isSelected : [])
                .accessibilityLabel(Text(item.title))
            }
        }
    }
}

@MainActor
private struct LivePetPreview: View {
    @Environment(\.dismiss) private var dismiss
    @State private var mood: PetMood
    @State private var cycle = true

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
                } else if let still = PetArtwork.native(6, 0) {
                    Image(nsImage: still).resizable().interpolation(.none).scaledToFit().frame(width: 138, height: 138)
                }
                MoodTag(mood: mood)
                Text(CompanionSheet.selectedRow(mood).map { CompanionSheet.sheetNames[$0] } ?? "静态睡眠")
                    .font(.callout).foregroundColor(.dim)
            }
            MoodPicker(selection: Binding(get: { mood }, set: { mood = $0; cycle = false }))
            HStack {
                Toggle("自动演示", isOn: $cycle).toggleStyle(.switch)
                Spacer()
                Text("仅在此处模拟，不发送请求。").font(.caption).foregroundColor(.dim)
            }
        }.padding(20).frame(width: 506)
        .task(id: cycle) {
            guard cycle else { return }
            let sequence = PetMood.sequence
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
    static let refresh = Notification.Name("AgentHub.refreshInstalledPets")
    @ObservedObject var hub: HubState
    private enum Modal: Int, Identifiable {
        case create, preview
        var id: Int { rawValue }
    }
    @State private var modal: Modal?
    @State private var tab = 0
    @State private var split = true
    @Environment(\.accessibilityReduceMotion) private var reduceTabMotion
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

    private func transfer(importing: Bool) {
        guard !exporting else { return }
        let panel: NSSavePanel
        if importing {
            let open = NSOpenPanel()
            open.title = "导入角色包"
            open.allowsMultipleSelection = false
            open.canChooseDirectories = false
            open.resolvesAliases = false
            panel = open
        } else {
            panel = NSSavePanel()
            panel.title = "打包 Codex 角色"
            panel.nameFieldStringValue = "AgentHub-Codex.agenthubpets"
            panel.message = "将本机 Codex 角色保存为新文件，供其他设备导入。"
        }
        if let type = UTType(filenameExtension: "agenthubpets") { panel.allowedContentTypes = [type] }
        guard panel.runModal() == .OK, let url = panel.url, url.isFileURL else { return }
        notice = ""
        errorText = ""
        guard importing || !FileManager.default.fileExists(atPath: url.path) else {
            errorText = "文件已存在，请换一个文件名。"
            return
        }
        exporting = true
        Task {
            defer { exporting = false }
            do {
                let count = try await Task.detached(priority: .userInitiated) {
                    try PetPacks.transfer(url, importing: importing)
                }.value
                if importing {
                    notice = "已导入 \(count) 个角色，当前宠物保持不变。"
                    update += 1
                } else {
                    notice = "已将 \(count) 个 Codex 角色保存到「\(url.lastPathComponent)」。"
                }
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
                    PetChoice(title: character, source: "AgentHub", selected: selection == nil, action: { select(nil) }) { _ in
                        Image(nsImage: PetArtwork.native(0,0) ?? hub.icon)
                            .resizable().interpolation(.none).scaledToFit()
                    }.frame(width: 92).help("AgentHub 内置宠物")
                    ForEach(choices, id: \.path) { item in
                        PetChoice(title: item.name, source: item.source, selected: selection == item.path, action: { select(item) }) { _ in
                            PetThumbnail(path: item.path)
                        }.frame(width: 92).help(item.name + " · " + item.source)
                    }
                }.padding(.bottom, 4)
            }.frame(height: 108)
            HStack(spacing: 8) {
                Button { modal = .create } label: { Label("创建宠物…", systemImage: "square.and.pencil") }
                Spacer(minLength: 0)
                Menu("导入与导出") {
                    Button("打包 Codex 角色…") { transfer(importing: false) }
                    Button("导入角色包…") { transfer(importing: true) }
                    Divider()
                    Button("添加到 AgentPet") { export("agentpet") }
                    Button("添加到 Codex") { export("codex") }
                }.fixedSize().disabled(exporting)
                Button { update += 1 } label: { Image(systemName: "arrow.clockwise") }
                    .help("重新扫描本机的 AgentPet、Codex 和 AgentHub 宠物")
            }
            if exporting { ProgressView().controlSize(.small) }
            if !notice.isEmpty { Text(notice).font(.callout).foregroundColor(.success) }
            if !errorText.isEmpty { Text(errorText).font(.callout).foregroundColor(.honey) }
        }
        .padding(12).background(Color.card, in: RoundedRectangle(cornerRadius: 13))
        .onReceive(NotificationCenter.default.publisher(for: Self.refresh)) { _ in update += 1 }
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
            MoodPicker(selection: $mood)
            HStack {
                Text("悬停预览，点击为「\(mood.title)」单独指定动作。")
                    .font(.caption).foregroundColor(.dim)
                Spacer()
                Button("恢复此项") { CompanionSheet.bind(mood, to: nil); redraw() }
                    .buttonStyle(.link).font(.caption)
            }
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 73), spacing: 9)], spacing: 9) {
                ForEach(CompanionSheet.availableRows, id: \.self) { index in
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

    private func stage(_ pet: PetStatus) -> some View {
        let animate = !reduceTabMotion && MotionPolicy.current(pet) == .normal
        return VStack(spacing: 15) {
            Text(choices.first { $0.path == selection }?.name ?? character)
                .font(.headline).lineLimit(1)
            ZStack {
                Circle().fill(mood.ink.opacity(0.07)).frame(width: 162, height: 162)
                if let row = CompanionSheet.selectedRow(mood) {
                    ClipPreview(index: row, playing: animate && (mood != .sleep || CompanionSheet.animatedSleep),
                                sleeping: mood == .sleep)
                        .id(CompanionSheet.revision)
                        .frame(width: 130, height: 130)
                } else if let still = PetArtwork.native(6, 0) {
                    Image(nsImage: still).resizable().interpolation(.none).scaledToFit()
                        .frame(width: 130, height: 130)
                }
            }
            MoodTag(mood: mood)
            MoodPicker(selection: $mood, moods: [.idle, .working, .waiting, .approval, .done, .failed], columns: 2)
            Button { modal = .preview } label: { Label("预览全部动作", systemImage: "play.circle") }
                .buttonStyle(.link).font(.callout)
        }
        .padding(16).frame(maxWidth: .infinity)
        .background(hub.theme.cardSurface, in: RoundedRectangle(cornerRadius: 16))
        .overlay(RoundedRectangle(cornerRadius: 16).strokeBorder(Color.hairline))
    }

    private func library(_ pet: PetStatus) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            Picker("桌宠设置", selection: $tab) {
                Text("已安装").tag(0)
                Text("社区图库").tag(1)
                Text("动作与功耗").tag(2)
            }.labelsHidden().pickerStyle(.segmented)
            switch tab {
            case 1:
                SkinGallery(installed: choices, current: selection, embedded: true) { pack, pin in
                    select(pack, idle: pin)
                    tab = 0
                }.clipShape(RoundedRectangle(cornerRadius: 12))
            case 2:
                animations
                options(pet)
            default:
                chooser
                Text("点击角色即可切换。可导入本机的 Codex 与 AgentPet 角色，也可在社区图库中预览更多宠物。")
                    .font(.callout).foregroundColor(.dim).fixedSize(horizontal: false, vertical: true)
            }
        }.frame(maxWidth: .infinity, alignment: .topLeading)
    }

    var body: some View {
        if let pet = hub.snapshot.pet {
            // The horizontal skin scroller has an unbounded ideal width. Use
            // the allocated viewport, so adding skins never moves the stage.
            let layout = split ? AnyLayout(HStackLayout(alignment: .top, spacing: 14))
                               : AnyLayout(VStackLayout(spacing: 15))
            layout {
                stage(pet).frame(width: split ? 270 : nil)
                library(pet)
            }
            .frame(maxWidth: .infinity, alignment: .topLeading)
            .background {
                GeometryReader { bounds in
                    Color.clear
                        .onAppear { split = bounds.size.width >= 680 }
                        .onChange(of: bounds.size.width) { split = $0 >= 680 }
                }
            }
            .sheet(item: $modal) { item in
                switch item {
                case .create: CreatePet { select($0) }
                case .preview: LivePetPreview(initial: mood)
                }
            }
        }
    }
}
