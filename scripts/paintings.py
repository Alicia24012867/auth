"""From the paintings in art/ to the pictures of public/, each by day and by night.

- The door of the sign-in pages, taken apart so that it can open: all of it, its leaf alone, and what
  is beyond it in the shape of the opening (src/pages/mod.rs, public/style.css).
- The islands over the account and admin pages: the strip of the painting that they lie in.

Run it again when a painting changes; it needs avifenc:

    python3 scripts/paintings.py
"""

import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

art = Path(__file__).resolve().parent.parent / 'art'
public = art.parent / 'public'
size = (1672, 941)
fine = 4

# In pixels of the paintings: what both cuts are of. The stylesheet has the same box in percent.
box = (984, 126, 1258, 720)
# The leaf up to the light around it, with the tip of the star that is over that light.
leaf_arch = (1120.8, 262.3, 124)
leaf = [
    [(996.8, 262), (1244.8, 262), (1244.8, 707.8), (996.8, 707.8)],
    [(1238, 394.5), (1251.6, 397.8), (1238, 407)],
]
# The opening, from the hinges on: the light between them and the frame stays as it is painted. It
# is narrower between the feet of the pillars, and the head of the right one reaches into it.
opening_arch = (1121, 262.2, 133)
opening = [
    [(996.8, 262), (1256.6, 262), (1256.6, 676), (996.8, 676)],
    [(996.8, 676), (1252, 676), (1252, 716.4), (996.8, 716.4)],
]
outside = [
    [(980, 120), (996.8, 120), (996.8, 720), (980, 720)],
    [(1262, 246), (1256.5, 246.7), (1250, 253.3), (1250, 262.7), (1255.5, 277), (1262, 277)],
]
# What is to be seen beyond it: the leaf stands before the left of this when it is open.
view = (256, 0, 964, 1536)
strip = (0, 150, 1672, 790)
# The light that lingers along the edge of the opening, and how strong it is there.
light = {'day': ((255, 248, 232), 0.85), 'night': ((255, 222, 158), 0.6)}


def drawn(arch, shapes, without=()):
    picture = Image.new('L', (size[0] * fine, size[1] * fine))
    draw = ImageDraw.Draw(picture)
    x, y, r = arch
    draw.pieslice([v * fine for v in (x - r, y - r, x + r, y + r)], 180, 360, fill=255)
    for points in shapes:
        draw.polygon([(a * fine, b * fine) for a, b in points], fill=255)
    for points in without:
        draw.polygon([(a * fine, b * fine) for a, b in points], fill=0)
    return picture


def cut(picture, scale=1, blur=0):
    """The box of a picture as large as the paintings, or finer, from 0 to 1."""
    picture = picture.resize((size[0] * scale, size[1] * scale), Image.LANCZOS)
    picture = picture.filter(ImageFilter.GaussianBlur(blur * scale))
    return np.asarray(picture.crop([v * scale for v in box]), float) / 255


def save(name, picture):
    picture.save(public / f'{name}.webp', quality=86, method=6)
    with TemporaryDirectory() as folder:
        picture.save(f'{folder}/{name}.png')
        command = ['avifenc', '-q', '66', '--qalpha', '88', '-s', '3', f'{folder}/{name}.png']
        subprocess.run([*command, public / f'{name}.avif'], check=True, capture_output=True)


def with_alpha(colours, alpha):
    pixels = np.dstack([colours, np.clip(alpha, 0, 1) * 255])
    return Image.fromarray(np.round(np.clip(pixels, 0, 255)).astype('uint8'), 'RGBA')


doors = {time: Image.open(art / f'door-{time}.webp').convert('RGB') for time in light}

# What is beyond is twice as fine as the door, as its painting is.
hole = drawn(opening_arch, opening, without=outside)
through = cut(hole, 2)
edge = np.clip(2 - 2 * cut(hole, 2, blur=5.5), 0, 1)[..., None] ** 1.5

for time, (colour, strength) in light.items():
    save(f'door-{time}', doors[time])
    save(f'leaf-{time}', with_alpha(doors[time].crop(box), cut(drawn(leaf_arch, leaf))))
    islands = Image.open(art / f'beyond-{time}.webp').convert('RGB').crop(view)
    islands = islands.resize(through.shape[::-1], Image.LANCZOS)
    lit = np.asarray(islands, float) * (1 - edge * strength) + np.array(colour) * edge * strength
    save(f'beyond-{time}', with_alpha(lit, through))

# The pages show no more than this of the sky above the islands and the clouds below them.
for time in light:
    save(f'islands-{time}', Image.open(art / f'islands-{time}.webp').convert('RGB').crop(strip))

for file in sorted(public.glob('*-*.[aw]*')):
    print(f'{file.name:20} {file.stat().st_size:>8}', *Image.open(file).size)
