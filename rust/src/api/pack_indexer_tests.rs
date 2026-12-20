//! Regression tests for the libgit2 pack indexer path used by clone.
//!
//! These tests build a self-contained pack with an incompressible blob, then
//! feed it to libgit2's Indexer using the same append boundaries as smart HTTP
//! side-band payloads. They do not emulate Android FUSE; they isolate whether
//! chunk boundaries alone can trigger the zlib/indexer failure.

use git2::{Buf, Indexer, ObjectType, Repository};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use uuid::Uuid;

fn unique_temp_dir(label: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("gitsync-pack-{}-{}", label, Uuid::new_v4()));
    fs::create_dir_all(&path).expect("create test directory");
    path
}

fn make_large_self_contained_pack() -> Vec<u8> {
    let repo_path = unique_temp_dir("source");
    let repo = Repository::init_bare(&repo_path).expect("init source repository");
    let odb = repo.odb().expect("open source ODB");

    // Deterministic pseudo-random data avoids extreme zlib compression and
    // ensures the pack crosses the 65,514-byte first side-band payload.
    let mut state = 0x9e37_79b9u32;
    let blob: Vec<u8> = (0..160_000)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state & 0xff) as u8
        })
        .collect();
    let oid = odb.write(ObjectType::Blob, &blob).expect("write source blob");

    let mut builder = repo.packbuilder().expect("create packbuilder");
    builder.insert_object(oid, None).expect("insert blob into pack");
    let mut buffer = Buf::new();
    builder.write_buf(&mut buffer).expect("build pack buffer");
    let pack = buffer.to_vec();
    drop(builder);

    assert!(pack.len() > 65_514, "fixture pack must cross side-band boundary");
    assert_eq!(&pack[..4], b"PACK");
    drop(odb);
    drop(repo);
    let _ = fs::remove_dir_all(repo_path);
    pack
}

fn index_pack_in_chunks(pack: &[u8], split: usize, label: &str) -> String {
    assert!(split > 0 && split < pack.len());
    let destination = unique_temp_dir(label);
    let mut indexer = Indexer::new(None, Path::new(&destination), 0, true)
        .expect("create libgit2 indexer");

    // These are intentionally two independent appends, mirroring consecutive
    // side-band pkt-lines. The split may land inside a compressed zlib stream.
    indexer
        .write_all(&pack[..split])
        .unwrap_or_else(|error| panic!("first append failed at split {split}: {error}"));
    indexer
        .write_all(&pack[split..])
        .unwrap_or_else(|error| panic!("second append failed at split {split}: {error}"));

    let checksum = indexer
        .commit()
        .unwrap_or_else(|error| panic!("indexer commit failed at split {split}: {error}"));

    let pack_path = fs::read_dir(&destination)
        .expect("read indexer output directory")
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "pack"))
        .expect("indexer must emit final pack");
    let written = fs::read(&pack_path).expect("read indexed pack");
    assert_eq!(written, pack, "pack bytes changed at split {split}");
    let _ = fs::remove_dir_all(destination);
    checksum
}

#[test]
fn pack_indexer_accepts_first_sideband_payload_boundary() {
    let pack = make_large_self_contained_pack();
    let checksum = index_pack_in_chunks(&pack, 65_514, "split-65514");
    assert_eq!(checksum.len(), 40);
}

#[test]
fn pack_indexer_accepts_boundaries_around_sideband_and_pack_headers() {
    let pack = make_large_self_contained_pack();
    let mut splits = vec![1, 3, 4, 11, 12, 65_513, 65_514, 65_515, pack.len() - 21, pack.len() - 20, pack.len() - 1];
    splits.sort_unstable();
    splits.dedup();

    for split in splits {
        let checksum = index_pack_in_chunks(&pack, split, "boundary");
        assert_eq!(checksum.len(), 40, "invalid checksum at split {split}");
    }
}

#[test]
fn pack_indexer_accepts_many_small_appends() {
    let pack = make_large_self_contained_pack();
    for chunk_size in [7, 257, 4_093, 8_192, 32_768, 65_514] {
        let destination = unique_temp_dir("many-chunks");
        let mut indexer = Indexer::new(None, Path::new(&destination), 0, true)
            .expect("create libgit2 indexer");
        for (index, chunk) in pack.chunks(chunk_size).enumerate() {
            indexer.write_all(chunk).unwrap_or_else(|error| {
                panic!("append {index} of {chunk_size} bytes failed: {error}")
            });
        }
        let checksum = indexer.commit().expect("commit chunked pack");
        assert_eq!(checksum.len(), 40);
        let _ = fs::remove_dir_all(destination);
    }
}
