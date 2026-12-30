"""Escribe las licencias de las dependencias que van dentro de la app."""
import json
import pathlib
import subprocess

meta = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", "aarch64-apple-darwin"]))
print("lpac includes the following third-party packages.\n")
texts = {}
for p in sorted(meta["packages"], key=lambda p: p["name"]):
    if p["id"] in meta["workspace_members"]:
        continue
    name = f'{p["name"]} {p["version"]}'
    print(f'{name}  [{p["license"] or "see license file"}]  {p["repository"] or ""}')
    root = pathlib.Path(p["manifest_path"]).parent
    for f in sorted(root.rglob("*")):
        if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "OFL", "UFL")):
            if f.suffix.lower() in ("", ".txt", ".md") or f.suffix[1:].isupper():
                texts.setdefault(f.read_text(errors="replace").strip(), []).append(name)
for text, names in texts.items():
    print("\n" + "=" * 78 + "\n" + ", ".join(dict.fromkeys(names)) + "\n" + "=" * 78 + "\n\n" + text)
