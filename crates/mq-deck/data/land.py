"""Natural Earth 1:110m land (public domain) as land.bin for src/land.rs.

uv run --no-project python crates/mq-deck/data/land.py [ne_110m_land.geojson]

Each ring is a little-endian u16 point count followed by that many u16 x, y
pairs: Mercator, the world 2048 wide, latitudes clamped to 85 degrees, rounded
to whole units (the mock's path, design/loading-ideas/fetch.py world_land).
The closing point that repeats the first is dropped.
"""

from __future__ import annotations

import json
import math
import struct
import sys
import urllib.request
from pathlib import Path

URL = "https://raw.githubusercontent.com/nvkelso/natural-earth-vector/master/geojson/ne_110m_land.geojson"
OUT = Path(__file__).resolve().parent / "land.bin"


def merc(lon: float, lat: float) -> tuple[int, int]:
    r = math.radians(max(min(lat, 85), -85))
    x = (lon + 180) / 360 * 2048
    y = (1 - math.log(math.tan(r) + 1 / math.cos(r)) / math.pi) / 2 * 2048
    return int(f"{x:.0f}"), int(f"{y:.0f}")


def main() -> None:
    if len(sys.argv) > 1:
        geo = json.loads(Path(sys.argv[1]).read_text())
    else:
        with urllib.request.urlopen(URL, timeout=60) as r:
            geo = json.loads(r.read())
    out = bytearray()
    rings = 0
    for feature in geo["features"]:
        g = feature["geometry"]
        polys = g["coordinates"] if g["type"] == "MultiPolygon" else [g["coordinates"]]
        for poly in polys:
            for ring in poly:
                pts = [merc(*c[:2]) for c in ring]
                if len(pts) > 1 and pts[0] == pts[-1]:
                    pts.pop()
                out += struct.pack("<H", len(pts))
                for x, y in pts:
                    out += struct.pack("<HH", x, y)
                rings += 1
    OUT.write_bytes(bytes(out))
    print(f"{rings} rings, {len(out)} bytes")


if __name__ == "__main__":
    main()
