"""Writes the license texts of everything built into the programs. Run from the repository root:

    python scripts/third_party_notices.py THIRD-PARTY-NOTICES.txt
"""
import json
import pathlib
import subprocess
import sys

PREFIXES = ("license", "licence", "copying", "notice", "unlicense")


def run(*command, **options):
    return subprocess.run(command, check=True, capture_output=True, encoding="utf-8", shell=command[0] == "pnpm", **options).stdout


def texts(folder):
    return [f.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip()
            for f in sorted(folder.iterdir()) if f.is_file() and f.name.lower().startswith(PREFIXES)]


def crates():
    meta = json.loads(run("cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", "x86_64-pc-windows-msvc"))
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    # Only what ends up in a program: normal dependencies, not build or test ones.
    todo, seen = list(meta["workspace_members"]), set()
    while todo:
        current = todo.pop()
        if current not in seen:
            seen.add(current)
            todo += [d["pkg"] for d in nodes[current]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    for key in seen:
        p = packages[key]
        if p["source"]:
            yield p["name"], p["version"], p["license"], p["authors"], texts(pathlib.Path(p["manifest_path"]).parent)


def packages():
    listed = json.loads(run("pnpm", "--dir", "ui", "licenses", "list", "--prod", "--json"))
    # Svelte is a build dependency whose runtime is bundled into the interface.
    svelte = pathlib.Path("ui/node_modules/svelte").resolve()
    yield "svelte", json.loads((svelte / "package.json").read_text(encoding="utf-8"))["version"], "MIT", [], texts(svelte)
    for license_name, entries in listed.items():
        for entry in entries:
            for version, path in zip(entry["versions"], entry["paths"]):
                yield entry["name"], version, license_name, [entry.get("author") or ""], texts(pathlib.Path(path))


def main(out):
    found = sorted({(n, v, l or "see its repository", ", ".join(a), tuple(t)) for n, v, l, a, t in [*crates(), *packages()]})
    by_text, without = {}, []
    for name, version, license_name, authors, file_texts in found:
        for text in file_texts:
            by_text.setdefault(text, []).append(f"{name} {version}")
        if not file_texts:
            without.append(f"{name} {version}: {license_name}" + (f", by {authors}" if authors else ""))
    lines = ["Third-party software built into Liberty", "", f"{len(found)} packages. Each keeps its own license.", ""]
    lines += [f"{n} {v}: {l}" for n, v, l, _, _ in found]
    if without:
        lines += ["", "Packages that ship no license file of their own:", *without]
    for text, users in sorted(by_text.items(), key=lambda item: item[1]):
        lines += ["", "=" * 78, "Used by: " + ", ".join(users), "=" * 78, "", text]
    pathlib.Path(out).write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(len(found), "packages,", len(by_text), "license texts,", len(without), "without a file")


if __name__ == "__main__":
    main(sys.argv[1])
