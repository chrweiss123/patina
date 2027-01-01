#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Writes the Hugeicons Free icons Patina uses as SVG files to assets/icons/hugeicons/.

Usage: python3 -I ci/hugeicons_svg.py <dist/esm folder of @hugeicons/core-free-icons>

The package keeps each icon as a list of SVG elements in a JavaScript module
(`SlidersVerticalIcon.js`). Only the icons named in ICONS and GLYPHS are written; the app
reads the SVG files (src/ui/icon.rs, src/icons.rs), so this script is needed only to add or
change an icon.
"""

import re
import sys
from pathlib import Path

# Patina's icon name -> the Hugeicons component.
ICONS = {
    "Sliders": "SlidersVerticalIcon",
    "Palette": "PaintBoardIcon",
    "Terminal": "CommandLineIcon",
    "Keyboard": "KeyboardIcon",
    "Server": "ServerStack01Icon",
    "Links": "Link01Icon",
    "Grid": "DashboardSquare01Icon",
    "Sparkles": "SparklesIcon",
    "Shield": "Shield01Icon",
    "Share": "Share08Icon",
    "Plug": "Plug01Icon",
    "Gear": "Settings02Icon",
    "Search": "Search01Icon",
    "Close": "Cancel01Icon",
    "Check": "Tick02Icon",
    "Lock": "SquareLock02Icon",
    "Unlock": "SquareUnlock02Icon",
    "Eye": "ViewIcon",
    "EyeOff": "ViewOffSlashIcon",
    "More": "MoreHorizontalIcon",
    "Plus": "PlusSignIcon",
    "Trash": "Delete02Icon",
    "Copy": "Copy01Icon",
    "Info": "InformationCircleIcon",
    "Warning": "Alert02Icon",
    "Error": "AlertCircleIcon",
    "ChevronLeft": "ArrowLeft01Icon",
    "ChevronRight": "ArrowRight01Icon",
    "ChevronDown": "ArrowDown01Icon",
    "ChevronUp": "ArrowUp01Icon",
    "Key": "Key01Icon",
    "Clock": "Clock01Icon",
    "History": "HistoryIcon",
    "Stop": "OctagonXIcon",
    "Folder": "Folder01Icon",
    "Download": "Download04Icon",
    "Refresh": "RefreshIcon",
    "Pencil": "PencilEdit02Icon",
    "Link": "LinkSquare02Icon",
    "UsbKey": "UsbMemory01Icon",
}

# The glyphs of src/icons.rs (header, window buttons, tabs, menus, performance meter) that
# the list above does not already give.
GLYPHS = {
    "Broadcast": "AirdropIcon",
    "Minimize": "MinusSignIcon",
    "Maximize": "SquareIcon",
    "Restore": "SquaresExcludeIcon",
    "Paste": "ClipboardPasteIcon",
    "SelectAll": "SquareDashedIcon",
    "SplitBeside": "LayoutTwoColumnIcon",
    "SplitBelow": "LayoutTwoRowIcon",
    "List": "LeftToRightListBulletIcon",
    "Snippet": "SourceCodeIcon",
    "Pin": "Pin02Icon",
    "Bell": "Notification01Icon",
    "Cpu": "CpuIcon",
    "Memory": "RamMemoryIcon",
    "Gauge": "DashboardSpeed02Icon",
    "ArrowDown": "ArrowDown02Icon",
    "ArrowUp": "ArrowUp02Icon",
    "Disk": "HardDriveIcon",
    "Thermometer": "TemperatureIcon",
    "Fan": "Fan01Icon",
    "Gpu": "GpuIcon",
    "Battery": "BatteryMedium01Icon",
    "Bolt": "FlashIcon",
    "Hourglass": "HourglassIcon",
    "Swap": "ArrowDataTransferVerticalIcon",
    "Rule": "WorkflowSquare01Icon",
    "Tunnel": "ArrowDataTransferHorizontalIcon",
}

# JavaScript attribute -> SVG attribute; everything else (key, stroke, fill) is dropped.
ATTRS = {
    "d": "d",
    "cx": "cx",
    "cy": "cy",
    "r": "r",
    "strokeLinecap": "stroke-linecap",
    "strokeLinejoin": "stroke-linejoin",
}
KINDS = {"path", "circle"}


def file_name(component: str) -> str:
    """`SlidersVerticalIcon` -> `sliders-vertical.svg`."""
    base = component.removesuffix("Icon")
    return re.sub(r"(?<!^)(?=[A-Z])", "-", base).lower() + ".svg"


def svg(source: str, component: str) -> str:
    elements = re.findall(r'\["(\w+)", \{([^}]*)\}\]', source)
    if not elements:
        raise SystemExit(f"{component}: no elements")
    lines = []
    for kind, attrs in elements:
        if kind not in KINDS:
            raise SystemExit(f"{component}: element {kind} is not drawn by Patina")
        pairs = dict(re.findall(r'(\w+): "([^"]*)"', attrs))
        if pairs.get("strokeWidth", "1.5") != "1.5" or pairs.get("fill", "none") != "none":
            raise SystemExit(f"{component}: only strokes of width 1.5 are drawn")
        out = " ".join(f'{ATTRS[k]}="{v}"' for k, v in pairs.items() if k in ATTRS)
        lines.append(f"  <{kind} {out}/>")
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" '
        'fill="none" stroke="currentColor" stroke-width="1.5">\n'
        + "\n".join(lines)
        + "\n</svg>\n"
    )


def main() -> None:
    if len(sys.argv) != 2:
        raise SystemExit(__doc__)
    src = Path(sys.argv[1])
    out = Path(__file__).resolve().parent.parent / "assets" / "icons" / "hugeicons"
    out.mkdir(parents=True, exist_ok=True)
    for name, component in [*ICONS.items(), *GLYPHS.items()]:
        text = svg((src / f"{component}.js").read_text(encoding="utf-8"), component)
        (out / file_name(component)).write_text(text, encoding="utf-8")
        print(f"{name:12} {file_name(component)}")


if __name__ == "__main__":
    main()
