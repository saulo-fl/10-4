import gzip, io, tarfile, pathlib, sys

src = pathlib.Path(r"C:\Users\USER\.claude\projects\C--Users-USER\18601b68-4a14-4960-8491-46bbb807be92\tool-results\webfetch-1779852708779-9qoz6s.bin")
outdir = pathlib.Path(r"C:\Users\USER\Documents\Claude\Projects\Quiron\listen\design\quiron-bar")
outdir.mkdir(parents=True, exist_ok=True)

raw = src.read_bytes()
print(f"raw bytes: {len(raw)}  first8={raw[:8]!r}")

try:
    dec = gzip.decompress(raw)
    print(f"gunzip OK -> {len(dec)} bytes")
except Exception as e:
    print(f"gunzip failed: {e}; treating as raw")
    dec = raw

bio = io.BytesIO(dec)
if tarfile.is_tarfile(bio):
    bio.seek(0)
    with tarfile.open(fileobj=bio) as tf:
        names = tf.getnames()
        print("=== TAR members ===")
        for n in names:
            print(" ", n)
        tf.extractall(outdir)
    print(f"\nextraido en: {outdir}")
else:
    # un solo archivo; adivinar extension
    head = dec[:200].lstrip()
    ext = ".html" if head[:1:].startswith(b"<") else ".txt"
    target = outdir / ("Quiron-Bar-Variantes" + ext)
    target.write_bytes(dec)
    print(f"no es tar; escrito archivo unico: {target}")

print("\n=== Contenido de", outdir, "===")
for p in sorted(outdir.rglob("*")):
    if p.is_file():
        print(f"  {p.relative_to(outdir)}  ({p.stat().st_size} bytes)")
