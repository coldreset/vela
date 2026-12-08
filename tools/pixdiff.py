from PIL import Image, ImageChops

for p in ("home", "install", "plan", "boot"):
    a = Image.open(f"target/phone/{p}-zh.png").convert("RGBA")
    b = Image.open(f"target/preview/{p}-zh.png").convert("RGBA")
    d = ImageChops.difference(a, b)
    hist = d.convert("L").histogram()
    diff = sum(hist[1:])
    total = a.size[0] * a.size[1]
    maxdelta = max(i for i, v in enumerate(hist) if v)
    print(f"{p}: pixels={total} differing={diff} ({100*diff/total:.4f}%) bbox={d.getbbox()} maxdelta={maxdelta}")
