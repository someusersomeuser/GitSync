#!/usr/bin/env python3
"""Patch the pinned libgit2-sys source in Cargo's cache for Android diagnostics.

This is deliberately fail-closed: it accepts only libgit2-sys 0.18.8+1.9.7
and refuses to patch if the expected upstream source snippets have changed.
The patch is applied after `cargo fetch` and before any Rust compilation.
"""
from __future__ import annotations

import os
from pathlib import Path
import sys

CRATE_DIRNAME = "libgit2-sys-0.18.8+1.9.7"
MARKER = "[GITSYNC_LIBGIT2]"


def patch_once(path: Path, old: str, new: str, marker: str) -> None:
    source = path.read_text(encoding="utf-8")
    if marker in source:
        return

    # libgit2 uses tabs for indentation; keep anchors readable while matching
    # indentation-independent exact line sequences.
    source_lines = source.splitlines(keepends=True)
    old_lines = [line.strip() for line in old.splitlines()]
    matches = []
    for start in range(len(source_lines) - len(old_lines) + 1):
        candidate = [line.strip() for line in source_lines[start : start + len(old_lines)]]
        if candidate == old_lines:
            matches.append(start)

    if len(matches) != 1:
        raise RuntimeError(
            f"{path}: expected exactly one patch anchor, found {len(matches)}; "
            "pinned upstream source changed"
        )

    start = matches[0]
    end = start + len(old_lines)
    replacement = new.splitlines(keepends=True)
    if replacement and not replacement[-1].endswith(("\\n", "\\r")):
        replacement[-1] += "\\n"
    source_lines[start:end] = replacement
    path.write_text("".join(source_lines), encoding="utf-8")


def add_include(path: Path, header: str) -> None:
    source = path.read_text(encoding="utf-8")
    if header in source:
        return
    first_include = source.find("#include")
    if first_include < 0:
        raise RuntimeError(f"{path}: no include directive found")
    end = source.find("\n", first_include)
    if end < 0:
        raise RuntimeError(f"{path}: malformed first include")
    source = source[: end + 1] + header + "\n" + source[end + 1 :]
    path.write_text(source, encoding="utf-8")


def instrument(crate: Path) -> None:
    root = crate / "libgit2" / "src"
    smart = root / "libgit2" / "transports" / "smart_protocol.c"
    indexer = root / "libgit2" / "indexer.c"
    pack = root / "libgit2" / "pack.c"

    for path in (smart, indexer, pack):
        if not path.is_file():
            raise RuntimeError(f"missing expected libgit2 source file: {path}")

    # Log each DATA side-band payload at the exact transport -> writepack boundary.
    add_include(smart, "#include <stdio.h>")
    patch_once(
        smart,
        "    struct network_packetsize_payload npp = {0};\n",
        "    struct network_packetsize_payload npp = {0};\n"
        "    unsigned long long gitsync_frame_seq = 0;\n"
        "    unsigned long long gitsync_pack_offset = 0;\n",
        "gitsync_frame_seq",
    )
    patch_once(
        smart,
        "            } else if (pkt->type == GIT_PKT_DATA) {\n"
        "                git_pkt_data *p = (git_pkt_data *) pkt;\n"
        "\n"
        "                if (p->len)\n"
        "                    error = writepack->append(writepack, p->data, p->len, stats);\n"
        "            } else if (pkt->type == GIT_PKT_FLUSH) {",
        "            } else if (pkt->type == GIT_PKT_DATA) {\n"
        "                git_pkt_data *p = (git_pkt_data *) pkt;\n"
        "\n"
        "                if (p->len) {\n"
        "                    ++gitsync_frame_seq;\n"
        "                    fprintf(stderr, \"[GITSYNC_LIBGIT2] sideband_data seq=%llu pack_offset=%llu payload_len=%zu\\n\",\n"
        "                        gitsync_frame_seq, gitsync_pack_offset, p->len);\n"
        "                    error = writepack->append(writepack, p->data, p->len, stats);\n"
        "                    fprintf(stderr, \"[GITSYNC_LIBGIT2] sideband_append seq=%llu result=%d\\n\",\n"
        "                        gitsync_frame_seq, error);\n"
        "                    if (error >= 0)\n"
        "                        gitsync_pack_offset += p->len;\n"
        "                }\n"
        "            } else if (pkt->type == GIT_PKT_FLUSH) {",
        "sideband_append",
    )

    # Log actual pwrite syscall results and the logical indexer append boundary.
    add_include(indexer, "#include <errno.h>")
    add_include(indexer, "#include <stdio.h>")
    patch_once(
        indexer,
        "        if (nb <= 0)\\n",