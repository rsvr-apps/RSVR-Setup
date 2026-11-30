"""Downscale the three apps' 1024 px logos to the 256 px card icons in
crates/rsvr-app/assets (RSOverlay's, RSPlayspace's and RSFaceTracking's
docs/brand/<name>-logo-1024.png, passed as three paths in that order):
   python tools/make-app-icons.py RSOverlay.png RSPlayspace.png RSFaceTracking.png"""
import sys
from PIL import Image

for src, name in zip(sys.argv[1:4], ['rsoverlay', 'rsplayspace', 'rsfacetracking']):
    Image.open(src).convert('RGBA').resize((256, 256), Image.LANCZOS).save(
        f'crates/rsvr-app/assets/{name}.png', optimize=True)
print('ok')
