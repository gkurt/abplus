"""Fonts for text in pictures: those of the system, or the ones that come with Matplotlib. Only pixels end up in the files."""

from functools import cache
from pathlib import Path

import matplotlib
from PIL import ImageFont

MACS = "/System/Library/Fonts/"
WHERE = {
    "sans": [(MACS + "Avenir Next.ttc", 7), (MACS + "HelveticaNeue.ttc", 0)],
    "medium": [(MACS + "Avenir Next.ttc", 5), (MACS + "HelveticaNeue.ttc", 10)],
    "bold": [(MACS + "Avenir Next.ttc", 0), (MACS + "HelveticaNeue.ttc", 1)],
    "serif": [(MACS + "Supplemental/Georgia.ttf", 0)],
    "italic": [(MACS + "Supplemental/Georgia Italic.ttf", 0)],
    "title": [(MACS + "Supplemental/Baskerville.ttc", 0), (MACS + "Supplemental/Georgia.ttf", 0)],
    "mono": [(MACS + "Menlo.ttc", 0)],
    "hand": [(MACS + "Noteworthy.ttc", 0), (MACS + "Supplemental/Bradley Hand Bold.ttf", 0)],
    "type": [(MACS + "Supplemental/Courier New.ttf", 0)],
}
OURS = {"serif": "DejaVuSerif", "italic": "DejaVuSerif-Italic", "title": "DejaVuSerif", "bold": "DejaVuSans-Bold", "medium": "DejaVuSans-Bold", "mono": "DejaVuSansMono", "type": "DejaVuSansMono"}


@cache
def font(kind, size):
    for path, index in WHERE[kind]:
        if Path(path).exists():
            return ImageFont.truetype(path, size, index=index)
    return ImageFont.truetype(str(Path(matplotlib.get_data_path()) / "fonts/ttf" / (OURS.get(kind, "DejaVuSans") + ".ttf")), size)
