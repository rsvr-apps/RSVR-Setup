"""Render the RSVR Setup logo (docs/brand/rsvr-setup-logo.svg) with Pillow, 4x supersampled:
   python tools/render-logo.py docs/brand/rsvr-setup-logo-1024.png crates/rsvr-app/assets/icon.png
Keep it in step with the SVG (rounded rects and one arrow stroke only).
Derived from the rsvr-apps org avatar (RSOverlay's tools/render-org-logo.py)."""
import sys
from PIL import Image, ImageDraw

S = 4
N = 1024 * S
BG, EDGE, ROSE = (0x0B, 0x0B, 0x0D), (0x2A, 0x2A, 0x2F), (0xE8, 0x8F, 0xA2)


def mix(a, alpha):
    return tuple(round(BG[i] * (1 - alpha) + a[i] * alpha) for i in range(3))


img = Image.new('RGBA', (N, N), (0, 0, 0, 0))
d = ImageDraw.Draw(img)
d.rounded_rectangle((8 * S, 8 * S, 1016 * S, 1016 * S), 232 * S, fill=BG)
d.rounded_rectangle((8 * S, 8 * S, 1016 * S, 1016 * S), 232 * S, outline=EDGE, width=3 * S)
# x, y, stroke opacity: three windows, cascading down and right
for x, y, a in [(272, 130, 0.22), (362, 216, 0.5), (452, 302, 1.0)]:
    w, h, r, sw = 300, 230, 48, 34
    box = ((x - sw / 2) * S, (y - sw / 2) * S, (x + w + sw / 2) * S, (y + h + sw / 2) * S)
    d.rounded_rectangle(box, (r + sw / 2) * S, fill=mix(ROSE, a))
    inner = ((x + sw / 2) * S, (y + sw / 2) * S, (x + w - sw / 2) * S, (y + h - sw / 2) * S)
    d.rounded_rectangle(inner, (r - sw / 2) * S, fill=BG)


def stroke(points, width=40):
    pts = [(x * S, y * S) for x, y in points]
    d.line(pts, fill=ROSE, width=width * S, joint='curve')
    for x, y in (pts[0], pts[-1]):
        r = width * S / 2
        d.ellipse((x - r, y - r, x + r, y + r), fill=ROSE)


stroke([(512, 600), (512, 790)])
stroke([(430, 710), (512, 792), (594, 710)])
stroke([(362, 880), (662, 880)])
img = img.resize((1024, 1024), Image.LANCZOS)
img.save(sys.argv[1], optimize=True)
if len(sys.argv) > 2:
    img.resize((256, 256), Image.LANCZOS).save(sys.argv[2], optimize=True)
print('ok')
