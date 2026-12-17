import AppKit
import ImageIO
import SwiftUI
import UniformTypeIdentifiers

/// ImageIO works on a bounded local file. Only a fresh, oriented thumbnail
/// is persisted — not the source URL, file name, GPS data or camera metadata.
private enum PictureImport {
    static let byteLimit = 20 * 1024 * 1024
    static let invalid = HubClient.Failure(message: "请选择 20 MB 以内、总像素不超过 5000 万的 JPG 或 PNG 图片。")

    static func thumbnail(_ url: URL, limit: Int) throws -> CGImage {
        guard url.isFileURL else { throw invalid }
        let info = try url.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey])
        guard info.isRegularFile == true, info.isSymbolicLink != true,
              let count = info.fileSize, count > 0, count <= byteLimit else { throw invalid }
        let file = try FileHandle(forReadingFrom: url)
        defer { try? file.close() }
        guard let data = try file.read(upToCount: byteLimit + 1), data.count == count,
              let source = CGImageSourceCreateWithData(data as CFData, nil),
              let type = CGImageSourceGetType(source),
              [UTType.png.identifier, UTType.jpeg.identifier].contains(type as String),
              let props = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              let w = props[kCGImagePropertyPixelWidth] as? Int,
              let h = props[kCGImagePropertyPixelHeight] as? Int,
              (1...16384).contains(w), (1...16384).contains(h), w * h <= 50_000_000 else { throw invalid }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true,
            kCGImageSourceThumbnailMaxPixelSize: limit
        ]
        guard let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary),
              CGImageSourceGetStatusAtIndex(source, 0) == .statusComplete else { throw invalid }
        return image
    }

    static func prepared(_ url: URL, limit: Int) throws -> Data {
        let image = try thumbnail(url, limit: limit)
        let bytes = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(bytes as CFMutableData,
                                     UTType.png.identifier as CFString, 1, nil) else { throw invalid }
        CGImageDestinationAddImage(destination, image, nil)
        guard CGImageDestinationFinalize(destination), bytes.length <= byteLimit else { throw invalid }
        return bytes as Data
    }
}

@MainActor
final class ThemePictures: ObservableObject {
    static let shared: ThemePictures = {
        // A developer running --smoke-test must never capture their own wallpaper.
        let directory = CommandLine.arguments.contains("--smoke-test") ? nil :
            FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)
                .first?.appendingPathComponent("AgentHub/Appearance", isDirectory: true)
        return ThemePictures(directory: directory)
    }()

    @Published private(set) var pictures: [HubTheme: NSImage] = [:]
    @Published private(set) var importing = false
    @Published var failure: String?
    private let directory: URL?

    private init(directory: URL?) {
        self.directory = directory
        guard let directory else { return }
        for theme in [HubTheme.lake, .obsidian] {
            let file = directory.appendingPathComponent(Self.name(theme))
            if let cg = try? PictureImport.thumbnail(file, limit: Self.limit(theme)) {
                pictures[theme] = NSImage(cgImage: cg, size: .zero)
            }
        }
    }

    private static func name(_ theme: HubTheme) -> String {
        theme == .lake ? "lake-cover.png" : "obsidian-background.png"
    }
    private static func limit(_ theme: HubTheme) -> Int { theme == .lake ? 1536 : 640 }

    private func assign(_ data: Data?, to theme: HubTheme) throws {
        guard let directory, theme == .lake || theme == .obsidian else { throw PictureImport.invalid }
        let target = directory.appendingPathComponent(Self.name(theme))
        let manager = FileManager.default
        if let data {
            guard let image = NSImage(data: data), image.isValid else { throw PictureImport.invalid }
            try manager.createDirectory(at: directory, withIntermediateDirectories: true,
                                        attributes: [.posixPermissions: 0o700])
            try data.write(to: target, options: .atomic)
            pictures[theme] = image
        } else {
            if manager.fileExists(atPath: target.path) { try manager.removeItem(at: target) }
            pictures[theme] = nil
        }
    }

    func reset(_ theme: HubTheme) {
        guard !importing else { return }
        do { try assign(nil, to: theme) }
        catch { failure = "恢复失败，请检查本地存储权限。" }
    }

    func choose(_ theme: HubTheme) {
        guard !importing else { return }
        let picker = NSOpenPanel()
        picker.title = theme == .lake ? "选择湖光封面" : "选择黑曜背景"
        picker.prompt = "使用图片"
        picker.allowedContentTypes = [.jpeg, .png]
        picker.allowsMultipleSelection = false
        picker.canChooseDirectories = false
        picker.resolvesAliases = false
        NSApp.activate(ignoringOtherApps: true)
        guard picker.runModal() == .OK, let url = picker.url else { return }
        let limit = Self.limit(theme)
        importing = true
        Task { @MainActor in
            defer { importing = false }
            do {
                let data = try await Task.detached(priority: .userInitiated) {
                    try PictureImport.prepared(url, limit: limit)
                }.value
                try assign(data, to: theme)
            } catch {
                failure = (error as? HubClient.Failure)?.message ?? "无法读取或保存图片，请检查文件及存储权限。"
            }
        }
    }

    static func smokeCheck() throws {
        let fileManager = FileManager.default
        let folder = fileManager.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? fileManager.removeItem(at: folder) }
        let store = ThemePictures(directory: folder)
        guard let sample = Bundle.main.url(forResource: "Lake", withExtension: "jpg") else {
            throw PictureImport.invalid
        }
        for theme in [HubTheme.lake, .obsidian] {
            let data = try PictureImport.prepared(sample, limit: limit(theme))
            try store.assign(data, to: theme)
        }
        let loaded = ThemePictures(directory: folder)
        guard loaded.pictures.count == 2,
              loaded.pictures[.lake]?.isValid == true, loaded.pictures[.obsidian]?.isValid == true else {
            throw PictureImport.invalid
        }
        let invalid = folder.appendingPathComponent("not-an-image.jpg")
        try Data("not a picture".utf8).write(to: invalid)
        guard (try? PictureImport.prepared(invalid, limit: 64)) == nil else { throw PictureImport.invalid }
        try loaded.assign(nil, to: .obsidian)
        let reset = ThemePictures(directory: folder)
        guard reset.pictures[.obsidian] == nil, reset.pictures[.lake]?.isValid == true else {
            throw PictureImport.invalid
        }
        try reset.assign(nil, to: .lake)
        guard ThemePictures(directory: folder).pictures.isEmpty else { throw PictureImport.invalid }
        print("AgentHub macOS image import, isolated themes, invalid input and reset passed")
    }
}
