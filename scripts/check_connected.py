import argparse
import os
from pathlib import Path
import secrets
import selectors
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--bin-dir", type=Path, default=Path("target/debug"))
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=False)
    binaries = args.bin_dir.resolve()
    environment = os.environ.copy()
    environment["DESKBOUND_TOKEN"] = secrets.token_hex(32)
    with tempfile.TemporaryDirectory(prefix="deskbound-connected-service-") as state:
        with (args.output / "service.log").open("w") as log:
            service = subprocess.Popen(
                [str(binaries / "deskbound-service"), "--data-dir", state, "--port", "0"],
                env=environment, stdout=subprocess.PIPE, stderr=log, text=True,
            )
            try:
                with selectors.DefaultSelector() as selector:
                    selector.register(service.stdout, selectors.EVENT_READ)
                    if not selector.select(15):
                        raise RuntimeError("Service startup timed out")
                    line = service.stdout.readline().strip()
                if " at http://" not in line:
                    raise RuntimeError("Service did not report its ready address")
                url = line.split(" at ", 1)[1]
                subprocess.run(
                    [str(binaries / "deskbound-acceptance"), "--connected", url, "--report", str(args.output / "scenario")],
                    env=environment, check=True, timeout=90,
                )
            finally:
                if service.poll() is None:
                    service.terminate()
                try:
                    service.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    service.kill()
                    service.wait(timeout=5)
                service.stdout.close()


if __name__ == "__main__":
    main()
