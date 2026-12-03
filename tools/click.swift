// Clicks at screen coordinates (points): `click X Y`. Needs the macOS "Accessibility"
// permission for the terminal. Used by screenshot.sh (CLICKS) to check interactions.
import CoreGraphics
import Foundation

let args = CommandLine.arguments.dropFirst().compactMap { Double($0) }
guard args.count == 2 else {
    FileHandle.standardError.write("usage: click X Y\n".data(using: .utf8)!)
    exit(1)
}
let point = CGPoint(x: args[0], y: args[1])
let source = CGEventSource(stateID: .hidSystemState)
for type in [CGEventType.mouseMoved, .leftMouseDown, .leftMouseUp] {
    let event = CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: point, mouseButton: .left)
    event?.post(tap: .cghidEventTap)
    usleep(60_000)
}
