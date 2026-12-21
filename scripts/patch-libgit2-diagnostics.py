#!/usr/bin/env python3
"""Patch pinned libgit2-sys for Android diagnostics and route native logs to logcat.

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

    # Match exact consecutive source lines while ignoring indentation style
    # (upstream libgit2 uses tabs, while the patch definitions use spaces).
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
    if replacement and not replacement[-1].endswith(("\n", "\r")):
        replacement[-1] += "\n"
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


def enable_android_log(path: Path) -> None:
    source = path.read_text(encoding="utf-8")
    if "GITSYNC_LOG(...)" in source:
        return
    support = (
        "#ifdef __ANDROID__\n"
        "#include <android/log.h>\n"
        '#define GITSYNC_LOG(...) __android_log_print(ANDROID_LOG_ERROR, "GitSyncLibgit2", __VA_ARGS__)\n'
        "#else\n"
        "#include <stdio.h>\n"
        "#define GITSYNC_LOG(...) fprintf(stderr, __VA_ARGS__)\n"
        "#endif"
    )
    if "#include <stdio.h>" not in source:
        raise RuntimeError(f"{path}: expected stdio include before installing Android log sink")
    replacements = source.count("fprintf(stderr,")
    if replacements == 0:
        raise RuntimeError(f"{path}: no diagnostic fprintf calls found")
    source = source.replace("fprintf(stderr,", "GITSYNC_LOG(")
    source = source.replace("#include <stdio.h>", support, 1)
    path.write_text(source, encoding="utf-8")


def instrument(crate: Path) -> None:
    build_script = crate / "build.rs"
    if not build_script.is_file():
        raise RuntimeError(f"missing expected libgit2-sys build script: {build_script}")
    patch_once(
        build_script,
        '    let target = env::var("TARGET").unwrap();',
        '    let target = env::var("TARGET").unwrap();\n'
        '    // GITSYNC_ANDROID_LOG_LINK: native diagnostics use Android logcat.\n'
        '    if target.contains("android") {\n'
        '        println!("cargo:rustc-link-lib=log");\n'
        '    }',
        "GITSYNC_ANDROID_LOG_LINK",
    )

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
        "    unsigned long long gitsync_pack_offset = 0;\n"
        "    static unsigned long long gitsync_next_clone_id = 0;\n"
        "    unsigned long long gitsync_clone_id = ++gitsync_next_clone_id;\n"
        "    GITSYNC_LOG(\"[GITSYNC_LIBGIT2] clone_begin id=%llu\\n\", gitsync_clone_id);",
        "gitsync_frame_seq",
    )
    patch_once(
        smart,
        "done:\\n\\tif (writepack)",
        "done:\\n\\tGITSYNC_LOG(\"[GITSYNC_LIBGIT2] clone_end id=%llu result=%d\\\\n\", gitsync_clone_id, error);\\n\\tif (writepack)",
        "clone_end",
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
        "                    fprintf(stderr, \"[GITSYNC_LIBGIT2] sideband_data clone_id=%llu seq=%llu pack_offset=%llu payload_len=%zu\\n\",\n"
        "                        gitsync_clone_id, gitsync_frame_seq, gitsync_pack_offset, p->len);\n"
        "                    error = writepack->append(writepack, p->data, p->len, stats);\n"
        "                    fprintf(stderr, \"[GITSYNC_LIBGIT2] sideband_append clone_id=%llu seq=%llu result=%d\\n\",\n"
        "                        gitsync_clone_id, gitsync_frame_seq, error);\n"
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
        "        HANDLE_EINTR(nb, p_pwrite(idx->pack->mwf.fd, (void *)ptr,\n"
        "                      remaining_size, offset));\n"
        "        if (nb <= 0)\n",
        "        HANDLE_EINTR(nb, p_pwrite(idx->pack->mwf.fd, (void *)ptr,\n"
        "                      remaining_size, offset));\n"
        "        fprintf(stderr, \"[GITSYNC_LIBGIT2] pwrite fd=%d offset=%llu requested=%zu result=%lld errno=%d\\n\",\n"
        "            idx->pack->mwf.fd, (unsigned long long)offset, remaining_size,\n"
        "            (long long)nb, errno);\n"
        "        if (nb <= 0)\n",
        "GITSYNC_LIBGIT2] pwrite",
    )
    patch_once(
        indexer,
        "    if ((error = append_to_pack(idx, data, size)) < 0)\n"
        "        return error;\n",
        "    fprintf(stderr, \"[GITSYNC_LIBGIT2] indexer_append before_offset=%llu len=%zu\\n\",\n"
        "        (unsigned long long)idx->pack->mwf.size, size);\n"
        "    if ((error = append_to_pack(idx, data, size)) < 0) {\n"
        "        fprintf(stderr, \"[GITSYNC_LIBGIT2] indexer_append failed result=%d\\n\", error);\n"
        "        return error;\n"
        "    }\n"
        "    fprintf(stderr, \"[GITSYNC_LIBGIT2] indexer_append write_complete offset=%llu len=%zu\\n\",\n"
        "        (unsigned long long)idx->pack->mwf.size, size);\n",
        "GITSYNC_LIBGIT2] indexer_append",
    )

    # Preserve the underlying zlib diagnostic before pack.c replaces it with a generic error.
    add_include(pack, "#include <stdio.h>")
    patch_once(
        pack,
        "    if ((error = git_zstream_set_input(&obj->zstream, in, window_len)) < 0 ||\n"
        "        (error = git_zstream_get_output_chunk(buffer, &len, &obj->zstream)) < 0) {\n"
        "        git_mwindow_close(&obj->mw);\n"
        "        git_error_set(GIT_ERROR_ZLIB, \"error reading from the zlib stream\");",
        "    if ((error = git_zstream_set_input(&obj->zstream, in, window_len)) < 0 ||\n"
        "        (error = git_zstream_get_output_chunk(buffer, &len, &obj->zstream)) < 0) {\n"
        "        fprintf(stderr, \"[GITSYNC_LIBGIT2] inflate_failure pack_offset=%llu window_len=%u error=%d zerr=%d zmsg=%s in_len=%zu avail_in=%u avail_out=%u total_in=%lu total_out=%lu\\n\",\n"
        "            (unsigned long long)obj->curpos, window_len, error, obj->zstream.zerr,\n"
        "            obj->zstream.z.msg ? obj->zstream.z.msg : \"(null)\", obj->zstream.in_len,\n"
        "            obj->zstream.z.avail_in, obj->zstream.z.avail_out,\n"
        "            (unsigned long)obj->zstream.z.total_in, (unsigned long)obj->zstream.z.total_out);\n"
        "        git_mwindow_close(&obj->mw);\n"
        "        git_error_set(GIT_ERROR_ZLIB, \"error reading from the zlib stream\");",
        "inflate_failure",
    )

    # Route diagnostic records to Android logcat; keep stderr on host builds.
    for path in (smart, indexer, pack):
        enable_android_log(path)


def main() -> int:
    cargo_home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
    registry_src = cargo_home / "registry" / "src"
    matches = sorted(registry_src.glob(f"*/{CRATE_DIRNAME}"))
    if not matches:
        print(
            f"error: {CRATE_DIRNAME} not found under {registry_src}; run cargo fetch first",
            file=sys.stderr,
        )
        return 2

    for crate in matches:
        instrument(crate)
        print(f"instrumented {crate}")

    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception as exc:
        print(f"error: {exc}", file=sys.stderr)
        raise SystemExit(1)
