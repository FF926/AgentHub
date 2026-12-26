import AppKit
import SwiftUI

/// Legacy 4-theme picture imports are removed under Pure Black OLED.
@MainActor
final class ThemePictures: ObservableObject {
    static let shared = ThemePictures()
    @Published private(set) var pictures: [HubTheme: NSImage] = [:]
    @Published private(set) var importing = false
    @Published var failure: String?

    private init() {}

    static func smokeCheck() throws {
        guard HubTheme.allCases == [.oled, .nativeDark] else {
            throw HubClient.Failure(message: "Pure Black OLED 主题配置异常。")
        }
    }
}
