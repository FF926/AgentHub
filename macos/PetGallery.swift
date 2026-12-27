import AppKit
import SwiftUI

private enum PetCategory: String, CaseIterable {
    case all, character, creature, object

    var title: String {
        switch self {
        case .all: return "全部"
        case .character: return "人物"
        case .creature: return "生物"
        case .object: return "物品"
        }
    }
}

private struct GalleryItem: Identifiable {
    let id: String
    let title: String
    let author: String
    let kind: String
    let searchable: String

    // The manifest supplies labels and a single safe path component only.
    // Never navigate to a URL or open a local file specified by the catalog.
    static func decode(_ data: Data) throws -> [GalleryItem] {
        guard let body = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              let records = body["pets"] as? [Any] else { throw URLError(.cannotParseResponse) }
        var seen = Set<String>()
        var result: [GalleryItem] = []
        func label(_ raw: Any?) -> String? {
            guard let value = (raw as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !value.isEmpty, value.count <= 80,
                  value.rangeOfCharacter(from: .controlCharacters) == nil else { return nil }
            return value
        }
        for case let row as [String: Any] in records.prefix(25_000) {
            guard let slug = row["slug"] as? String, (1...81).contains(slug.utf8.count),
                  !slug.contains(".."),
                  slug.range(of: #"^[a-zA-Z0-9][a-zA-Z0-9._-]*\z"#, options: .regularExpression) != nil,
                  seen.insert(slug).inserted else { continue }
            let title = label(row["displayName"]) ?? label(row["name"]) ?? String(slug.prefix(80))
            let author = label(row["submittedBy"]) ?? "community"
            let kind = label(row["kind"])?.lowercased() ?? ""
            result.append(GalleryItem(id: slug, title: title, author: author, kind: kind,
                                      searchable: "\(title)\n\(slug)\n\(author)".lowercased()))
        }
        guard !result.isEmpty else { throw URLError(.cannotParseResponse) }
        return result
    }

    static func matching(_ list: [Self], category: PetCategory, query: String) -> [Self] {
        let needle = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if category == .all && needle.isEmpty { return list }
        return list.filter {
            (category == .all || $0.kind == category.rawValue) && (needle.isEmpty || $0.searchable.contains(needle))
        }
    }
}

private struct GalleryIndex {
    // New packs have content-derived folder names. Remember the catalog slug
    // separately; treat it as a hint only if the pack is still installed.
    static let key = "AgentHub.galleryFolders"
    private var packs: [String: InstalledPet] = [:]
    private let aliases: [String: String]

    init(_ installed: [InstalledPet], aliases: [String: String]) {
        self.aliases = aliases
        for pet in installed {
            let id = Self.folder(pet)
            if packs[id] == nil { packs[id] = pet }
        }
    }

    static func folder(_ pet: InstalledPet) -> String {
        URL(fileURLWithPath: pet.path).deletingLastPathComponent().lastPathComponent
    }

    func local(_ item: GalleryItem) -> InstalledPet? {
        if let id = aliases[item.id], let pet = packs[id] { return pet }
        return packs[item.id]
    }

    static func remember(_ pet: InstalledPet, for item: GalleryItem) {
        var map = UserDefaults.standard.dictionary(forKey: key) as? [String: String] ?? [:]
        map[item.id] = folder(pet)
        UserDefaults.standard.set(map, forKey: key)
    }
}

private final class NoGalleryRedirects: NSObject, URLSessionTaskDelegate {
    func urlSession(_ session: URLSession, task: URLSessionTask,
                    willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest,
                    completionHandler: @escaping (URLRequest?) -> Void) {
        completionHandler(nil)
    }
}

private enum GalleryNetwork {
    private static let session: URLSession = {
        let config = URLSessionConfiguration.ephemeral
        config.httpMaximumConnectionsPerHost = 3
        // Allow a preview immediately followed by Get to share a response.
        // This cache is memory-only and never stores user-selected files.
        config.urlCache = URLCache(memoryCapacity: 16 * 1024 * 1024, diskCapacity: 0, diskPath: nil)
        config.httpShouldSetCookies = false
        config.urlCredentialStorage = nil
        config.timeoutIntervalForRequest = 15
        config.timeoutIntervalForResource = 35
        return URLSession(configuration: config, delegate: NoGalleryRedirects(), delegateQueue: nil)
    }()

    private static func fetch(_ url: URL, limit: Int) async throws -> Data {
        try Task.checkCancellation()
        let (stream, response) = try await session.bytes(for: URLRequest(url: url))
        guard let http = response as? HTTPURLResponse, http.statusCode == 200,
              response.url == url else { throw URLError(.badServerResponse) }
        guard response.expectedContentLength <= Int64(limit) else { throw URLError(.dataLengthExceedsMaximum) }
        var result = Data()
        result.reserveCapacity(max(0, Int(response.expectedContentLength)))
        for try await byte in stream {
            if result.count >= limit { throw URLError(.dataLengthExceedsMaximum) }
            result.append(byte)
        }
        try Task.checkCancellation()
        return result
    }

    static func catalog(community: Bool) async -> [GalleryItem] {
        let url = URL(string: community
                      ? "https://agentpet.thenightwatcher.online/api/pets.json"
                      : "https://pets.thenightwatcher.online/manifest.json")!
        guard let data = try? await fetch(url, limit: 12 * 1024 * 1024),
              let entries = try? GalleryItem.decode(data) else { return [] }
        let kinds: Set<String> = ["character", "creature", "object"]
        return entries.filter { kinds.contains($0.kind) } + entries.filter { !kinds.contains($0.kind) }
    }

    static func sprite(_ item: GalleryItem) async throws -> Data {
        let direct = URL(string: "https://pets.thenightwatcher.online/pets/")!
            .appendingPathComponent(item.id).appendingPathComponent("spritesheet.webp")
        if let data = try? await fetch(direct, limit: 16 * 1024 * 1024) { return data }
        try Task.checkCancellation()
        let url = URL(string: "https://agentpet.thenightwatcher.online/api/sprite/")!.appendingPathComponent(item.id)
        return try await fetch(url, limit: 16 * 1024 * 1024)
    }

    static func install(_ item: GalleryItem, ready: Data?) async throws -> InstalledPet {
        let data: Data
        if let ready { data = ready }
        else { data = try await sprite(item) }
        try Task.checkCancellation()
        // Verify the native decoder can display it before writing a pack.
        if ready == nil {
            let parts = SheetFrames(try CompanionSheet.decode(data))
            guard parts.has(parts.first) else { throw URLError(.cannotDecodeContentData) }
        }
        try Task.checkCancellation()
        return try PetPacks.create(name: item.title, data: data)
    }
}

// The upstream feed has no thumbnail endpoint. Delay work until scrolling
// settles, bound the number and size of downloads, then keep only a 64px copy.
private actor GalleryThumbnails {
    static let shared = GalleryThumbnails()
    private let cache = NSCache<NSString, CGImage>()
    private var active = 0

    init() { cache.countLimit = 160 }

    func image(_ item: GalleryItem, local: InstalledPet?) async throws -> CGImage {
        let key = (local?.path ?? item.id) as NSString
        if let hit = cache.object(forKey: key) { return hit }
        try await Task.sleep(nanoseconds: 180_000_000)
        while active >= 2 { try await Task.sleep(nanoseconds: 90_000_000) }
        try Task.checkCancellation()
        if let hit = cache.object(forKey: key) { return hit }
        active += 1
        defer { active -= 1 }
        let sheet: CGImage
        if let local { sheet = try CompanionSheet.read(URL(fileURLWithPath: local.path)) }
        else { sheet = try CompanionSheet.decode(await GalleryNetwork.sprite(item)) }
        try Task.checkCancellation()
        guard let image = CompanionSheet.thumbnail(sheet) else { throw URLError(.cannotDecodeContentData) }
        cache.setObject(image, forKey: key)
        return image
    }
}

@MainActor private struct GalleryAvatar: View {
    let item: GalleryItem
    let local: InstalledPet?
    @State private var thumbnail: CGImage?
    @State private var unavailable = false

    var body: some View {
        Group {
            if let thumbnail {
                Image(decorative: thumbnail, scale: 1).resizable().interpolation(.none)
                    .scaledToFit().padding(2)
            } else if unavailable {
                Image(systemName: "pawprint").foregroundColor(.secondary)
            } else { ProgressView().controlSize(.small) }
        }
        .frame(width: 44, height: 48)
        .background(Color.white.opacity(0.07), in: RoundedRectangle(cornerRadius: 8))
        .task(id: item.id) {
            guard !CommandLine.arguments.contains("--smoke-test") else { return }
            do {
                let tile = try await GalleryThumbnails.shared.image(item, local: local)
                guard !Task.isCancelled else { return }
                thumbnail = tile
            } catch { if !Task.isCancelled { unavailable = true } }
        }
        .onDisappear { thumbnail = nil }
    }
}

@MainActor private struct GalleryRow: View {
    let item: GalleryItem
    let local: InstalledPet?
    let selected: Bool
    let busy: Bool
    let failed: Bool
    let preview: () -> Void
    let get: () -> Void
    @State private var hovered = false

    var body: some View {
        HStack(spacing: 12) {
            Button(action: preview) {
                HStack(spacing: 12) {
                    GalleryAvatar(item: item, local: local)
                    VStack(alignment: .leading, spacing: 3) {
                        Text(item.title).font(.system(size: 13, weight: .medium))
                        Text("来自 \(item.author)").font(.caption).foregroundColor(.secondary)
                    }.lineLimit(1)
                    Spacer(minLength: 0)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain).help("预览 \(item.title) 的动作")
            if busy {
                ProgressView().controlSize(.small)
            } else if selected {
                Label("使用中", systemImage: "checkmark.circle.fill")
                    .font(.caption).foregroundColor(.green)
            } else {
                Button(failed ? "重试" : (local == nil ? "获取" : "使用"), action: get)
                    .buttonStyle(Chip(fg: .sky))
                    .help(failed ? "获取失败，点按重试" : (local == nil ? "下载并使用" : "使用本地宠物"))
            }
        }
        .padding(.horizontal, 14).frame(height: 64)
        .background(hovered ? Color.white.opacity(0.04) : Color.clear)
        .onHover { hovered = $0 }
    }
}

@MainActor private struct GalleryDetail: View {
    let item: GalleryItem
    let local: InstalledPet?
    let busy: Bool
    let failed: Bool
    let back: () -> Void
    let use: (Data?, Int?) -> Void
    @Environment(\.accessibilityReduceMotion) private var reduced
    @State private var data: Data?
    @State private var image: CGImage?
    @State private var frames: SheetFrames?
    @State private var row = 0
    @State private var pin = false
    @State private var loadFailed = false
    @State private var attempt = 0

    @ViewBuilder private func preview(_ sheet: CGImage, _ parts: SheetFrames) -> some View {
        let animate = !reduced && parts.count(row) > 1
        TimelineView(.animation(minimumInterval: 0.125, paused: !animate)) { moment in
            let tick = animate ? Int(moment.date.timeIntervalSince1970 * 8) : 0
            if let frame = parts.tile(sheet, row, tick) {
                Image(nsImage: frame).resizable().interpolation(.none).scaledToFit()
            }
        }.frame(width: 172, height: 185)
        Text(item.title).font(.title2.bold()).lineLimit(1)
        Text("来自 \(item.author)").font(.callout).foregroundColor(.secondary).lineLimit(1)
        let choices = CompanionSheet.sheetNames.indices.filter { parts.has($0) }
            .map { ($0, CompanionSheet.sheetNames[$0]) }
        ViewThatFits(in: .horizontal) {
            HubSegments(title: "预览动作", selection: $row, options: choices, fitLabels: true)
                .fixedSize()
            ScrollView(.horizontal, showsIndicators: false) {
                HubSegments(title: "预览动作", selection: $row, options: choices, fitLabels: true)
            }
        }.padding(.top, 16)
        Toggle("将「\(CompanionSheet.sheetNames[row])」设为空闲动作", isOn: $pin)
        if busy {
            ProgressView().controlSize(.small)
        } else {
            Button(failed ? "重试" : (local == nil ? "获取并使用" : "使用")) {
                use(data, pin ? row : nil)
            }.modifier(HubPrimary()).padding(.top, 6)
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Button(action: back) { Label("浏览宠物", systemImage: "chevron.left") }
                    .buttonStyle(Chip()).keyboardShortcut(.cancelAction)
                Spacer()
            }.padding(14)
            Divider()
            VStack(spacing: 12) {
                if let image, let frames { preview(image, frames) }
                else if loadFailed {
                    Text("暂时无法预览此宠物").foregroundColor(.secondary)
                    Button("重试") { loadFailed = false; attempt += 1 }.buttonStyle(Chip(fg: .sky))
                } else { ProgressView().controlSize(.small) }
            }.padding(14).frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .task(id: attempt) {
            do {
                let bytes: Data
                if let local {
                    bytes = try CompanionSheet.bytesForSheet(URL(fileURLWithPath: local.path))
                } else {
                    bytes = try await GalleryNetwork.sprite(item)
                }
                try Task.checkCancellation()
                let sheet = try CompanionSheet.decode(bytes)
                let parts = SheetFrames(sheet)
                guard parts.has(parts.first) else { throw URLError(.cannotDecodeContentData) }
                row = parts.first
                frames = parts
                image = sheet
                data = bytes
            } catch { if !Task.isCancelled { loadFailed = true } }
        }
    }
}

@MainActor struct SkinGallery: View {
    private let index: GalleryIndex
    private let embedded: Bool
    private let current: String?
    private let apply: (InstalledPet, Int?) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var list: [GalleryItem] = []
    @State private var query = ""
    @State private var category = PetCategory.all
    @State private var detail: GalleryItem?
    @State private var retry = 0
    @State private var offline = false
    @State private var failed: String?
    @State private var transfer: Transfer?

    private struct Transfer: Identifiable {
        let id = UUID()
        let item: GalleryItem
        let data: Data?
        let pin: Int?
    }

    init(installed: [InstalledPet], current: String?, embedded: Bool = false, apply: @escaping (InstalledPet, Int?) -> Void) {
        let aliases = UserDefaults.standard.dictionary(forKey: GalleryIndex.key) as? [String: String] ?? [:]
        self.embedded = embedded
        index = GalleryIndex(installed, aliases: aliases)
        self.current = current
        self.apply = apply
    }

    private func get(_ item: GalleryItem, data: Data? = nil, pin: Int? = nil) {
        guard transfer == nil else { return }
        failed = nil
        if let local = index.local(item) { apply(local, pin) }
        else { transfer = Transfer(item: item, data: data, pin: pin) }
    }

    private var header: some View {
        VStack(spacing: 0) {
            if !embedded {
                HStack {
                    Text("浏览宠物").font(.headline)
                    Spacer()
                    Button("完成") { dismiss() }.modifier(HubPrimary())
                }.padding(12)
                Divider()
            }
            HStack(spacing: 6) {
                Image(systemName: "magnifyingglass").foregroundColor(.secondary)
                TextField("搜索宠物", text: $query).textFieldStyle(.plain)
                if !query.isEmpty {
                    Button { query = "" } label: {
                        Image(systemName: "xmark.circle.fill").foregroundColor(.secondary)
                    }.buttonStyle(.plain).accessibilityLabel("清除搜索")
                }
            }
            .padding(.horizontal, 8).frame(height: 28)
            .background(Color.card, in: RoundedRectangle(cornerRadius: 9))
            .overlay(RoundedRectangle(cornerRadius: 9).strokeBorder(Color.hairline))
            .padding(.horizontal, 12).padding(.top, 12)
            HubSegments(title: "分类", selection: $category, options: PetCategory.allCases.map { ($0, $0.title) })
                .padding(.horizontal, 12).padding(.vertical, 8)
        }
    }

    @ViewBuilder private var content: some View {
        if offline {
            VStack(spacing: 10) {
                Image(systemName: "wifi.exclamationmark").font(.title)
                Text("宠物库暂时无法连接").foregroundColor(.secondary)
                Button("重试") { offline = false; retry += 1 }.buttonStyle(Chip(fg: .sky))
            }
        } else if list.isEmpty {
            ProgressView("正在加载宠物…").controlSize(.small)
        } else {
            let results = GalleryItem.matching(list, category: category, query: query)
            if results.isEmpty {
                Text("没有找到匹配的宠物").foregroundColor(.secondary)
            } else {
                ScrollView {
                    LazyVStack(spacing: 0) {
                        ForEach(results) { item in
                            let local = index.local(item)
                            VStack(spacing: 0) {
                                GalleryRow(item: item, local: local, selected: current != nil && local?.path == current,
                                           busy: transfer?.item.id == item.id, failed: failed == item.id,
                                           preview: { detail = item }, get: { get(item) })
                                    .disabled(transfer != nil)
                                Divider()
                            }
                        }
                    }
                }.id(category.rawValue + ":" + query)
            }
        }
    }

    var body: some View {
        ZStack {
            VStack(spacing: 0) {
                header
                content.frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            .opacity(detail == nil ? 1 : 0)
            .accessibilityHidden(detail != nil)
            .allowsHitTesting(detail == nil)
            if let detail {
                GalleryDetail(item: detail, local: index.local(detail), busy: transfer != nil,
                              failed: failed == detail.id, back: { self.detail = nil }) { data, pin in
                    get(detail, data: data, pin: pin)
                }
            }
        }
        .frame(width: embedded ? nil : 460, height: embedded ? 450 : 580)
        .background(Color(nsColor: .windowBackgroundColor))
        .foregroundColor(.primary).environment(\.colorScheme, .dark).preferredColorScheme(.dark)
        .task(id: retry) {
            guard !CommandLine.arguments.contains("--smoke-test") else { return }
            async let extra = GalleryNetwork.catalog(community: true)
            let primary = await GalleryNetwork.catalog(community: false)
            guard !Task.isCancelled else { return }
            list = primary
            let community = await extra
            guard !Task.isCancelled else { return }
            let ids = Set(primary.map(\.id))
            list += community.filter { !ids.contains($0.id) }
            offline = list.isEmpty
        }
        .task(id: transfer?.id) {
            guard let request = transfer else { return }
            do {
                let pack = try await GalleryNetwork.install(request.item, ready: request.data)
                try Task.checkCancellation()
                GalleryIndex.remember(pack, for: request.item)
                apply(pack, request.pin)
            } catch {
                if !Task.isCancelled { failed = request.item.id; transfer = nil }
            }
        }
    }

    // Mount a populated, offline browser so CI exercises the real row layout.
    static func check(panel: FloatingPanel, sheet: CGImage) throws {
        let failure = HubClient.Failure(message: "宠物库列表、搜索或预览校验失败。")
        let samples = Data(#"""
        {"pets":[
            {"slug":"star","displayName":"星星","kind":"character","submittedBy":"Luna"},
            {"slug":"otter","name":"水獭","kind":"creature","source":"openpets"},
            {"slug":"remote","name":"遥控器","kind":"object","submittedBy":" "},
            {"slug":"star","displayName":"重复"}, null, {"slug":"/tmp"}, {"slug":".."},
            {"slug":"bad/part"}, {"slug":"bad?query"}, {"slug":"https://invalid.example"}
        ]}
        """#.utf8)
        let items = try GalleryItem.decode(samples)
        guard let tile = CompanionSheet.thumbnail(sheet),
              items.count == 3, items[1].title == "水獭",
              items[1].author == "community", items[2].author == "community",
              GalleryItem.matching(items, category: .character, query: " luna ").map(\.id) == ["star"],
              GalleryItem.matching(items, category: .all, query: "遥").map(\.id) == ["remote"],
              GalleryItem.matching(items, category: .creature, query: "STAR").isEmpty,
              GalleryItem.matching(items, category: .object, query: "").count == 1,
              (try? GalleryItem.decode(Data(#"{"pets":[]}"#.utf8))) == nil,
              tile.width == 64, tile.height == 64, SheetFrames.selfTest()
        else { throw failure }
        let installed = InstalledPet(name: "星星", path: "/fixtures/local/sheet.png", source: "AgentHub")
        let aliases = ["star":"local", "remote":"removed"]
        let index = GalleryIndex([installed], aliases: aliases)
        guard index.local(items[0]) == installed, index.local(items[2]) == nil else { throw failure }
        var browser = SkinGallery(installed: [], current: nil) { _, _ in }
        browser._list = State(initialValue: items)
        let view = NSHostingView(rootView: browser)
        view.sizingOptions = []
        panel.contentView = view
        panel.setContentSize(NSSize(width: 460, height: 580))
        view.layoutSubtreeIfNeeded()
        guard view.bounds.width > 0, view.bounds.height > 0 else { throw failure }
    }
}
