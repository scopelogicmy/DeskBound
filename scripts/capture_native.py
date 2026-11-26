#!/usr/bin/env python3
import argparse
import json
from pathlib import Path
import subprocess
import sys

WINDOW_QUERY = """
import CoreGraphics
import Foundation
let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String:Any]] ?? []
let records = windows.compactMap { window -> [String:Int]? in
    guard let pid = window[kCGWindowOwnerPID as String] as? Int,
          let id = window[kCGWindowNumber as String] as? Int,
          let layer = window[kCGWindowLayer as String] as? Int,
          layer == 0 else { return nil }
    return ["pid":pid, "id":id]
}
let data = try JSONSerialization.data(withJSONObject: records)
print(String(data: data, encoding: .utf8) ?? "[]")
"""


def main():
    parser = argparse.ArgumentParser(description="Capture a visible macOS native window, including egui overlays")
    parser.add_argument("--pid", type=int, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("Native capture currently supports macOS only")
    if args.output.suffix.lower() != ".png":
        parser.error("Output must end in .png")
    query = subprocess.run(["swift", "-e", WINDOW_QUERY], capture_output=True, text=True, check=True, timeout=30)
    windows = [window for window in json.loads(query.stdout) if window["pid"] == args.pid]
    if len(windows) != 1:
        raise RuntimeError(f"Expected one visible window for process {args.pid}, found {len(windows)}")
    args.output.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(["/usr/sbin/screencapture", "-x", "-l", str(windows[0]["id"]), str(args.output)], check=True, timeout=15)
    if not args.output.is_file() or args.output.stat().st_size == 0:
        raise RuntimeError("Native capture produced no image")
    print(args.output.resolve())


if __name__ == "__main__":
    main()
