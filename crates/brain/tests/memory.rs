//! What the map of a project may take in memory. Counts what is asked for, so it is the same on every
//! computer. One test only: another one running beside it would be counted too.

use std::alloc::{GlobalAlloc, Layout, System};
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use touchdown_brain::Brain;

struct Count;
static NOW: AtomicUsize = AtomicUsize::new(0);
/// The largest single piece.
static LARGEST: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        NOW.fetch_add(l.size(), Relaxed);
        LARGEST.fetch_max(l.size(), Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        NOW.fetch_sub(l.size(), Relaxed);
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static COUNT: Count = Count;

#[test]
fn a_large_map_takes_little_more_than_its_files() {
    let t = std::env::temp_dir().join(format!("touchdown-brain-memory-{}", std::process::id()));
    let _ = fs::remove_dir_all(&t);
    let p = t.join("p");
    fs::create_dir_all(&p).unwrap();
    for f in 0..100 {
        let name = |i: usize| format!("name_{f}_{i}");
        let defined: String = (0..500).map(|i| format!("def {}(): pass\n", name(i))).collect();
        let used: String = (0..500).map(|i| format!("{} ", name(i)).repeat(20)).collect();
        fs::write(p.join(format!("f{f}.py")), defined + &used).unwrap();
    }
    let size = |name: &str| fs::metadata(p.join(".brain").join(name)).unwrap().len() as usize;

    // Compiles the patterns, which stay.
    Brain::open(&p, &t.join("home")).unwrap().refresh().unwrap();
    let empty = NOW.load(Relaxed);
    fs::remove_file(p.join(".brain/map.json")).unwrap();
    let mut b = Brain::open(&p, &t.join("home")).unwrap();
    assert_eq!(b.refresh().unwrap().updated, 100);
    let files = size("map.json") + size("words.bin");
    assert!(size("map.json") < 50_000 * 25, "{} bytes for 50,000 definitions", size("map.json"));
    let made = NOW.load(Relaxed) - empty;
    assert!(made < files * 3 / 2, "{made} bytes in memory for {files} bytes of files, just made");
    drop(b);

    LARGEST.store(0, Relaxed);
    let b = Brain::open(&p, &t.join("home")).unwrap();
    let largest = LARGEST.load(Relaxed);
    assert!(largest < 200_000, "one piece of {largest} bytes, for {files} bytes of files");
    let read = NOW.load(Relaxed) - empty;
    assert!(read < files * 3 / 2, "{read} bytes in memory for {files} bytes of files, read again");
    assert!(b.find("name_7_7").contains("Defined:\nf7.py:8: def name_7_7(): pass"));
    fs::remove_dir_all(&t).unwrap();
}
