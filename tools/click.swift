// Clicks at screen coordinates (points): `click X Y [COUNT]` (COUNT 2: double-click). Needs the
// macOS "Accessibility" permission for the terminal. Used by screenshot.sh (CLICKS) to check
// interactions.
import CoreGraphics
import Foundation

let args = CommandLine.arguments.dropFirst().compactMap { Double($0) }
guard args.count == 2 || args.count == 3 else {
    FileHandle.standardError.write("usage: click X Y [COUNT]\n".data(using: .utf8)!)
    exit(1)
}
let point = CGPoint(x: args[0], y: args[1])
let count = args.count == 3 ? Int64(args[2]) : 1
let source = CGEventSource(stateID: .hidSystemState)
let moved = CGEvent(mouseEventSource: source, mouseType: .mouseMoved, mouseCursorPosition: point, mouseButton: .left)
moved?.post(tap: .cghidEventTap)
usleep(60_000)
for click in 1...count {
    for type in [CGEventType.leftMouseDown, .leftMouseUp] {
        let event = CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: point, mouseButton: .left)
        // The click count tells the app a second click is a double-click.
        event?.setIntegerValueField(.mouseEventClickState, value: click)
        event?.post(tap: .cghidEventTap)
        usleep(count > 1 ? 30_000 : 60_000)
    }
}
