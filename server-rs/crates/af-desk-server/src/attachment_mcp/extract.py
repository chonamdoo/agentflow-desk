import os
import resource
import sys


def clamp_limit(res, cap):
    soft, hard = resource.getrlimit(res)
    ceilings = [cap] + [n for n in (soft, hard) if n != resource.RLIM_INFINITY]
    resource.setrlimit(res, (min(ceilings),) * 2)


clamp_limit(resource.RLIMIT_CPU, 3)
if sys.platform != "darwin":
    clamp_limit(resource.RLIMIT_AS, 384 << 20)

kind = sys.argv[1]
if kind == "pdf":
    for path in ("/usr/bin/pdftotext", "/opt/homebrew/bin/pdftotext", "/usr/local/bin/pdftotext"):
        if os.path.isfile(path) and os.access(path, os.X_OK):
            try:
                os.execv(path, [path, "-enc", "UTF-8", "-nopgbrk", "-", "-"])
            except OSError:
                continue
    sys.exit(20)

import io
import re
import stat
import struct
import zipfile
import zlib
from xml.parsers import expat

MAX_EXPANDED = 16 << 20
MAX_RATIO = 100
MAX_OUTPUT = int(sys.argv[2])


def limit(condition):
    if condition:
        sys.exit(21)


def check(condition):
    if not condition:
        sys.exit(22)


def inspect_archive(raw):
    end = raw.rfind(b"PK\x05\x06")
    check(end >= 0)
    disk, start, count, total, size, offset, comment = struct.unpack_from("<4H2IH", raw, end + 4)
    limit(total > 512 or size > 512 << 10)
    check(disk == start == 0 and count == total and offset + size == end)
    check(end + 22 + comment == len(raw) and raw[offset:offset + 4] == b"PK\x01\x02")
    check(raw[end - 20:end - 16] != b"PK\x06\x07")
    archive = zipfile.ZipFile(io.BytesIO(raw))
    check(len(archive.infolist()) == len(set(archive.namelist())) == total)
    for item in archive.infolist():
        name = item.orig_filename
        mode = stat.S_IFMT(item.external_attr >> 16)
        if (name != item.filename or "\\" in name or ":" in name
                or any(part in ("", ".", "..") for part in name.removesuffix("/").split("/"))
                or mode not in (0, stat.S_IFREG, stat.S_IFDIR)):
            sys.exit(23)
        if item.flag_bits & 1 or item.compress_type not in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED):
            sys.exit(20)
        limit(item.file_size > 100 * 1024 and item.file_size > item.compress_size * MAX_RATIO)
    return archive


def part(archive, raw, name):
    item = archive.getinfo(name)
    with archive.open(item):
        start = archive.fp.tell()
    data = raw[start:start + item.compress_size]
    check(len(data) == item.compress_size)
    if item.compress_type == zipfile.ZIP_DEFLATED:
        decoder = zlib.decompressobj(-15)
        data = decoder.decompress(data, item.file_size + 1)
        limit(len(data) > item.file_size or bool(decoder.unconsumed_tail))
        check(decoder.eof and not decoder.unused_data)
    else:
        limit(len(data) > item.file_size)
    check(len(data) == item.file_size and zlib.crc32(data) == item.CRC)
    return data


class Text:
    def __init__(self):
        self.body = io.BytesIO()
        self.strings = []
        self.nodes = 0

    def write(self, data):
        limit(self.body.tell() + len(data) > MAX_OUTPUT)
        self.body.write(data)

    def parse(self, data, root):
        stack = []
        value = io.BytesIO()
        shared = False

        def start(name, attrs):
            nonlocal shared
            name = name.rsplit("}", 1)[-1]
            self.nodes += 1
            limit(len(stack) >= 64 or self.nodes > 250000)
            check(stack or name == root)
            stack.append(name)
            if "Fallback" in stack:
                return
            if kind == "xlsx" and name in ("c", "si"):
                check(not any(parent in ("c", "si") for parent in stack[:-1]))
                value.seek(0)
                value.truncate()
                shared = attrs.get("t") == "s"
            elif name == "tab" and kind == "docx" and len(stack) >= 2 and stack[-2] == "r":
                self.write(b"\t")
            elif name == "br" and kind in ("docx", "pptx"):
                self.write(b"\n")

        def text(s):
            if "Fallback" in stack or (kind == "xlsx" and "rPh" in stack):
                return
            if stack[-1] == "t" or (root == "worksheet" and stack[-1] == "v"):
                if kind == "xlsx":
                    value.write(s.encode())
                else:
                    self.write(s.encode())

        def end(_):
            name = stack.pop()
            if "Fallback" in stack:
                return
            if root == "sst" and name == "si":
                self.strings.append(value.getvalue())
            elif root == "worksheet" and name == "c":
                cell = value.getvalue()
                if shared and cell:
                    check(cell.isdigit() and len(cell) <= 8)
                    cell = self.strings[int(cell)]
                self.write(cell)
                self.write(b"\t")
            elif (name == "row" and kind == "xlsx") or (name == "p" and kind in ("docx", "pptx")):
                self.write(b"\n")

        parser = expat.ParserCreate(namespace_separator="}")
        parser.StartDoctypeDeclHandler = lambda *_: sys.exit(22)
        parser.StartElementHandler = start
        parser.EndElementHandler = end
        parser.CharacterDataHandler = text
        parser.Parse(data, True)


def body_parts(archive):
    if kind == "docx":
        yield "word/document.xml", "document"
        return
    if kind == "xlsx":
        if "xl/sharedStrings.xml" in archive.namelist():
            yield "xl/sharedStrings.xml", "sst"
        pattern, root = r"xl/worksheets/sheet([0-9]{1,9})\.xml", "worksheet"
    else:
        pattern, root = r"ppt/slides/slide([0-9]{1,9})\.xml", "sld"
    pages = [(int(m[1]), name) for name in archive.namelist()
             if (m := re.fullmatch(pattern, name))]
    check(pages)
    for _, name in sorted(pages):
        yield name, root


def extract(raw):
    result = Text()
    with inspect_archive(raw) as archive:
        parts = list(body_parts(archive))
        limit(sum(archive.getinfo(name).file_size for name, _ in parts) > MAX_EXPANDED)
        for name, root in parts:
            result.parse(part(archive, raw, name), root)
            if root in ("worksheet", "sld"):
                result.write(b"\n")
    sys.stdout.buffer.write(result.body.getvalue().strip())


try:
    extract(sys.stdin.buffer.read((8 << 20) + 1))
except MemoryError:
    sys.exit(21)
except Exception:
    sys.exit(22)
