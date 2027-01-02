#!/usr/bin/env python3
"""Makes test-1.apk and test-2.apk from TestShow.java.

Needs Java, ../build/miwayomi-all.jar and r8.jar
(https://dl.google.com/dl/android/maven2/com/android/tools/r8/8.5.35/r8-8.5.35.jar):

    python3 build.py path/to/r8.jar
"""

import pathlib
import struct
import subprocess
import sys
import tempfile
import zipfile

HERE = pathlib.Path(__file__).parent
ENGINE = HERE.parent / "build/miwayomi-all.jar"
ANDROID = "http://schemas.android.com/apk/res/android"
# Android's own numbers for the names that the manifest uses.
NUMBERS = {"name": 0x01010003, "value": 0x01010024, "versionCode": 0x0101021B,
           "versionName": 0x0101021C}


def manifest(version):
    """The manifest in Android's packed form."""
    nothing = 0xFFFFFFFF
    texts = list(NUMBERS)

    def text(value):
        if value not in texts:
            texts.append(value)
        return texts.index(value)

    def chunk(kind, body):
        return struct.pack("<HHIII", kind, 16, 16 + len(body), 1, nothing) + body

    def start(tag, *values):
        body = struct.pack("<IIHHHHHH", nothing, text(tag), 20, 20, len(values), 0, 0, 0)
        for space, name, value in values:
            number = isinstance(value, int)
            data = value if number else text(value)
            body += struct.pack("<IIIHBBI", text(ANDROID) if space else nothing, text(name),
                                nothing if number else data, 8, 0, 0x10 if number else 3, data)
        return chunk(0x0102, body)

    def end(tag):
        return chunk(0x0103, struct.pack("<II", nothing, text(tag)))

    def about(name, value):
        return start("meta-data", (1, "name", name), (1, "value", value)) + end("meta-data")

    space = struct.pack("<II", text("android"), text(ANDROID))
    body = chunk(0x0100, space)
    body += start("manifest", (1, "versionCode", version), (1, "versionName", f"1.{version}"),
                  (0, "package", "zangetsu.test"))
    body += start("application")
    body += about("tachiyomi.extension.name", "Test Show")
    body += about("tachiyomi.animeextension.class", "zangetsu.test.TestShow")
    body += end("application") + end("manifest") + chunk(0x0101, space)
    numbers = struct.pack("<HHI", 0x0180, 8, 8 + 4 * len(NUMBERS))
    numbers += struct.pack(f"<{len(NUMBERS)}I", *NUMBERS.values())
    places, data = b"", b""
    for value in texts:
        places += struct.pack("<I", len(data))
        data += struct.pack("<H", len(value)) + value.encode("utf-16-le") + b"\0\0"
    data += b"\0" * (-len(data) % 4)
    begin = 28 + len(places)
    pool = struct.pack("<HHIIIIII", 1, 28, begin + len(data), len(texts), 0, 0, begin, 0)
    body = pool + places + data + numbers + body
    return struct.pack("<HHI", 3, 8, 8 + len(body)) + body


for version in (1, 2):
    with tempfile.TemporaryDirectory() as folder:
        folder = pathlib.Path(folder)
        code = folder / "Version.java"
        code.write_text(f"package zangetsu.test; class Version {{ static final int CODE = {version}; }}")
        subprocess.run(["javac", "-nowarn", "--release", "11", "-cp", ENGINE, "-d", folder / "classes",
                        code, HERE / "TestShow.java"], check=True)
        classes = sorted((folder / "classes").rglob("*.class"))
        subprocess.run(["java", "-cp", sys.argv[1], "com.android.tools.r8.D8", "--release",
                        "--min-api", "26", "--lib", ENGINE, "--output", folder, *classes], check=True)
        with zipfile.ZipFile(HERE / f"test-{version}.apk", "w", zipfile.ZIP_DEFLATED) as apk:
            for name, data in [("AndroidManifest.xml", manifest(version)),
                               ("classes.dex", (folder / "classes.dex").read_bytes())]:
                # Always the same date, so that the file only changes with the code.
                apk.writestr(zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0)), data, zipfile.ZIP_DEFLATED)
