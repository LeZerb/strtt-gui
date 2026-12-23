#!/usr/bin/env python3
"""Renders all icon files from icons/strtt-icon.svg.

Only needed after changing the SVG, the results are in git. Needs rsvg-convert (Debian/Ubuntu: librsvg2-bin).
"""
import struct
import subprocess
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SVG = "{http://www.w3.org/2000/svg}"
ET.register_namespace("", SVG[1:-1])
ICO_SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]
DENSITIES = {"mdpi": 1, "hdpi": 1.5, "xhdpi": 2, "xxhdpi": 3, "xxxhdpi": 4}


def render(variant, size, layer=None, round_crop=False):
    """PNG data of one variant (group id) of the icon, or of only one layer (sub-group) of it."""
    if size == 16:
        variant += "-16"  # simplified drawing for exactly this size
    root = ET.parse(ROOT / "icons" / "strtt-icon.svg").getroot()
    for group in root.findall(f"{SVG}g"):
        if group.get("id") != variant:
            root.remove(group)
            continue
        group.attrib.pop("display", None)
        for sub in list(group):
            if layer and sub.get("id") != layer:
                group.remove(sub)
        if round_crop:
            # Launchers show the inner 72 of the 108 dp
            edge = 256 * 18 / 108
            root.set("viewBox", f"{edge} {edge} {256 - 2 * edge} {256 - 2 * edge}")
            clip = ET.SubElement(root, f"{SVG}clipPath", id="round")
            ET.SubElement(clip, f"{SVG}circle", cx="128", cy="128", r=str(128 - edge))
            group.set("clip-path", "url(#round)")
    return subprocess.run(["rsvg-convert", "-w", str(size), "-h", str(size)], input=ET.tostring(root),
                          stdout=subprocess.PIPE, check=True).stdout


def ico(variant):
    """Windows icon with one PNG per size."""
    images = [render(variant, size) for size in ICO_SIZES]
    offset = 6 + 16 * len(images)
    head = struct.pack("<HHH", 0, 1, len(images))
    for size, png in zip(ICO_SIZES, images):
        head += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(png), offset)
        offset += len(png)
    return head + b"".join(images)


def write(path, data):
    path = ROOT / path
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)
    print(path.relative_to(ROOT))


write("src-tauri/icons/icon.ico", ico("app"))
write("src-tauri/icons/icon.png", render("app", 256))
write("src-tauri/icons/32x32.png", render("app", 32))
write("src-tauri/icons/128x128.png", render("app", 128))
write("tools/stlink-forward/icons/icon.ico", ico("forwarder"))
write("tools/stlink-forward/icons/icon.png", render("forwarder", 256))
for density, scale in DENSITIES.items():
    res = f"packaging/android/res/mipmap-{density}"
    write(f"{res}/ic_launcher.png", render("app", int(48 * scale)))
    write(f"{res}/ic_launcher_round.png", render("android", int(48 * scale), round_crop=True))
    for layer in ("background", "foreground"):
        write(f"{res}/ic_launcher_{layer}.png", render("android", int(108 * scale), f"android-{layer}"))
