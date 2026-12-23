"""Turns the frames drawn by the `demo` test into images/demo.webp. Run it from the app folder; needs Pillow."""
from PIL import Image, ImageChops, ImageDraw, ImageFilter
D = 'target/demo/'
W, H, BAR_TOP = 1000, 410, 268

bg = Image.new('RGB', (W, H), (17, 19, 34))
glow = Image.new('RGB', (W, H), (17, 19, 34))
g = ImageDraw.Draw(glow)
g.ellipse((-200, -260, 480, 300), fill=(52, 40, 110))
g.ellipse((560, 120, 1240, 640), fill=(18, 74, 104))
bg = Image.blend(bg, glow.filter(ImageFilter.GaussianBlur(130)), 0.9)

rows = [l.split() for l in open(D + 'index.txt')]
steps = {}
for t, name, w, h, x, y in rows:
    steps.setdefault(name[-8:-4], []).append((int(t), name, int(w), int(h), int(x), int(y)))
frames, times = [], []
for parts in steps.values():
    f = bg.copy()
    bar = next(p for p in parts if p[1].startswith('bar'))
    for t, name, w, h, x, y in parts:
        px = Image.frombytes('RGBA', (w, h), open(D + name, 'rb').read(), 'raw', 'BGRA')
        # The app draws premultiplied pixels: add them over the dimmed backdrop.
        at = ((W - w) // 2, BAR_TOP) if name.startswith('bar') else ((W - bar[2]) // 2 + x - bar[4], BAR_TOP - h - 12)
        solid = Image.merge('RGBA', (*px.convert('RGB').split(), Image.new('L', (w, h), 255)))
        base = f.crop((*at, at[0] + w, at[1] + h))
        keep = px.getchannel('A').point(lambda a: 255 - a)
        dim = Image.composite(base, Image.new('RGB', (w, h)), keep)
        f.paste(ImageChops.add(dim, solid.convert('RGB')), at)
    if frames and f.tobytes() == frames[-1].tobytes():
        continue
    frames.append(f)
    times.append(bar[0])
end = max(int(r[0]) for r in rows) + 600
wait = [max(20, round((b - a) / 10) * 10) for a, b in zip(times, times[1:] + [end])]
frames[0].save('../images/demo.webp', save_all=True, append_images=frames[1:], duration=wait, loop=0, quality=90, method=4)
print(len(frames), 'frames')
