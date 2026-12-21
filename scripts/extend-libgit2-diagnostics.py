#!/usr/bin/env python3
"""Extend the pinned libgit2 diagnostic patch with SHA-256 byte-boundary checks."""
from pathlib import Path
import re
import os
import sys

CRATE = "libgit2-sys-0.18.8+1.9.7"


def replace_lines(path: Path, old: str, new: str, marker: str) -> None:
    source = path.read_text(encoding="utf-8")
    if f"GITSYNC_PATCH:{marker}" in source:
        return
    lines = source.splitlines(keepends=True)
    def normalize(line: str) -> str:
        line = line.strip()
        # The base patcher preserves an optional space after GITSYNC_LOG(.
        return re.sub(r'GITSYNC_LOG\(\s*"', 'GITSYNC_LOG("', line)

    wanted = [normalize(line) for line in old.splitlines()]
    hits = [
        i for i in range(len(lines) - len(wanted) + 1)
        if [normalize(x) for x in lines[i:i + len(wanted)]] == wanted
    ]
    if len(hits) != 1:
        raise RuntimeError(f"{path}: expected one anchor for {marker}, found {len(hits)}")
    replacement = [f"/* GITSYNC_PATCH:{marker} */\n"] + new.splitlines(keepends=True)
    if replacement and not replacement[-1].endswith(("\n", "\r")):
        replacement[-1] += "\n"
    lines[hits[0]:hits[0] + len(wanted)] = replacement
    path.write_text("".join(lines), encoding="utf-8")


def add_sha_support(path: Path, is_zstream: bool = False) -> None:
    source = path.read_text(encoding="utf-8")
    if '#include "hash.h"' not in source:
        first = source.find("#include")
        end = source.find("\n", first)
        source = source[:end + 1] + '#include "hash.h"\n' + source[end + 1:]

    if "static void gitsync_sha256_hex" not in source:
        if is_zstream:
            anchor = '#include "str.h"\n'
            if anchor not in source:
                raise RuntimeError(f"{path}: zstream include anchor missing")
            support = (
                '\n#ifdef __ANDROID__\n'
                '#include <android/log.h>\n'
                '#define GITSYNC_LOG(...) __android_log_print(ANDROID_LOG_ERROR, "GitSyncLibgit2", __VA_ARGS__)\n'
                '#else\n#include <stdio.h>\n#define GITSYNC_LOG(...) fprintf(stderr, __VA_ARGS__)\n#endif\n'
            )
            source = source.replace(anchor, anchor + support, 1)
            insert_at = source.index("#endif", source.index("#define GITSYNC_LOG")) + len("#endif")
        else:
            macro = source.index("#define GITSYNC_LOG")
            insert_at = source.index("#endif", macro) + len("#endif")

        helper = r'''
static void gitsync_sha256_hex(const void *data, size_t len, char out[65])
{
    unsigned char digest[GIT_HASH_SHA256_SIZE];
    static const char hex[] = "0123456789abcdef";
    size_t i;
    if (git_hash_buf(digest, data, len, GIT_HASH_ALGORITHM_SHA256) < 0) { out[0] = 0; return; }
    for (i = 0; i < GIT_HASH_SHA256_SIZE; ++i) {
        out[i * 2] = hex[digest[i] >> 4];
        out[i * 2 + 1] = hex[digest[i] & 15];
    }
    out[64] = '\0';
}
'''
        source = source[:insert_at] + "\n" + helper + source[insert_at:]
    path.write_text(source, encoding="utf-8")


