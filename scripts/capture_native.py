#!/usr/bin/env python3
import argparse
import json
from pathlib import Path
import subprocess
import sys
import time

WINDOW_QUERY = """
import CoreGraphics
import Foundation
let windows = CGWindowListCopyWindowInfo([.optionAll, .excludeDesktopElements], kCGNullWindowID) as? [[String:Any]] ?? []
let records = windows.compactMap { window -> [String:Int]? in
    guard let pid = window[kCGWindowOwnerPID as String] as? Int,
          let id = window[kCGWindowNumber as String] as? Int,
          let layer = window[kCGWindowLayer as String] as? Int,
          layer == 0,
          let bounds = window[kCGWindowBounds as String] as? [String:Any],
          let width = bounds["Width"] as? Double,
          let height = bounds["Height"] as? Double,
          width >= 300, height >= 200 else { return nil }
    let main = (window[kCGWindowName as String] as? String) == "DeskBound" ? 1 : 0
    return ["pid":pid, "id":id, "area":Int(width * height), "main":main]
}
let data = try JSONSerialization.data(withJSONObject: records)
print(String(data: data, encoding: .utf8) ?? "[]")
"""


def main():
    parser = argparse.ArgumentParser(description="Capture a macOS native application window, including egui overlays")
    parser.add_argument("--pid", type=int, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("Native capture currently supports macOS only")
    if args.output.suffix.lower() != ".png":
        parser.error("Output must end in .png")
    deadline = time.monotonic() + 20
    windows = []
    while time.monotonic() < deadline:
        query = subprocess.run(["swift", "-e", WINDOW_QUERY], capture_output=True, text=True, check=True, timeout=30)
        windows = [window for window in json.loads(query.stdout) if window["pid"] == args.pid]
        if windows:
            break
        time.sleep(.25)
    if not windows:
        raise RuntimeError(f"No application-sized native window found for process {args.pid}")
    window = max(windows, key=lambda window: (window["main"], window["area"]))
    args.output.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(["/usr/sbin/screencapture", "-x", "-l", str(window["id"]), str(args.output)], check=True, timeout=15)
    if not args.output.is_file() or args.output.stat().st_size == 0:
        raise RuntimeError("Native capture produced no image")
    print(args.output.resolve())


if __name__ == "__main__":
    main()
