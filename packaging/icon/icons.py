"""Makes muunna.ico and Muunna.icns from muunna.png (muunna muunna.svg --to png --dpi 96)."""
import io, struct, sys
from pathlib import Path
from PIL import Image

here = Path(__file__).parent
big = Image.open(sys.argv[1]).convert("RGBA")

def png(size, image=big):
    out = io.BytesIO()
    image.resize((size, size), Image.LANCZOS).save(out, "PNG", optimize=True)
    return out.getvalue()

# Windows icons fill their square, macOS ones keep a margin.
full = big.crop((90, 90, 934, 934))
sizes = [16, 20, 24, 32, 40, 48, 64, 256]
full.resize((256, 256), Image.LANCZOS).save(here / "muunna.ico", sizes=[(s, s) for s in sizes])
for name, size in {"Square44x44Logo": 44, "Square150x150Logo": 150, "StoreLogo": 50}.items():
    (here.parent / "windows" / "assets").mkdir(exist_ok=True)
    (here.parent / "windows" / "assets" / f"{name}.png").write_bytes(png(size, full))

parts = {b"ic11": 32, b"ic12": 64, b"ic07": 128, b"ic13": 256, b"ic08": 256, b"ic14": 512, b"ic09": 512, b"ic10": 1024}
body = b"".join(k + struct.pack(">I", len(d) + 8) + d for k, s in parts.items() for d in [png(s)])
(here / "Muunna.icns").write_bytes(b"icns" + struct.pack(">I", len(body) + 8) + body)