def instrument(crate: Path) -> None:
    root = crate / "libgit2" / "src"
    smart = root / "libgit2" / "transports" / "smart_protocol.c"
    indexer = root / "libgit2" / "indexer.c"
    pack = root / "libgit2" / "pack.c"
    zstream = root / "util" / "zstream.c"
    posix = root / "util" / "posix.c"
    # Instrument the actual NO_MMAP implementation, not just pack-window callers.
    posix_source = posix.read_text(encoding="utf-8")
    if "GITSYNC_PATCH:no_mmap_runtime_probe" not in posix_source:
        marker = '#ifdef NO_MMAP\n\n#include "map.h"\n'
        if marker not in posix_source:
            raise RuntimeError(f"{posix}: NO_MMAP implementation anchor missing")
        probe = marker + '''
/* GITSYNC_PATCH:no_mmap_runtime_probe */
#ifdef __ANDROID__
#include <android/log.h>
#define GITSYNC_NOMMAP_LOG(...) __android_log_print(ANDROID_LOG_ERROR, "GitSyncLibgit2", __VA_ARGS__)
#else
#include <stdio.h>
#define GITSYNC_NOMMAP_LOG(...) fprintf(stderr, __VA_ARGS__)
#endif
'''
        posix_source = posix_source.replace(marker, probe, 1)
        fn = 'int p_mmap(git_map *out, size_t len, int prot, int flags, int fd, off64_t offset)\n{\n'
        if fn not in posix_source:
            raise RuntimeError(f"{posix}: p_mmap function anchor missing")
        posix_source = posix_source.replace(fn, fn + '''\tstatic int gitsync_logged_no_mmap = 0;
\tif (!gitsync_logged_no_mmap) {
\t\tGITSYNC_NOMMAP_LOG("[GITSYNC_LIBGIT2] NO_MMAP pread-backed p_mmap active\\n");
\t\tgitsync_logged_no_mmap = 1;
\t}
''', 1)
        posix.write_text(posix_source, encoding="utf-8")

    for path in (smart, indexer, pack, zstream):
        if not path.is_file():
            raise RuntimeError(f"missing source: {path}")
        add_sha_support(path, is_zstream=(path == zstream))

    source = smart.read_text(encoding="utf-8")
    if "GITSYNC_PATCH:sideband_data_sha256" not in source:
        # Patch the block emitted by patch-libgit2-diagnostics.py. Match the
        # actual logging statement rather than a hand-copied multi-line anchor:
        # the base patcher and upstream formatting can differ in whitespace.
        source, n = re.subn(
            r'(?m)^(\s*)GITSYNC_LOG\(\s*"\[GITSYNC_LIBGIT2\] sideband_data clone_id=%llu seq=%llu pack_offset=%llu payload_len=%zu\\n",\s*\n\s*gitsync_clone_id, gitsync_frame_seq, gitsync_pack_offset, p->len\);',
            r'\1/* GITSYNC_PATCH:sideband_data_sha256 */\n\1GITSYNC_LOG("[GITSYNC_LIBGIT2] sideband_data clone_id=%llu seq=%llu pack_offset=%llu payload_len=%zu sha256=%s\\n",\n\1    gitsync_clone_id, gitsync_frame_seq, gitsync_pack_offset, p->len, payload_sha256);',
            source,
        )
        if n != 1:
            raise RuntimeError(f"{smart}: expected one base sideband log statement, found {n}")
        source, n = re.subn(
            r'(?m)^(\s*)\+\+gitsync_frame_seq;',
            r'\1++gitsync_frame_seq;\n\1char payload_sha256[65];\n\1gitsync_sha256_hex(p->data, p->len, payload_sha256);',
            source,
            count=1,
        )
        if n != 1:
            raise RuntimeError(f"{smart}: expected one sideband frame sequence increment, found {n}")
        smart.write_text(source, encoding="utf-8")


    # Add POSIX readback headers for an independent verification path.
    indexer_source = indexer.read_text(encoding="utf-8")
    for header in ("#include <stdlib.h>", "#include <unistd.h>", "#include <string.h>"):
        if header not in indexer_source:
            first = indexer_source.find("#include")
            line_end = indexer_source.find("\n", first)
            if first < 0 or line_end < 0:
                raise RuntimeError(f"{indexer}: cannot add {header}")
            indexer_source = indexer_source[:line_end + 1] + header + "\n" + indexer_source[line_end + 1:]
    indexer.write_text(indexer_source, encoding="utf-8")

    replace_lines(
        indexer,
        '''        ssize_t nb;
        HANDLE_EINTR(nb, p_pwrite(idx->pack->mwf.fd, (void *)ptr,
                      remaining_size, offset));
        GITSYNC_LOG("[GITSYNC_LIBGIT2] pwrite fd=%d offset=%llu requested=%zu result=%lld errno=%d\\n",
            idx->pack->mwf.fd, (unsigned long long)offset, remaining_size,
            (long long)nb, errno);''',
        '''        ssize_t nb;
        int saved_errno;
        char chunk_sha256[65];
        gitsync_sha256_hex(ptr, remaining_size, chunk_sha256);
        HANDLE_EINTR(nb, p_pwrite(idx->pack->mwf.fd, (void *)ptr,
                      remaining_size, offset));
        saved_errno = errno;
        GITSYNC_LOG("[GITSYNC_LIBGIT2] pwrite fd=%d offset=%llu requested=%zu result=%lld errno=%d sha256=%s\\n",
            idx->pack->mwf.fd, (unsigned long long)offset, remaining_size,
            (long long)nb, saved_errno, chunk_sha256);
        if (nb > 0) {
            unsigned char *readback = malloc((size_t)nb);
            size_t readback_len = 0;
            if (!readback) {
                GITSYNC_LOG("[GITSYNC_LIBGIT2] pread_verify alloc_failed len=%lld\\n", (long long)nb);
            } else {
                while (readback_len < (size_t)nb) {
                    ssize_t nr = pread(idx->pack->mwf.fd, readback + readback_len,
                        (size_t)nb - readback_len, (off_t)(offset + readback_len));
                    if (nr < 0 && errno == EINTR)
                        continue;
                    if (nr <= 0)
                        break;
                    readback_len += (size_t)nr;
                }
                if (readback_len == (size_t)nb) {
                    char readback_sha256[65];
                    gitsync_sha256_hex(readback, readback_len, readback_sha256);
                    GITSYNC_LOG("[GITSYNC_LIBGIT2] pread_verify fd=%d offset=%llu len=%zu sha256=%s match=%d\\n",
                        idx->pack->mwf.fd, (unsigned long long)offset, readback_len,
                        readback_sha256, strcmp(chunk_sha256, readback_sha256) == 0);
                } else {
                    GITSYNC_LOG("[GITSYNC_LIBGIT2] pread_verify fd=%d offset=%llu requested=%lld actual=%zu errno=%d\\n",
                        idx->pack->mwf.fd, (unsigned long long)offset, (long long)nb,
                        readback_len, errno);
                }
                free(readback);
            }
        }''',
        "pwrite_sha256",
    )

    replace_lines(
        indexer,
        '''    GITSYNC_LOG("[GITSYNC_LIBGIT2] indexer_append before_offset=%llu len=%zu\\n",
        (unsigned long long)idx->pack->mwf.size, size);''',
        '''    {
        char append_sha256[65];
        gitsync_sha256_hex(data, size, append_sha256);
        GITSYNC_LOG("[GITSYNC_LIBGIT2] indexer_append before_offset=%llu len=%zu sha256=%s\\n",
            (unsigned long long)idx->pack->mwf.size, size, append_sha256);
    }''',
        "indexer_append_sha256",
    )

    replace_lines(
        pack,
        '''    if ((error = git_zstream_set_input(&obj->zstream, in, window_len)) < 0 ||
        (error = git_zstream_get_output_chunk(buffer, &len, &obj->zstream)) < 0) {
        GITSYNC_LOG("[GITSYNC_LIBGIT2] inflate_failure pack_offset=%llu window_len=%u error=%d zerr=%d zmsg=%s in_len=%zu avail_in=%u avail_out=%u total_in=%lu total_out=%lu\\n",
            (unsigned long long)obj->curpos, window_len, error, obj->zstream.zerr,
            obj->zstream.z.msg ? obj->zstream.z.msg : "(null)", obj->zstream.in_len,
            obj->zstream.z.avail_in, obj->zstream.z.avail_out,
            (unsigned long)obj->zstream.z.total_in, (unsigned long)obj->zstream.z.total_out);
        git_mwindow_close(&obj->mw);''',
        '''    {
        char mmap_sha256[65];
        size_t in_before = obj->zstream.in_len;
        uLong total_in_before = obj->zstream.z.total_in;
        uLong total_out_before = obj->zstream.z.total_out;
        gitsync_sha256_hex(in, window_len, mmap_sha256);
        if ((error = git_zstream_set_input(&obj->zstream, in, window_len)) >= 0)
            error = git_zstream_get_output_chunk(buffer, &len, &obj->zstream);
        GITSYNC_LOG("[GITSYNC_LIBGIT2] pack_mmap_read offset=%llu window_len=%u sha256=%s result=%d\\n",
            (unsigned long long)obj->curpos, window_len, mmap_sha256, error);
        if (error < 0)
            GITSYNC_LOG("[GITSYNC_LIBGIT2] inflate_failure pack_offset=%llu window_len=%u error=%d zerr=%d zmsg=%s in_len_before=%zu in_len_after=%zu consumed=%zu avail_in=%u avail_out=%u total_in_delta=%lu total_out_delta=%lu adler=%lu data_type=%d\\n",
                (unsigned long long)obj->curpos, window_len, error, obj->zstream.zerr,
                obj->zstream.z.msg ? obj->zstream.z.msg : "(null)", in_before, obj->zstream.in_len,
                in_before - obj->zstream.in_len, obj->zstream.z.avail_in, obj->zstream.z.avail_out,
                (unsigned long)(obj->zstream.z.total_in - total_in_before),
                (unsigned long)(obj->zstream.z.total_out - total_out_before),
                (unsigned long)obj->zstream.z.adler, obj->zstream.z.data_type);
    }
    if (error < 0) {
        git_mwindow_close(&obj->mw);''',
        "pack_mmap_sha256",
    )

    replace_lines(
        zstream,
        '''    if (zstream->type == GIT_ZSTREAM_INFLATE)
        zstream->zerr = inflate(&zstream->z, zstream->flush);
    else''',
        '''    if (zstream->type == GIT_ZSTREAM_INFLATE) {
        char input_sha256[65];
        uInt input_before = zstream->z.avail_in;
        uInt output_before = zstream->z.avail_out;
        const void *input_ptr = zstream->z.next_in;
        gitsync_sha256_hex(input_ptr, input_before, input_sha256);
        zstream->zerr = inflate(&zstream->z, zstream->flush);
        GITSYNC_LOG("[GITSYNC_LIBGIT2] zlib_inflate input_len=%u input_sha256=%s consumed=%u remaining=%u output_capacity=%u produced=%u zerr=%d zmsg=%s total_in=%lu total_out=%lu adler=%lu data_type=%d\\n",
            input_before, input_sha256, input_before - zstream->z.avail_in, zstream->z.avail_in,
            output_before, output_before - zstream->z.avail_out, zstream->zerr,
            zstream->z.msg ? zstream->z.msg : "(null)",
            (unsigned long)zstream->z.total_in, (unsigned long)zstream->z.total_out,
            (unsigned long)zstream->z.adler, zstream->z.data_type);
    } else''',
        "zlib_inflate_sha256",
    )

