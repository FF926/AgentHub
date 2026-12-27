import AppKit
import SwiftUI

/// Only these two operations can leave the transcript. Keep the original text
/// for inspection and copying, including escaped URL characters and spaces.
enum ChatDestination: Equatable {
    case web(URL)
    case file(String)

    static let key = NSAttributedString.Key("AgentHub.ChatTarget")

    init?(_ target: String) {
        guard !target.isEmpty, target.rangeOfCharacter(from: .controlCharacters) == nil else { return nil }
        if target.hasPrefix("/") {
            guard !target.hasPrefix("//"), hub_valid_chat_target("file", target) else { return nil }
            self = .file(target)
        } else {
            guard !target.contains("\\"), !target.contains(where: { $0.isWhitespace }),
                  let parts = URLComponents(string: target),
                  let scheme = parts.scheme?.lowercased(), scheme == "https" || scheme == "http",
                  parts.host?.isEmpty == false, parts.user == nil, parts.password == nil,
                  let url = parts.url, !url.isFileURL, url.host?.isEmpty == false,
                  hub_valid_chat_target("web", target) else { return nil }
            self = .web(url)
        }
    }

    var kind: String {
        switch self { case .web: return "web"; case .file: return "file" }
    }

    // Revalidate on activation, including menu items retained across a refresh.
    static func open(_ target: String, using launch: (ChatDestination) -> Bool) -> String? {
        guard let destination = ChatDestination(target) else { return "链接地址无效或不受支持。" }
        if launch(destination) { return nil }
        switch destination {
        case .web: return "无法打开网页，请检查默认浏览器。"
        case .file: return "无法在 Finder 中定位，请检查路径和访问权限。"
        }
    }

    @MainActor func launch() -> Bool {
        switch self {
        case .web(let url):
            return NSWorkspace.shared.open(url)
        case .file(let path):
            guard FileManager.default.fileExists(atPath: path) else { return false }
            return NSWorkspace.shared.selectFile(path, inFileViewerRootedAtPath: "")
        }
    }
}

extension NSAttributedString {
    var containsChatTarget: Bool {
        var found = false
        enumerateAttribute(ChatDestination.key, in: NSRange(location: 0, length: length)) { value, _, stop in
            if value != nil { found = true; stop.pointee = true }
        }
        return found
    }
}

/// The separate table window can outlive the original chat or use a different
/// column order. A linked cell carries its own range metadata, never an index
/// into the live transcript.
@MainActor struct ChatLinkCell: NSViewRepresentable {
    let value: NSAttributedString
    let header: Bool

    func makeNSView(context: Context) -> ChatLinkTextView {
        let view = ChatLinkTextView(frame: NSRect(x: 0, y: 0, width: 320, height: 20))
        view.isEditable = false
        view.isSelectable = true
        view.isRichText = true
        view.isAutomaticLinkDetectionEnabled = false
        view.drawsBackground = false
        view.textContainerInset = .zero
        view.textContainer?.lineFragmentPadding = 0
        view.textContainer?.widthTracksTextView = true
        view.isVerticallyResizable = false
        view.isHorizontallyResizable = false
        return view
    }

    func updateNSView(_ view: ChatLinkTextView, context: Context) {
        let contents = NSMutableAttributedString(attributedString: value)
        let range = NSRange(location: 0, length: contents.length)
        contents.removeAttribute(.paragraphStyle, range: range)
        contents.addAttribute(.font, value: NSFont.systemFont(ofSize: 14, weight: header ? .semibold : .regular),
                              range: range)
        if view.textStorage?.isEqual(to: contents) != true { view.textStorage?.setAttributedString(contents) }
    }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView view: ChatLinkTextView, context: Context) -> CGSize? {
        let size = NSSize(width: min(320, max(72, proposal.width ?? 320)), height: CGFloat.greatestFiniteMagnitude)
        let rect = view.attributedString().boundingRect(with: size, options: [.usesLineFragmentOrigin, .usesFontLeading])
        return NSSize(width: min(size.width, max(72, ceil(rect.width) + 1)), height: ceil(rect.height) + 2)
    }
}

