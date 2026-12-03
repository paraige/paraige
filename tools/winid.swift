// Prints "<window id> <x> <y> <width> <height>" for each on-screen window of a process.
// Argument: a process id (exact match), or a name (case-insensitive substring of the owner).
import CoreGraphics
import Foundation

let target = CommandLine.arguments.dropFirst().first ?? "paraige"
let pid = Int(target)
let options: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
let windows = CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]] ?? []
for window in windows {
    let layer = window[kCGWindowLayer as String] as? Int ?? -1
    guard layer == 0 else { continue }
    if let pid {
        guard (window[kCGWindowOwnerPID as String] as? Int) == pid else { continue }
    } else {
        let owner = (window[kCGWindowOwnerName as String] as? String ?? "").lowercased()
        guard owner.contains(target.lowercased()) else { continue }
    }
    let id = window[kCGWindowNumber as String] as? Int ?? 0
    let bounds = window[kCGWindowBounds as String] as? [String: Double] ?? [:]
    print(id, Int(bounds["X"] ?? 0), Int(bounds["Y"] ?? 0), Int(bounds["Width"] ?? 0), Int(bounds["Height"] ?? 0))
}
