"""Two independent ZIP writers for a .cmod (one entry, song.json), plus a plain-JSON writer.

* write_python_zip : Python's zipfile, DEFLATE (what any reader sees from a normal tool).
* write_minimal_zip: hand-rolled, no zipfile: raw DEFLATE via zlib.compressobj(wbits=-15) or STORED,
                     local header + central directory + EOCD written byte by byte, flag_bits 0,
                     sizes in the local header (no data descriptor), like JSZip writes them.
  This is the shape a Rust writer (miniz_oxide / flate2 / hand-rolled) will produce, so the DAW's JSZip
  must read it for the compatibility claim to hold.

Standard library only; `python3 -I` safe (no local imports needed).
"""
import struct
import zipfile
import zlib


def write_python_zip(path, text, name='song.json', level=6):
    # fixed timestamp: the bytes of a regenerated fixture must not change from run to run
    info = zipfile.ZipInfo(name, date_time=(2026, 11, 14, 12, 0, 0))
    info.compress_type = zipfile.ZIP_DEFLATED
    info.create_system = 3   # Python writes 0 on Windows and 3 elsewhere: pin it so the header bytes do not depend on the OS
    with zipfile.ZipFile(path, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=level) as z:
        z.writestr(info, text.encode('utf-8'), compress_type=zipfile.ZIP_DEFLATED, compresslevel=level)


def minimal_zip_bytes(text, name='song.json', method=8, level=6, dos_time=(2026, 11, 14, 12, 0, 0), extra_entries=(),
                      data_descriptor=False, comment=b'', utf8_flag=True, leading_entries=(), bom=False,
                      encrypted=False, method_field=None, crc_xor=0, zip64=False, pad_to=0):
    """Return the bytes of a ZIP with `song.json` (optional extra (name, bytes) entries after it, `leading_entries` before it;
    a leading name ending in '/' is a directory entry: STORED, empty). `bom` prefixes the UTF-8 byte order mark to the text.

    Deliberately broken shapes for the negative fixtures: `encrypted` sets flag bit 0 (the data stays as it is; a reader must
    refuse on the flag), `method_field` writes another compression method number in both headers (the data is still what
    `method` made), `crc_xor` flips bits of the CRC-32 in both headers, `zip64` writes 0xFFFFFFFF sizes with a zip64 extra
    field (version needed 45) in both headers, `pad_to` appends spaces to the text until it is that many BYTES long
    (valid JSON whitespace: the song stays loadable, the entry just gets huge)."""
    body = text.encode('utf-8')
    if pad_to and len(body) < pad_to:
        body += b' ' * (pad_to - len(body))
    if bom:
        body = b'\xef\xbb\xbf' + body
    entries = list(leading_entries) + [(name, body)] + list(extra_entries)
    out = bytearray()
    central = bytearray()
    y, mo, d, h, mi, s = dos_time
    dos_date = ((y - 1980) << 9) | (mo << 5) | d
    dos_tm = (h << 11) | (mi << 5) | (s // 2)
    for ename, data in entries:
        crc = zlib.crc32(data) & 0xFFFFFFFF
        entry_method = 0 if ename.endswith('/') else method
        if entry_method == 8:
            c = zlib.compressobj(level, zlib.DEFLATED, -15)
            comp = c.compress(data) + c.flush()
        else:
            comp = data
        nb = ename.encode('utf-8')
        offset = len(out)
        flags = (0x0800 if utf8_flag else 0) | (0x0008 if data_descriptor else 0) | (0x0001 if encrypted else 0)
        hdr_method = entry_method if method_field is None else method_field
        crc_written = crc ^ (crc_xor & 0xFFFFFFFF)
        needed = 45 if zip64 else 20
        z64 = struct.pack('<HHQQ', 0x0001, 16, len(data), len(comp)) if zip64 else b''
        # local file header (a data-descriptor writer, like a streaming Rust zip writer, leaves crc/sizes 0 here)
        lcrc, lcs, lus = (0, 0, 0) if data_descriptor else (crc_written, len(comp), len(data))
        if zip64:
            lcs = lus = 0xFFFFFFFF
        out += struct.pack('<IHHHHHIIIHH', 0x04034B50, needed, flags, hdr_method, dos_tm, dos_date, lcrc, lcs, lus, len(nb), len(z64))
        out += nb
        out += z64
        out += comp
        if data_descriptor:
            out += struct.pack('<IIII', 0x08074B50, crc_written, len(comp), len(data))
        # central directory header
        ccs, cus = (0xFFFFFFFF, 0xFFFFFFFF) if zip64 else (len(comp), len(data))
        central += struct.pack('<IHHHHHHIIIHHHHHII', 0x02014B50, needed, needed, flags, hdr_method, dos_tm, dos_date, crc_written,
                               ccs, cus, len(nb), len(z64), 0, 0, 0, 0, offset)
        central += nb
        central += z64
    cd_offset = len(out)
    out += central
    out += struct.pack('<IHHHHIIH', 0x06054B50, 0, 0, len(entries), len(entries), len(central), cd_offset, len(comment))
    out += comment
    return bytes(out)


def write_minimal_zip(path, text, **kw):
    with open(path, 'wb') as f:
        f.write(minimal_zip_bytes(text, **kw))


def write_plain_json(path, text):
    with open(path, 'wb') as f:
        f.write(text.encode('utf-8'))
