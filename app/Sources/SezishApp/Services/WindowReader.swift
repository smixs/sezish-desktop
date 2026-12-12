import AppKit
import Carbon
import SezishCore

/// One local read per press, on a worker. Never request extra access, take a
/// screenshot, or put a window's contents in logs or a recognition request.
nonisolated enum WindowReader {
    @MainActor static func capture() -> (@Sendable () -> WindowVocabulary)? {
        guard AXIsProcessTrusted(), !IsSecureEventInputEnabled(),
              let pid = NSWorkspace.shared.frontmostApplication?.processIdentifier,
              pid != getpid() else { return nil }
        return { read(pid: pid) }
    }

    static func read(pid: pid_t) -> WindowVocabulary {
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.04)
        let deadline = ContinuousClock.now + .milliseconds(180)
        func attribute(_ item: AXUIElement, _ name: String) -> CFTypeRef? {
            guard !Task.isCancelled, ContinuousClock.now < deadline else { return nil }
            var result: CFTypeRef?
            AXUIElementCopyAttributeValue(item, name as CFString, &result)
            return result
        }
        func element(_ name: String) -> AXUIElement? {
            guard let item = attribute(app, name), CFGetTypeID(item) == AXUIElementGetTypeID()
            else { return nil }
            return (item as! AXUIElement)
        }
        func visibleText(_ item: AXUIElement) -> String? {
            if let raw = attribute(item, "AXVisibleCharacterRange"),
               CFGetTypeID(raw) == AXValueGetTypeID() {
                var range = CFRange()
                guard AXValueGetValue(raw as! AXValue, .cfRange, &range),
                      range.location >= 0, range.length > 0 else { return nil }
                range.length = min(range.length, 4096)
                guard let value = AXValueCreate(.cfRange, &range) else { return nil }
                var text: CFTypeRef?
                AXUIElementCopyParameterizedAttributeValue(item, "AXStringForRange" as CFString, value, &text)
                if let text = text as? String { return text }
                // A range can be only one page of a long document.
                guard range.location == 0, attribute(item, "AXNumberOfCharacters") as? Int == range.length
                else { return nil }
            }
            if let count = attribute(item, "AXNumberOfCharacters") as? Int, count > 4096 { return nil }
            guard let value = attribute(item, "AXValue") as? String, value.utf16.count <= 4096
            else { return nil }
            return value
        }

        guard !IsSecureEventInputEnabled(), let window = element("AXFocusedWindow")
        else { return WindowVocabulary("") }
        let focus = element("AXFocusedUIElement")
        var queue = [window]
        if let focus, !CFEqual(focus, window) { queue.append(focus) }
        var text = ""
        var index = 0
        while index < queue.count, !Task.isCancelled, ContinuousClock.now < deadline, text.utf8.count < 12_000 {
            let item = queue[index]
            index += 1
            AXUIElementSetMessagingTimeout(item, 0.04)
            guard let role = attribute(item, "AXRole") as? String,
                  role != "AXSecureTextField", attribute(item, "AXSubrole") as? String != "AXSecureTextField",
                  attribute(item, "AXProtectedContent") as? Bool != true,
                  attribute(item, "AXHidden") as? Bool != true else { continue }
            if let title = attribute(item, "AXTitle") as? String {
                text += " " + title.prefix(512)
            }
            if ["AXStaticText", "AXTextField", "AXTextArea", "AXComboBox", "AXHeading"].contains(role),
               let value = visibleText(item) {
                text += " " + value
            }
            let room = 140 - queue.count
            guard room > 0, ContinuousClock.now < deadline else { continue }
            var children: CFArray?
            if AXUIElementCopyAttributeValues(item, "AXVisibleChildren" as CFString, 0, room, &children) != .success {
                AXUIElementCopyAttributeValues(item, "AXChildren" as CFString, 0, room, &children)
            }
            for child in children as? [AXUIElement] ?? [] {
                if let focus, CFEqual(child, focus) { continue }
                queue.append(child)
            }
        }
        return WindowVocabulary(text)
    }
}
