"""Writes THIRD-PARTY-NOTICES.txt: the licences of every library inside the programs."""
import collections, json, re, subprocess
from pathlib import Path

root = Path(__file__).parent.parent
targets = ["x86_64-pc-windows-msvc", "aarch64-apple-darwin", "x86_64-apple-darwin"]
packages, texts = {}, collections.defaultdict(set)
for t in targets:
    meta = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", t], cwd=root))
    by_id = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    todo, seen = list(meta["workspace_members"]), set()
    while todo:
        i = todo.pop()
        if i in seen:
            continue
        seen.add(i)
        todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    for i in seen - set(meta["workspace_members"]):
        packages[i] = by_id[i]

name = re.compile(r"(licen[cs]e|copying|notice|copyright|unlicense)", re.I)
missing = []
for p in sorted(packages.values(), key=lambda p: (p["name"], p["version"])):
    folder = Path(p["manifest_path"]).parent
    files = [f for f in sorted(folder.rglob("*")) if f.is_file() and name.search(f.name) and f.suffix.lower() in ("", ".txt", ".md", ".mit", ".apache", ".bsd") and f.stat().st_size < 100_000]
    label = f'{p["name"]} {p["version"]}'
    if not files:
        missing.append(p)
    for f in files:
        texts[f.read_text("utf-8", "replace").replace("\r\n", "\n").strip()].add(label)

def without_unused_fonts(text):
    """typst-assets describes fonts that Muunna does not take: New Computer Modern."""
    rule = "=" * 80
    return rule.join(b for b in text.split(rule) if "NewCM" not in b and b.strip())


for t in [t for t, u in texts.items() if any(x.startswith("typst-assets") for x in u) and "NewCM" in t]:
    texts[without_unused_fonts(t)] |= texts.pop(t)

# Libraries published without the text of their licence.
ours = {"alloc-stdlib": "alloc-stdlib.txt", "block2": "objc2.txt", "dispatch2": "objc2.txt"}
here = root / "packaging/licences"
apache = next(t for t in texts if t.startswith("Apache License") and "END OF TERMS" in t)
left = []
for p in missing:
    label = f'{p["name"]} {p["version"]}'
    known = ours.get(p["name"]) or ("objc2.txt" if p["name"].startswith("objc2") else None)
    if known:
        texts[(here / known).read_text("utf-8").strip()].add(label)
    elif "Apache-2.0" in p["license"]:
        people = ", ".join(re.sub(r" *<.*?>", "", a) for a in p["authors"])
        texts[apache].add(label + (f" (by {people})" if people else ""))
    elif "CC0-1.0" not in p["license"]:
        left.append(p)
texts[(here / "syntaxes.md").read_text("utf-8").strip()].add("the syntax colours of two-face, for blocks of code")

line = "=" * 78
out = ["Muunna is made with the libraries below. Thanks to their authors.\n"]
for p in sorted(packages.values(), key=lambda p: p["name"]):
    out.append(f'{p["name"]} {p["version"]} - {p["license"] or "see its licence file"} - {p["repository"] or ""}'.rstrip(" -"))
out.append("""
The Windows version also comes with files of the Windows App SDK and WebView2, (c) Microsoft
Corporation, distributed under the Microsoft Software License Terms of these packages:
https://www.nuget.org/packages/Microsoft.WindowsAppSDK.Runtime
https://www.nuget.org/packages/Microsoft.Web.WebView2
""")
texts[(root / "crates/muunna-core/fonts/LICENSE.txt").read_text("utf-8").strip()].add("the fonts Libertinus Serif and DejaVu Sans Mono, and in the macOS version Carlito and Caladea")
for text, users in sorted(texts.items(), key=lambda x: sorted(x[1])):
    out += [line, "Used by: " + ", ".join(sorted(users)), line, text, ""]
(root / "THIRD-PARTY-NOTICES.txt").write_text("\n".join(out), "utf-8")
kinds = collections.Counter(p["license"] for p in packages.values())
print(len(packages), "libraries;", len(texts), "texts")
for k, n in kinds.most_common():
    print(n, k)
print("without a licence file:", ", ".join(f'{p["name"]} ({p["license"]})' for p in left))
