from PIL import Image, ImageDraw, ImageFont
import numpy as np
def font(n): return ImageFont.load_default(n)
def framed(im, px, title, kinds, bar=100, note="", legend=True, says=0):
    """The picture, a title above it, a scale bar and the legend under it."""
    a = Image.fromarray(im).resize((im.shape[1]*px, im.shape[0]*px), Image.NEAREST); W, H = a.size
    u = max(1.0, W/1000); fs = int(15*u); rows = 3; lh = int(24*u); top = int(30*u); foot = int(34*u)+(rows*lh if legend else 0)+int(8*u)
    o = Image.new("RGB", (W, H+top+foot), (255, 255, 255)); o.paste(a, (0, top)); d = ImageDraw.Draw(o)
    d.text((int(8*u), int(6*u)), title, fill=(20, 20, 20), font=font(int(17*u)))
    y = top+H+int(8*u); d.rectangle([int(8*u), y+int(4*u), int(8*u)+bar*px, y+int(11*u)], fill=(20, 20, 20))
    d.text((int(16*u)+bar*px, y-int(1*u)), f"{says or bar} blocks    {note}", fill=(20, 20, 20), font=font(fs))
    if legend:
        y += int(26*u); cw = W//4; ks = sorted(kinds, key=lambda k: k.ore is None)
        for i, k in enumerate(ks):
            x = int(8*u)+(i % 4)*cw; yy = y+(i//4)*lh
            d.rectangle([x, yy, x+int(34*u), yy+int(17*u)], fill=k.rgb, outline=(90, 90, 90))
            if k.ore: d.ellipse([x+int(10*u), yy+int(3*u), x+int(24*u), yy+int(14*u)], fill=k.ore_rgb)
            d.text((x+int(41*u), yy-int(1*u)), f"{k.name}: {k.ore or 'no ore'}", fill=(20, 20, 20), font=font(int(14*u)))
    return o
