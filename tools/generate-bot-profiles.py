import argparse
import json
from pathlib import Path
from xml.etree import ElementTree


ROOT = Path(__file__).resolve().parents[1]
DESIGN = ROOT / "design/ui/agentflow"
OUTPUT = DESIGN / "assets/profiles"


def profiles(source):
    decoder = json.JSONDecoder()
    data = decoder.raw_decode(source.split("const afBotProfiles=", 1)[1].lstrip())[0]
    palettes = decoder.raw_decode(source.split("window.afDesignTokens =", 1)[1].lstrip())[0]
    paint = source.split("afBotProfiles.paint=`", 1)[1].split("`", 1)[0]
    definitions = paint[paint.index("<defs>") : paint.index("</defs>") + len("</defs>")]
    if len(data["shapes"]) != 16 or len(set(data["names"])) != 16:
        raise ValueError("Expected sixteen distinct profiles")
    for index, shape in enumerate(data["shapes"]):
        for theme, suffix in (("light", ""), ("dark", "-dark")):
            colors = {platform[theme][f"agent_{index + 1}"] for platform in palettes.values()}
            if len(colors) != 1:
                raise ValueError(f"Different platform colors for preset {index} in {theme}")
            head, body = shape.split(">", 1)
            svg = f"{head}>\n {definitions}{body}\n".replace("currentColor", colors.pop())
            svg = svg.replace(") transparent", ")")
            ElementTree.fromstring(svg)
            yield OUTPUT / f"preset-{index}{suffix}.svg", svg
    yield OUTPUT / "names.json", json.dumps(data["names"], ensure_ascii=False, indent=2) + "\n"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    expected = dict(profiles((DESIGN / "index.html").read_text(encoding="utf-8")))
    if args.check:
        stale = [str(file) for file, text in expected.items()
                 if not file.is_file() or file.read_text(encoding="utf-8") != text]
        stale.extend(str(file) for file in OUTPUT.glob("preset-*.svg") if file not in expected)
        if stale:
            raise SystemExit("Outdated bot profiles: " + ", ".join(stale))
    else:
        OUTPUT.mkdir(parents=True, exist_ok=True)
        for file, text in expected.items():
            file.write_text(text, encoding="utf-8")
    print(f"Verified {len(expected) - 1} SVGs and the name index")


if __name__ == "__main__":
    main()
