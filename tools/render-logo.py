"""The RSVR Setup logo: a solid arrow dropping into the playspace ring, in
the style of the rsvr-apps org logo and the apps' icons (SteamVR's own icon
style; our own drawing). Writes every logo file from one set of
measurements:

    python tools/render-logo.py

- docs/brand/rsvr-setup-logo.svg
- docs/brand/rsvr-setup-logo-1024.png
- crates/rsvr-app/assets/icon.png       (256 px window icon)
- crates/rsvr-app/icons/brand.svg       white mark, no tile (title bar; tinted at runtime)

Drawing order: the ring's back half (dimmed), a dark gap around the arrow,
the arrow, then the ring's front half over it.
"""
import os
from PIL import Image, ImageDraw

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PINK, BG, EDGE = "#E88FA2", "#0B0B0D", "#2A2A2F"
DIM = 0.47

# Everything in 0..1 of the tile.
RING = (0.5, 0.68, 0.36, 0.12, 0.034)        # centre x, centre y, radius x, radius y, thickness
ARROW = (0.5, 0.18, 0.70, 0.16, 0.36, 0.20)  # centre x, top, tip, shaft width, head width, head height
GAP = 0.03                                  # dark gap around the arrow


def arrow_shapes(cx, top, tip, sw, hw, hh, g=0.0):
    """(shaft rounded rect x0, y0, x1, y1, r), head triangle points. `g` grows it into its gap."""
    shaft = (cx - sw / 2 - g, top - g, cx + sw / 2 + g, tip - hh + 0.01, sw * 0.25 + g)
    head = [(cx - hw / 2 - g * 1.8, tip - hh - g * 0.6), (cx + hw / 2 + g * 1.8, tip - hh - g * 0.6), (cx, tip + g * 1.9)]
    return shaft, head


def rgba(h, a=1.0):
    h = h.lstrip("#")
    return tuple(int(h[i:i + 2], 16) for i in (0, 2, 4)) + (round(255 * a),)


def png(size):
    S = 8
    n = size * S
    X = lambda v: v * n
    im = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    d.rounded_rectangle((X(8 / 1024), X(8 / 1024), X(1016 / 1024), X(1016 / 1024)), radius=X(232 / 1024), fill=rgba(BG), outline=rgba(EDGE), width=max(1, int(X(3 / 1024))))
    cx, cy, rx, ry, t = RING
    ring = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    r = ImageDraw.Draw(ring)
    r.ellipse((X(cx - rx), X(cy - ry), X(cx + rx), X(cy + ry)), fill=rgba(PINK))
    r.ellipse((X(cx - rx + t), X(cy - ry + t), X(cx + rx - t), X(cy + ry - t)), fill=(0, 0, 0, 0))
    back = ring.copy()
    back.putalpha(back.split()[3].point(lambda v: int(v * DIM)))
    im.alpha_composite(back)
    d = ImageDraw.Draw(im)
    for g, col in ((GAP, rgba(BG)), (0.0, rgba(PINK))):
        shaft, head = arrow_shapes(*ARROW, g=g)
        d.rounded_rectangle([X(v) for v in shaft[:4]], radius=X(shaft[4]), fill=col)
        d.polygon([(X(x), X(y)) for x, y in head], fill=col)
    top = int(X(cy))
    im.alpha_composite(ring.crop((0, top, n, n)), (0, top))
    return im.resize((size, size), Image.LANCZOS)


def svg(tile=True, color=PINK):
    """The tile logo, or (tile=False) the bare mark in `color`: there the
    arrow's gap is cut out of the ring with a mask instead of painted."""
    k = 1024
    f = lambda v: f"{v * k:.1f}"
    cx, cy, rx, ry, t = RING
    ring = (f'M{f(cx - rx)} {f(cy)}a{f(rx)} {f(ry)} 0 1 0 {f(2 * rx)} 0a{f(rx)} {f(ry)} 0 1 0 {f(-2 * rx)} 0Z'
            f'M{f(cx - rx + t)} {f(cy)}a{f(rx - t)} {f(ry - t)} 0 1 0 {f(2 * (rx - t))} 0a{f(rx - t)} {f(ry - t)} 0 1 0 {f(-2 * (rx - t))} 0Z')

    def arrow(g, fill):
        shaft, head = arrow_shapes(*ARROW, g=g)
        x0, y0, x1, y1, rad = shaft
        pts = " ".join(f"{f(x)},{f(y)}" for x, y in head)
        return [f'<rect x="{f(x0)}" y="{f(y0)}" width="{f(x1 - x0)}" height="{f(y1 - y0)}" rx="{f(rad)}" fill="{fill}"/>',
                f'<polygon points="{pts}" fill="{fill}"/>']

    if tile:
        out = [
            f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {k} {k}" width="{k}" height="{k}">',
            f'<defs><clipPath id="front"><rect x="0" y="{f(cy)}" width="{k}" height="{f(1 - cy)}"/></clipPath></defs>',
            f'<rect x="8" y="8" width="1008" height="1008" rx="232" fill="{BG}" stroke="{EDGE}" stroke-width="3"/>',
            f'<path d="{ring}" fill="{color}" fill-opacity="{DIM}" fill-rule="evenodd"/>',
            *arrow(GAP, BG), *arrow(0.0, color),
            f'<path d="{ring}" fill="{color}" fill-rule="evenodd" clip-path="url(#front)"/>',
            "</svg>",
        ]
    else:
        # Square crop around the mark. Masks and clips in user space with
        # full-size rects, so the crop doesn't clip them.
        lo, size = 0.12, 0.76
        out = [
            f'<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="{f(lo)} {f(lo - 0.04)} {f(size)} {f(size)}">',
            "<defs>",
            f'<clipPath id="front" clipPathUnits="userSpaceOnUse"><rect x="0" y="{f(cy)}" width="{k}" height="{f(1 - cy)}"/></clipPath>',
            f'<mask id="gap" maskUnits="userSpaceOnUse" x="0" y="0" width="{k}" height="{k}"><rect x="0" y="0" width="{k}" height="{k}" fill="#fff"/>',
            *arrow(GAP, "#000"),
            "</mask>",
            "</defs>",
            f'<path d="{ring}" fill="{color}" fill-opacity="{DIM}" fill-rule="evenodd" mask="url(#gap)"/>',
            *arrow(0.0, color),
            f'<path d="{ring}" fill="{color}" fill-rule="evenodd" clip-path="url(#front)"/>',
            "</svg>",
        ]
    return "\n".join(out) + "\n"


if __name__ == "__main__":
    brand = os.path.join(ROOT, "docs", "brand")
    with open(os.path.join(brand, "rsvr-setup-logo.svg"), "w", encoding="utf-8", newline="\n") as fh:
        fh.write(svg())
    png(1024).save(os.path.join(brand, "rsvr-setup-logo-1024.png"), optimize=True)
    png(256).save(os.path.join(ROOT, "crates", "rsvr-app", "assets", "icon.png"), optimize=True)
    with open(os.path.join(ROOT, "crates", "rsvr-app", "icons", "brand.svg"), "w", encoding="utf-8", newline="\n") as fh:
        fh.write(svg(tile=False, color="#FFFFFF"))
    print("ok")
