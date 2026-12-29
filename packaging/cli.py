"""Package the native release build of muunna-cli separately from the desktop app."""

import subprocess
import sys
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile

root = Path(__file__).resolve().parents[1]
system = {"win32": "windows", "darwin": "macos"}.get(sys.platform)
if not system:
    sys.exit("Build this archive on Windows or macOS.")

suffix = ".exe" if system == "windows" else ""
binary = root / "target" / "release" / ("muunna" + suffix)
if not binary.is_file():
    sys.exit("Run cargo build --release --locked -p muunna-cli --target-dir target first.")

flags = subprocess.CREATE_NO_WINDOW if system == "windows" else 0
version = subprocess.check_output([binary, "--version"], text=True, creationflags=flags).split()[1]
archive = root / "target" / "cli" / f"muunna-cli-{version}-{system}.zip"
archive.parent.mkdir(exist_ok=True)
try:
    output = archive.open("xb")
except FileExistsError:
    sys.exit(f"Archive already exists: {archive}")

try:
    with output, ZipFile(output, "w", ZIP_DEFLATED) as package:
        package.write(binary, "muunna-cli" + suffix)
        for name in ("LICENSE", "THIRD-PARTY-NOTICES.txt"):
            package.write(root / name, name)
except BaseException:
    archive.unlink()
    raise
print(archive)