/// TextKit's built-in URL handling offers actions such as opening a file.
/// Leave .link to the work disclosures. Treat Markdown destinations as inert
/// NSString metadata until an explicit click on an actual glyph.
@MainActor class ChatLinkTextView: NSTextView {
    private var tracking: NSTrackingArea?

    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let tracking { removeTrackingArea(tracking) }
        let area = NSTrackingArea(rect: .zero, options: [.activeAlways, .inVisibleRect, .mouseMoved,
                                                        .mouseEnteredAndExited], owner: self, userInfo: nil)
        tracking = area
        addTrackingArea(area)
    }

    func linkTarget(at point: NSPoint) -> String? {
        guard let layout = layoutManager, let box = textContainer, let storage = textStorage,
              storage.length > 0 else { return nil }
        let p = NSPoint(x: point.x - textContainerOrigin.x, y: point.y - textContainerOrigin.y)
        let glyph = layout.glyphIndex(for: p, in: box)
        guard glyph < layout.numberOfGlyphs else { return nil }
        let index = layout.characterIndexForGlyph(at: glyph)
        guard index < storage.length,
              let target = storage.attribute(ChatDestination.key, at: index, effectiveRange: nil) as? String,
              layout.boundingRect(forGlyphRange: NSRange(location: glyph, length: 1), in: box).contains(p)
        else { return nil }
        return target
    }

    func actionHint(at point: NSPoint) -> String? { nil }

    override func mouseMoved(with event: NSEvent) {
        super.mouseMoved(with: event)
        let point = convert(event.locationInWindow, from: nil)
        let hint = actionHint(at: point) ?? linkTarget(at: point)
        if hint != nil { NSCursor.pointingHand.set() }
        else if toolTip != nil { NSCursor.iBeam.set() }
        if toolTip != hint { toolTip = hint }
    }

    override func mouseExited(with event: NSEvent) {
        toolTip = nil
        super.mouseExited(with: event)
    }

    override func mouseDown(with event: NSEvent) {
        let start = convert(event.locationInWindow, from: nil)
        // Peek without consuming a drag. AppKit must see the original press
        // and every drag event for selection, including autoscroll.
        guard event.clickCount == 1, event.modifierFlags.intersection([.shift, .command, .control, .option]).isEmpty,
              let target = linkTarget(at: start),
              let next = NSApp.nextEvent(matching: [.leftMouseDragged, .leftMouseUp], until: .distantFuture,
                                         inMode: .eventTracking, dequeue: false),
              next.type == .leftMouseUp, next.window === window else {
            super.mouseDown(with: event)
            return
        }
        guard let up = NSApp.nextEvent(matching: .leftMouseUp, until: .distantPast,
                                      inMode: .eventTracking, dequeue: true) else { return }
        let end = convert(up.locationInWindow, from: nil)
        guard up.window === window, window != nil, hypot(end.x - start.x, end.y - start.y) < 4,
              linkTarget(at: end) == target else { return }
        follow(target)
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        let menu = super.menu(for: event)
        guard let target = linkTarget(at: convert(event.locationInWindow, from: nil)) else { return menu }
        let result = menu ?? NSMenu()
        addLinkItems(for: target, to: result)
        return result
    }

    func addLinkItems(for target: String, to menu: NSMenu) {
        guard let link = ChatDestination(target) else { return }
        let file = link.kind == "file"
        let title = target.count <= 96 ? target : String(target.prefix(66)) + "…" + String(target.suffix(28))
        let label = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        label.isEnabled = false
        label.toolTip = target
        let open = NSMenuItem(title: file ? "在 Finder 中显示" : "在浏览器中打开",
                              action: #selector(openLinkItem(_:)), keyEquivalent: "")
        let copy = NSMenuItem(title: file ? "复制路径" : "复制链接",
                              action: #selector(copyLinkItem(_:)), keyEquivalent: "")
        for item in [open, copy] {
            item.target = self
            item.representedObject = target
        }
        if menu.numberOfItems > 0 { menu.insertItem(.separator(), at: 0) }
        menu.insertItem(copy, at: 0)
        menu.insertItem(open, at: 0)
        menu.insertItem(label, at: 0)
    }

    @objc private func openLinkItem(_ sender: NSMenuItem) {
        if let target = sender.representedObject as? String { follow(target) }
    }

    @objc private func copyLinkItem(_ sender: NSMenuItem) {
        guard let target = sender.representedObject as? String, copyTranscript(target) else { return }
        feedback(target.hasPrefix("/") ? "已复制路径" : "已复制链接")
    }

    private func follow(_ target: String) {
        if let error = ChatDestination.open(target, using: { $0.launch() }) { feedback(error) }
    }

    private weak var banner: NSTextField?
    private func feedback(_ message: String) {
        guard let host = window?.contentView else { return }
        banner?.removeFromSuperview()
        let label = NSTextField(labelWithString: "  \(message)  ")
        label.font = .systemFont(ofSize: 13, weight: .medium)
        label.textColor = .labelColor
        label.backgroundColor = .windowBackgroundColor
        label.drawsBackground = true
        label.wantsLayer = true
        label.layer?.cornerRadius = 7
        label.layer?.masksToBounds = true
        label.sizeToFit()
        let center = host.convert(NSPoint(x: visibleRect.midX, y: visibleRect.midY), from: self)
        label.setFrameOrigin(NSPoint(x: round(host.bounds.midX - label.frame.width / 2), y: round(center.y)))
        host.addSubview(label)
        banner = label
        DispatchQueue.main.asyncAfter(deadline: .now() + 2) { [weak label] in label?.removeFromSuperview() }
    }
}
