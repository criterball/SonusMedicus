"""Writes app/licences/THIRD-PARTY.txt: every library that ends up in the program (all shipped targets), with its own
licence texts. Run it after changing dependencies (cargo must have fetched them):  python -I scripts/make-licences.py"""
import json, os, re, subprocess, sys, collections
root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
app = os.path.join(root, "app")
def cargo(*a): return subprocess.run(["cargo", *a], cwd=app, capture_output=True, text=True, encoding="utf-8", check=True).stdout
used = set()
for t in ("x86_64-pc-windows-msvc", "aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-unknown-linux-gnu"):
    for l in cargo("tree", "-e", "normal", "--target", t, "--prefix", "none", "--format", "{p}").splitlines():
        m = re.match(r"(\S+) v(\S+)", l)
        if m: used.add(m.groups())
pk = {(p["name"], p["version"]): p for p in json.loads(cargo("metadata", "--format-version", "1"))["packages"]}
texts, lines, missing = collections.OrderedDict(), [], []
def norm(t): return re.sub(r"\s+", " ", t).strip()
for k in sorted(used):
    p = pk[k]
    if p["name"] == "sonusmedicus": continue
    d = os.path.dirname(p["manifest_path"]); files = []
    for b, _, fs in os.walk(d):
        if b[len(d):].count(os.sep) > 2: continue
        files += [os.path.join(b, f) for f in fs if re.match(r"(?i)(licen[sc]e|copying|copyright|notice|unlicense|ofl|ufl)", f) and not f.endswith((".rs", ".py"))]
    lines.append(f"{p['name']} {p['version']} | {p['license'] or p['license_file']} | {p['repository'] or 'crates.io'}" + (f" | by {', '.join(re.sub(r' *<[^>]*>', '', a) for a in p['authors'])}" if p["authors"] else ""))
    if not files: missing.append((k, p["license"]))
    for f in sorted(files):
        t = open(f, encoding="utf-8", errors="replace").read().replace("\r\n", "\n").strip()
        texts.setdefault(norm(t), [t, []])[1].append(f"{p['name']} {p['version']}")
extra = [("Atkinson Hyperlegible font", "app/fonts/src/AtkinsonHyperlegible-OFL.txt"), ("JetBrains Mono font", "app/fonts/src/JetBrainsMono-OFL.txt"), ("Inter font", "app/fonts/src/Inter-OFL.txt"), ("Tabler Icons", "app/fonts/src/Tabler-LICENSE.txt")]
for n, f in extra:
    t = open(os.path.join(root, f), encoding="utf-8").read().replace("\r\n", "\n").strip()
    texts.setdefault(norm(t), [t, []])[1].append(n)
rustc = subprocess.run(["rustc", "--print", "sysroot"], capture_output=True, text=True, cwd=app).stdout.strip()
out = ["THIRD-PARTY SOFTWARE IN SONUSMEDICUS", "", "SonusMedicus itself is GPL-3.0-or-later. It is built with the work of the people below; thank you.",
       "Where a library offers a choice of licences (\"MIT OR Apache-2.0\"), any of them may be used.", "",
       "Rust standard library | MIT OR Apache-2.0 | https://github.com/rust-lang/rust | by The Rust Project contributors",
       "LAME (makes MP3 files; inside mp3lame-sys) | LGPL-2.0-or-later | https://lame.sourceforge.io", "Atkinson Hyperlegible font | OFL-1.1 | https://www.brailleinstitute.org/freefont", "JetBrains Mono font | OFL-1.1 | https://github.com/JetBrains/JetBrainsMono",
       "Inter font | OFL-1.1 | https://github.com/rsms/inter", "Tabler Icons | MIT | https://github.com/tabler/tabler-icons", *lines, ""]
if missing:
    out += ["These bring no licence file of their own; the standard text of the licence named above, printed below, applies:", *("  %s %s | %s" % (*k, l) for k, l in missing), ""]
for t, who in texts.values():
    out += ["=" * 78, "Applies to: " + ", ".join(dict.fromkeys(who)), "", t, ""]
o = os.path.join(app, "licences", "THIRD-PARTY.txt")
open(o, "w", encoding="utf-8", newline="\n").write("\n".join(out))
print(len(lines), "libraries,", len(texts), "different texts,", os.path.getsize(o) // 1000, "KB; without own licence file:"); [print("  ", *k, "|", l) for k, l in missing]
