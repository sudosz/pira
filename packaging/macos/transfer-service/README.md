# Opt-in Finder action (developer preview)

This source-only adapter uses the documented macOS [Services provider](https://developer.apple.com/library/archive/documentation/Cocoa/Conceptual/SysServices/Articles/providing.html) interface and [Finder-specific Services metadata](https://developer.apple.com/library/archive/documentation/Cocoa/Conceptual/SysServices/Articles/properties.html). A selected local file URL becomes one exact argument to `pira-desktop --transfer`. The action opens review; it supplies no destination and cannot start a copy. There is no clipboard watcher, keyboard override or elevated service.

## Build and try it on a Mac

Use macOS with Xcode Command Line Tools, Python 3 and a trusted Pira.app build that supports `--transfer`. Build into an existing scratch directory of your choice:

```sh
python3 packaging/macos/transfer-service/build.py --app /Applications/Pira.app --out /path/to/scratch
```

The builder produces an unsigned, unregistered `Pira Transfer.service`. It does not install anything. If you choose to enable it, put the finished bundle in your own `~/Library/Services` folder and enable **Copy with Pira…** under Services in Keyboard Shortcuts if needed. In Finder, select a few disposable regular files and choose **Services → Copy with Pira…**. Verify that all selected paths are shown in review, that nothing is copied merely by opening the window, and that paths with spaces, accents or Persian characters remain distinct. The action needs a file selection; it does not add a menu to empty Finder backgrounds. If you move Pira.app, rebuild the service with the new app path. To opt out, disable the action or remove only this user service bundle.

Run the portable checks with `python3 -B packaging/macos/transfer-service/test.py`. They validate the Services metadata, selected app path and end-to-end argument forwarding through the launcher, not Finder discovery, code signing or Apple integration on a real desktop. Those checks remain required before distributing this helper in a release.
