// Scrolls the mouse wheel at screen coordinates (points): `scroll X Y LINES` (negative: down).
// Used by screenshot.sh (CLICKS "s:LINES") to see the bottom of a long page.
import CoreGraphics
import Foundation

let args = CommandLine.arguments.dropFirst().compactMap { Double($0) }
guard args.count == 3 else {
    FileHandle.standardError.write("usage: scroll X Y LINES\n".data(using: .utf8)!)
    exit(1)
}
let source = CGEventSource(stateID: .hidSystemState)
let point = CGPoint(x: args[0], y: args[1])
CGEvent(mouseEventSource: source, mouseType: .mouseMoved, mouseCursorPosition: point, mouseButton: .left)?
    .post(tap: .cghidEventTap)
usleep(60_000)
// Several small steps: some views ignore a single large delta.
let lines = Int32(args[2])
let step: Int32 = lines < 0 ? -5 : 5
var left = lines
while left != 0 {
    let delta = abs(left) < abs(step) ? left : step
    CGEvent(scrollWheelEvent2Source: source, units: .line, wheelCount: 1, wheel1: delta, wheel2: 0, wheel3: 0)?
        .post(tap: .cghidEventTap)
    left -= delta
    usleep(30_000)
}
