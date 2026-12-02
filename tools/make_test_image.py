"""Generate a sparse GPT test image and matching bmap v2.0 for bmaptool-win.

usage: python tools/make_test_image.py OUT_DIR [SIZE_MIB]
Writes OUT_DIR/test-gpt.wic and OUT_DIR/test-gpt.wic.bmap.
"""
import hashlib
import os
import random
import struct
import sys
import uuid
import zlib

out_dir = sys.argv[1]
size = int(sys.argv[2] if len(sys.argv) > 2 else 256) * 1024 * 1024
BS = 4096
MiB = 1024 * 1024
rnd = random.Random(1)
img = bytearray(size)

parts = [  # (name, type guid, start MiB, end MiB)
    ("boot", "C12A7328-F81F-11D2-BA4B-00A0C93EC93B", 1, 65),
    ("rootfs", "0FC63DAF-8483-4772-8E79-3D69D8477DE4", 65, 230),
    ("data", "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7", 230, size // MiB - 1),
]

# protective MBR
img[446 + 4] = 0xEE
img[446 + 8:446 + 16] = struct.pack("<II", 1, min(size // 512 - 1, 0xFFFFFFFF))
img[510:512] = b"\x55\xAA"
# GPT entries at LBA 2
entries = bytearray(128 * 128)
for i, (name, t, s, e) in enumerate(parts):
    o = i * 128
    entries[o:o + 16] = uuid.UUID(t).bytes_le
    entries[o + 16:o + 32] = uuid.uuid4().bytes_le
    entries[o + 32:o + 48] = struct.pack("<QQ", s * MiB // 512, e * MiB // 512 - 1)
    entries[o + 56:o + 56 + len(name) * 2] = name.encode("utf-16-le")
img[1024:1024 + len(entries)] = entries
hdr = bytearray(92)
hdr[0:8] = b"EFI PART"
struct.pack_into("<IIIIQQQQ", hdr, 8, 0x10000, 92, 0, 0, 1, size // 512 - 1, 34, size // 512 - 34)
hdr[56:72] = uuid.uuid4().bytes_le
struct.pack_into("<QIII", hdr, 72, 2, 128, 128, zlib.crc32(entries))
struct.pack_into("<I", hdr, 16, zlib.crc32(hdr))
img[512:604] = hdr

# scattered "file" data: dense at partition starts, sparse later
for name, _, s, e in parts:
    pos = s * MiB
    end = e * MiB
    dens = {"boot": 0.6, "rootfs": 0.35, "data": 0.05}[name]
    while pos < end:
        run = rnd.randint(1, 256) * BS
        if rnd.random() < dens:
            img[pos:pos + run] = rnd.randbytes(min(run, end - pos))
        pos += run
        dens *= 0.995

blocks = size // BS
ranges = []
cur = None
for b in range(blocks):
    used = any(img[b * BS:(b + 1) * BS])
    if used and cur is None:
        cur = b
    if not used and cur is not None:
        ranges.append((cur, b - 1))
        cur = None
if cur is not None:
    ranges.append((cur, blocks - 1))
mapped = sum(b - a + 1 for a, b in ranges)
rows = "".join(
    f'    <Range chksum="{hashlib.sha256(img[a * BS:(b + 1) * BS]).hexdigest()}">'
    f'{a if a == b else f"{a}-{b}"}</Range>\n'
    for a, b in ranges
)
zeros = "0" * 64
xml = (
    '<?xml version="1.0" ?>\n<bmap version="2.0">\n'
    f"  <ImageSize>{size}</ImageSize>\n  <BlockSize>{BS}</BlockSize>\n"
    f"  <BlocksCount>{blocks}</BlocksCount>\n  <MappedBlocksCount>{mapped}</MappedBlocksCount>\n"
    f"  <ChecksumType>sha256</ChecksumType>\n  <BmapFileChecksum>{zeros}</BmapFileChecksum>\n"
    f"  <BlockMap>\n{rows}  </BlockMap>\n</bmap>\n"
)
xml = xml.replace(zeros, hashlib.sha256(xml.encode()).hexdigest())
os.makedirs(out_dir, exist_ok=True)
with open(os.path.join(out_dir, "test-gpt.wic"), "wb") as f:
    f.write(img)
with open(os.path.join(out_dir, "test-gpt.wic.bmap"), "w", newline="\n") as f:
    f.write(xml)
print(f"size={size} mapped={mapped * BS} ranges={len(ranges)}")
