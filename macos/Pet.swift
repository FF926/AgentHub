import AppKit
import SwiftUI
import UniformTypeIdentifiers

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

    static func image(_ pose: UInt8, _ frame: UInt8) -> NSImage? {
        let data = pixels(pose, frame)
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
    private var playback: PetPlayback?
    private var active = false
    private var animation: Task<Void, Never>?
    private var sleep: Task<Void, Never>?
    private var frames: [UInt8: NSImage] = [:]
    private(set) var sleeping = false
    private(set) var rendered = 0
    var scheduled: Bool { animation != nil || sleep != nil }

    func stop() {
        animation?.cancel()
        sleep?.cancel()
        animation = nil
        sleep = nil
        frames.removeAll()
        active = false
        sleeping = false
    }

    private func paint(_ pose: UInt8, _ frame: UInt8 = 0) {
        // Cache at most one 12-frame action, invalidated on any pose, skin
        // or policy change. Never re-rasterize a repeating cycle.
        let next = frames[frame] ?? PetArtwork.image(pose, frame)
        if policy == .normal && frame != 0 { frames[frame] = next }
        image = next
        rendered &+= 1
    }

    func update(_ status: PetStatus, policy: MotionPolicy, muted: Bool) {
        let badge = Snapshot.Badge(count: status.count, waiting: status.count > 0)
        if self.badge != badge { self.badge = badge }
        let next = PetPlayback(status, policy: policy, muted: muted)
        guard !active || next != playback else { return }
        let clip = next.clip(after: playback, resuming: !active)
        let wasResting = sleeping
        stop()
        playback = next
        active = true
        if self.policy != policy { self.policy = policy }
        if wasResting && next.pose == 0 { rest(); return }
        play(clip.pose, frames: clip.frames)
        if next.pose == 0 { armSleep() }
    }

    private func play(_ pose: UInt8, frames: [UInt8]) {
        guard let first = frames.first else { paint(pose); return }
        paint(pose, first)
        let start = DispatchTime.now().uptimeNanoseconds
        let timing = policy
        let period = timing.period
        animation = Task { @MainActor [weak self] in
            // A delayed frame never causes a backlog on the main thread.
            var painted = 0
            while !Task.isCancelled && self != nil {
                let elapsed = DispatchTime.now().uptimeNanoseconds - start
                guard let index = timing.frameIndex(elapsed: elapsed, count: frames.count) else { break }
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
        animation?.cancel()
        animation = nil
        sleep?.cancel()
        sleep = nil
        sleeping = true
        paint(6)
    }

    func wake() {
        guard active, playback?.pose == 0 else { return }
        if sleeping { sleeping = false; paint(0) }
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
struct PetPreferences: View {
    @ObservedObject var hub: HubState
    @State private var preview: NSImage?

    private func importSkin() {
        NSApp.activate(ignoringOtherApps: true)
        let panel = NSOpenPanel()
        panel.title = "导入 AgentHub 桌宠皮肤"
        panel.prompt = "导入"
        panel.allowedContentTypes = [.json]
        panel.canChooseDirectories = false
        panel.canChooseFiles = true
        panel.allowsMultipleSelection = false
        panel.resolvesAliases = false
        if panel.runModal() == .OK, let url = panel.url, url.isFileURL {
            _ = hub.perform("petSettings", ["importPath": url.path])
        }
    }

    var body: some View {
        if let pet = hub.snapshot.pet {
            VStack(alignment: .leading, spacing: 10) {
                Picker("动效", selection: Binding(get: { pet.mode }, set: { value in
                    _ = hub.perform("petSettings", ["mode": value])
                })) {
                    Text("自动").tag("auto")
                    Text("低功耗").tag("eco")
                    Text("减少动态").tag("reduced")
                }.pickerStyle(.segmented)
                Picker("主题", selection: Binding(get: { pet.theme }, set: { value in
                    _ = hub.perform("petSettings", ["theme": value])
                })) {
                    Text("经典").tag("classic")
                    Text("海洋").tag("ocean")
                    Text("莓果").tag("berry")
                    if pet.hasCustom { Text("自定义").tag("custom") }
                }.pickerStyle(.segmented)
                HStack(spacing: 8) {
                    Image(nsImage: preview ?? hub.icon)
                        .resizable().interpolation(.none).frame(width: 40, height: 40)
                        .task(id: pet.revision) { preview = PetArtwork.image(0, 0) }
                    Text(pet.name).lineLimit(1).help(pet.name)
                    Spacer(minLength: 0)
                    Button("导入皮肤…") { importSkin() }.buttonStyle(Chip(fg: .sky))
                    Button("恢复默认") { _ = hub.perform("petSettings", ["reset": true]) }
                        .buttonStyle(Chip())
                        .help("恢复经典主题和自动动效，保留导入的皮肤")
                }
                Text("自动模式在工作、待回复、待审批和完成提示期间循环动作，闲置 45 秒后休息。低功耗时仅短暂提醒，减少动态时显示静态姿态。")
                    .font(.callout).foregroundColor(.dim).fixedSize(horizontal: false, vertical: true)
                if hub.snapshot.demo {
                    Text("演示模式仅预览主题和动效，退出演示后还原。")
                        .font(.callout).foregroundColor(.honey)
                }
            }
        }
    }
}
