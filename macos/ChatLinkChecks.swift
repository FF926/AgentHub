import AppKit

/// Never dispatch to an application, read a linked file or change the clipboard.
@MainActor enum ChatLinkChecks {
    static let web = "https://developers.google.com/earth-engine/datasets/catalog/JRC_GSW1_4_GlobalSurfaceWater"
    static let file = "/Users/demo/Projects/Lake/湖区变化.md"

    static func target(in document: NSTextView, label: String) -> String? {
        let range = (document.string as NSString).range(of: label)
        guard range.location != NSNotFound, let storage = document.textStorage else { return nil }
        return storage.attribute(ChatDestination.key, at: range.location, effectiveRange: nil) as? String
    }

    static func verify(_ scroll: NSScrollView, _ renderer: ConversationText.Coordinator,
                       _ document: NSTextView) throws {
        let fail = HubClient.Failure(message: "聊天链接、目标校验或原文模式异常。")
        var routes = [ChatDestination]()
        func record(_ destination: ChatDestination) -> Bool {
            routes.append(destination)
            return true
        }
        for invalid in ["javascript:alert(1)", "data:text/plain,hello", "file:///tmp/run.sh",
                        "https://user@example.org/", "http://", "https://example.org/%0a/",
                        "https://example.org/\0x", "//server/path", "../README.md", "/tmp/../README.md"] {
            guard ChatDestination.open(invalid, using: record) != nil else { throw fail }
        }
        guard let url = URL(string: web), ChatDestination("http://example.org/") != nil,
              ChatDestination.open(web, using: record) == nil,
              ChatDestination.open(file, using: record) == nil,
              routes == [.web(url), .file(file)],
              ChatDestination.open(file, using: { _ in false })?.contains("Finder") == true else { throw fail }

        let raw = "🌏[参考**资料**](\(web))[报告](\(file))"
        let md = HistoryMessage.Markdown(text: "🌏参考资料报告", runs: [.init(start: 4, len: 2, style: 33)],
            tables: nil, links: [
                .init(start: -1, len: 1, kind: "web", target: web),
                .init(start: 0, len: 1, kind: "web", target: web),
                .init(start: 1, len: 1, kind: "file", target: file),
                .init(start: 0, len: 2, kind: "file", target: web),
                .init(start: 0, len: 2, kind: "web", target: "javascript:alert(1)"),
                .init(start: 2, len: 4, kind: "web", target: web),
                .init(start: 6, len: 2, kind: "file", target: file),
                .init(start: 8, len: Int.max, kind: "file", target: file)
            ])
        let row = HistoryMessage(role: "assistant", text: raw, at: 0, md: md)
        renderer.display(scroll, agent: "Codex", rows: [row], jump: 12)
        guard let storage = document.textStorage, document.string == md.text + "\n",
              renderer.originalMessage(at: 0) == raw, target(in: document, label: "🌏") == nil,
              target(in: document, label: "参考") == web, target(in: document, label: "资料") == web,
              target(in: document, label: "报告") == file,
              storage.attribute(.toolTip, at: 6, effectiveRange: nil) as? String == file,
              storage.attribute(.underlineStyle, at: 4, effectiveRange: nil) as? Int == NSUnderlineStyle.single.rawValue,
              storage.attribute(.link, at: 6, effectiveRange: nil) == nil else { throw fail }

        let view = ChatLinkTextView(frame: NSRect(x: 0, y: 0, width: 420, height: 160))
        view.textStorage?.setAttributedString(storage)
        guard view.textStorage?.length == storage.length,
              let layout = view.layoutManager, let box = view.textContainer else { throw fail }
        layout.ensureLayout(for: box)
        let glyph = layout.glyphIndexForCharacter(at: 4)
        let rect = layout.boundingRect(forGlyphRange: NSRange(location: glyph, length: 1), in: box)
        let point = NSPoint(x: view.textContainerOrigin.x + rect.midX, y: view.textContainerOrigin.y + rect.midY)
        guard view.linkTarget(at: point) == web, view.linkTarget(at: NSPoint(x: 390, y: point.y)) == nil
        else { throw fail }
        for (value, open, copy) in [(file, "在 Finder 中显示", "复制路径"), (web, "在浏览器中打开", "复制链接")] {
            let menu = NSMenu()
            view.addLinkItems(for: value, to: menu)
            guard menu.items.map(\.title) == [value, open, copy],
                  menu.items[1].representedObject as? String == value,
                  menu.items[2].representedObject as? String == value else { throw fail }
        }
        renderer.display(scroll, agent: "Codex", rows: [row], jump: 12, source: true)
        guard document.string == raw + "\n", !storage.containsChatTarget else { throw fail }
        print("AgentHub macOS chat links, UTF-16, native menu and inert source passed")
    }
}
