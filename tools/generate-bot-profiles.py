import argparse
import json
from pathlib import Path
from xml.etree import ElementTree


ROOT = Path(__file__).resolve().parents[1]
TOKENS = ROOT / "design/tokens"
OUTPUT = ROOT / "design/ui/agentflow/assets/profiles"


def load_json(name):
    return json.loads((TOKENS / name).read_text(encoding="utf-8"))


def agent_palette(colors, preview, theme):
    mobile_web_colors = set(preview["mobilePreviewWebColors"])
    palette = {}
    for token in colors["tokens"]:
        token_id = token["id"]
        if not token_id.startswith("agent_"):
            continue
        platform_colors = {
            token[theme]["web" if platform in ("android", "ios") and token_id in mobile_web_colors else platform]
            for platform in ("web", "gpui", "android", "ios")
        }
        if len(platform_colors) != 1:
            raise ValueError(f"Different platform colors for {token_id} in {theme}")
        palette[token_id] = platform_colors.pop()
    for key, value in preview[theme].items():
        if key.startswith("agent_"):
            if key in palette:
                raise ValueError(f"Duplicate agent color {key} in {theme}")
            palette[key] = value
    return palette


def profiles(data, colors, preview):
    definitions = data["defs"]
    if len(data["shapes"]) != 16 or len(set(data["names"])) != 16:
        raise ValueError("Expected sixteen distinct profiles")
    palettes = {
        "light": agent_palette(colors, preview, "light"),
        "dark": agent_palette(colors, preview, "dark"),
    }
    for index, shape in enumerate(data["shapes"]):
        for theme, suffix in (("light", ""), ("dark", "-dark")):
            color = palettes[theme].get(f"agent_{index + 1}")
            if not color:
                raise ValueError(f"Missing color for preset {index} in {theme}")
            head, body = shape.split(">", 1)
            svg = f"{head}>\n {definitions}{body}\n".replace("currentColor", color)
            svg = svg.replace(") transparent", ")")
            ElementTree.fromstring(svg)
            yield OUTPUT / f"preset-{index}{suffix}.svg", svg
    yield OUTPUT / "names.json", json.dumps(data["names"], ensure_ascii=False, indent=2) + "\n"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    expected = dict(profiles(
        load_json("bot-profiles.json"),
        load_json("colors.json"),
        load_json("preview.json"),
    ))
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
