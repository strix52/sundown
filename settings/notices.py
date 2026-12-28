"""Writes ../THIRD-PARTY-NOTICES.md for the crates linked into sundown.exe and sundown-settings.exe.
Run after a dependency change:  python notices.py"""
import collections, json, pathlib, re, subprocess

TARGET = "x86_64-pc-windows-msvc"
OURS = {"sundown", "sundown-settings", "sundown-shared"}
HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent

# Packages that ship no licence file: the upstream texts, kept in licenses/. mit.txt is the plain MIT
# text without a copyright line: AccessKit has it so, and `mac` and `seahash` have no text at all.
# The key has the version, so an updated package shows up as "no text" until someone checks it.
FALLBACK = {
    "accesskit 0.24.1": ["mit.txt", "accesskit-chromium.txt"],
    "accesskit_consumer 0.38.0": ["mit.txt", "accesskit-chromium.txt"],
    "accesskit_windows 0.34.0": ["mit.txt", "accesskit-chromium.txt"],
    "gpui-kit 1.1.0": ["gpui-kit.txt"],
    "lyon_geom 1.0.20": ["lyon.txt"],
    "lyon_path 1.0.19": ["lyon.txt"],
    "mac 0.1.1": ["mit.txt"],
    "profiling 1.0.18": ["profiling.txt"],
    "rust-i18n-support 4.2.4": ["rust-i18n.txt"],
    "seahash 4.1.0": ["mit.txt"],
    "svg_fmt 0.4.5": ["svg_fmt.txt"],
    "taffy 0.16.1": ["taffy.txt"],
}


def linked_packages(folder):
    run = lambda *a: subprocess.run(a, cwd=folder, capture_output=True, text=True, encoding="utf-8", check=True).stdout
    tree = run("cargo", "tree", "--locked", "-e", "normal,no-proc-macro", "--target", TARGET, "--prefix", "none")
    linked = {tuple(line.split()[:2]) for line in tree.splitlines()}
    return {
        f'{p["name"]} {p["version"]}': p
        for p in json.loads(run("cargo", "metadata", "--locked", "--format-version", "1"))["packages"]
        if (p["name"], "v" + p["version"]) in linked and p["name"] not in OURS
    }


app, settings = linked_packages(ROOT / "app"), linked_packages(HERE)
assert app.keys() <= settings.keys(), "the intro says that sundown-settings.exe has every library in the table"
assert all(p["license"] == "MIT OR Apache-2.0" for p in app.values()), "the intro gives one license for sundown.exe"
packages = settings.values()
texts = collections.OrderedDict()
rows, holders, missing = [], [], []


def add_text(name, file):
    text = file.read_text("utf-8", "replace").strip()
    key = re.sub(r"\s+", " ", text)
    if key:
        texts.setdefault(key, (text, []))[1].append(name)
    return bool(key)


for p in sorted(packages, key=lambda p: p["name"]):
    name = f'{p["name"]} {p["version"]}'
    url = p["repository"] or f'https://crates.io/crates/{p["name"]}'
    rows.append(f'| {name} | {p["license"] or "see license text"} | {url} |')
    root = pathlib.Path(p["manifest_path"]).parent
    found = False
    mit = "MIT" in (p["license"] or "")
    for f in sorted(root.iterdir()):
        if mit and re.search(r"(?i)apache|unlicense|zlib|bsl|boost", f.name):
            continue  # used under MIT
        if f.is_file() and re.match(r"(?i)(licen[cs]e|copying|copyright|notice|unlicense)", f.name):
            found |= add_text(name, f)
    if found:
        continue
    files = FALLBACK.get(name, [])
    for file in files:
        add_text(name, HERE / "licenses" / file)
    if not files:
        missing.append(name)
    elif "mit.txt" in files:
        # No copyright line in the text, so quote the ones in the source files.
        lines = {
            line.strip("/ ")
            for f in root.glob("src/**/*.rs")
            for line in f.read_text("utf-8", "replace").splitlines()
            if line.startswith("// Copyright")
        }
        holders.append(f"- {name}: " + (
            "its source files say: " + " ".join(sorted(lines)) if lines
            else "the package names no copyright holder. The text is the standard one of its declared license, MIT."))
# cargo tree does not list it. Its MIT text has no copyright line.
add_text("Rust standard library", HERE / "licenses" / "mit.txt")
holders.append("- Rust standard library: The Rust Project Contributors.")
out = [
    "# Third-party notices", "",
    "`sundown-settings.exe` contains the open-source libraries below. `sundown.exe` contains only "
    + ", ".join(f"`{name}`" for name in sorted(app)) + " (all MIT OR Apache-2.0). Where a library offers a choice of licenses that includes MIT, Sundown uses it under MIT.",
    "", "Both programs also contain the [Rust standard library](https://github.com/rust-lang/rust), used under MIT.",
    "", "The icons are from [Lucide](https://lucide.dev) (ISC), partly derived from Feather (MIT). "
    "`settings/notices.py` writes this file.", "",
    "| Library | License | Source |", "| --- | --- | --- |", *rows, "",
    "## Copyright holders not named in the license text", "", *holders, "", "## License texts", "",
]
for text, names in texts.values():
    out += [", ".join(dict.fromkeys(names)), "", "```text", text.replace("```", "'''"), "```", ""]
(ROOT / "THIRD-PARTY-NOTICES.md").write_text("\n".join(out), "utf-8", newline="\n")
print(len(packages), "crates,", len(texts), "texts; no text:", missing)
print("unusual:", [(p["name"], p["license"]) for p in packages if not re.search("MIT|Apache|Zlib|BSD|Unicode|BSL|0BSD|ISC", p["license"] or "")])
