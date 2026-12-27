import CoreGraphics
import Foundation

guard CommandLine.arguments.count == 2,
      let pid = Int32(CommandLine.arguments[1]), pid > 0 else {
    fatalError("Expected the exact disposable desktop process ID")
}

let deadline = Date().addingTimeInterval(20)
while Date() < deadline {
    // Match only the launched application's normal, nonempty window.
    let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements],
                                              kCGNullWindowID) as? [[String: Any]] ?? []
    if windows.contains(where: { window in
        guard let owner = window[kCGWindowOwnerPID as String] as? NSNumber,
              let layer = window[kCGWindowLayer as String] as? NSNumber,
              let bounds = window[kCGWindowBounds as String] as? [String: NSNumber] else {
            return false
        }
        return owner.int32Value == pid && layer.intValue == 0
            && (bounds["Width"]?.doubleValue ?? 0) >= 200
            && (bounds["Height"]?.doubleValue ?? 0) >= 100
    }) {
        print("Native window observed for the exact packaged process.")
        exit(0)
    }
    Thread.sleep(forTimeInterval: 0.2)
}
fputs("No normal on-screen window from the packaged process. GUI verification failed.\n", stderr)
exit(1)
