# Картинки для Microsoft Store из assets/qenix.png.
from PIL import Image
import os
here = os.path.dirname(os.path.abspath(__file__))
logo = Image.open(here + '/../assets/qenix.png').convert('RGBA')
for name, w, h, part in [('StoreLogo', 100, 100, 1), ('Square44x44Logo', 88, 88, 1), ('Square71x71Logo', 142, 142, .72), ('Square150x150Logo', 300, 300, .62), ('Wide310x150Logo', 620, 300, .62), ('Square310x310Logo', 620, 620, .55)]:
    s = round(min(w, h) * part); i = Image.new('RGBA', (w, h), (0, 0, 0, 0)); i.paste(logo.resize((s, s), Image.LANCZOS), ((w - s) // 2, (h - s) // 2)); i.save(f'{here}/images/{name}.png', optimize=True)