def main() -> None:
    cargo_home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
    matches = sorted((cargo_home / "registry" / "src").glob(f"*/{CRATE}"))
    if not matches:
        raise RuntimeError(f"{CRATE} not found; run cargo fetch first")
    for crate in matches:
        instrument(crate)
        posix = crate / "libgit2" / "src" / "util" / "posix.c"

        # Fail closed: the APK must never be built unless every diagnostic
        # probe is present in the exact source tree Cargo will compile.
        checks = {
            crate / "libgit2" / "src" / "libgit2" / "indexer.c": [
                "GITSYNC_PATCH:pwrite_sha256",
                "pread_verify fd=%d",
                "GITSYNC_PATCH:indexer_append_sha256",
            ],
            crate / "libgit2" / "src" / "libgit2" / "pack.c": [
                "GITSYNC_PATCH:pack_mmap_sha256",
                "pack_mmap_read offset=%llu",
            ],
            crate / "libgit2" / "src" / "util" / "zstream.c": [
                "GITSYNC_PATCH:zlib_inflate_sha256",
                "zlib_inflate input_len=%u",
            ],
            crate / "libgit2" / "src" / "libgit2" / "transports" / "smart_protocol.c": [
                "GITSYNC_PATCH:sideband_data_sha256",
                "sideband_data clone_id=%llu",
            ],
        }
        posix_text = posix.read_text(encoding="utf-8")
        if "GITSYNC_PATCH:no_mmap_runtime_probe" not in posix_text or "NO_MMAP pread-backed p_mmap active" not in posix_text:
            raise RuntimeError(f"{posix}: NO_MMAP runtime probe missing")
        for path, required in checks.items():
            text = path.read_text(encoding="utf-8")
            missing = [needle for needle in required if needle not in text]
            if missing:
                raise RuntimeError(f"{path}: instrumentation verification failed; missing {missing}")
        print(f"VERIFIED libgit2 diagnostic source: {crate}")
        for path in checks:
            print(f"  {path.name}: " + ", ".join(checks[path]))


if __name__ == "__main__":
    try:
        main()
    except Exception as exc:
        print(f"error: {exc}", file=sys.stderr)
        raise SystemExit(1)
