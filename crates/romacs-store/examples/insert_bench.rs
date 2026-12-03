//! Store-level benchmark for `Piece` creation + `Text` insertion.

use romacs_store::{Piece, Text};
use std::env;
use std::fs;
use std::hint::black_box;
use std::path::Path;

struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_u8(&mut self) -> u8 {
        (self.next_u64() >> 56) as u8
    }
}

fn gen_random(len: usize) -> Vec<u8> {
    let mut rng = Rng(0x5EED_CAFE_0000_0001);
    let mut out = Vec::with_capacity(len);
    while out.len() + 8 <= len {
        out.extend_from_slice(&rng.next_u64().to_le_bytes());
    }
    while out.len() < len {
        out.push(rng.next_u8());
    }
    out
}

fn gen_random_nl(len: usize) -> Vec<u8> {
    let mut rng = Rng(0x5EED_CAFE_0000_0002);
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        let r = rng.next_u64();
        let pick = (r % 100) as u8;
        if pick == 0 {
            out.push(b'\n');
        } else {
            let b = ((r >> 8) & 0xFF) as u8;
            out.push(if b == b'\n' { b'x' } else { b });
        }
    }
    out
}

fn gen_utf8(len: usize) -> Vec<u8> {
    const TWO: [&str; 4] = ["é", "ñ", "α", "β"];
    const THREE: [&str; 4] = ["あ", "中", "€", "—"];
    let mut rng = Rng(0x5EED_CAFE_0000_0003);
    let mut out = Vec::with_capacity(len);
    let mut col = 0usize;
    while out.len() < len {
        if col == 79 {
            out.push(b'\n');
            col = 0;
            continue;
        }
        let rem = len - out.len();
        let r = rng.next_u64();
        let bucket = r % 100;
        if bucket < 70 || rem < 2 {
            let b = b'a' + ((r >> 8) % 26) as u8;
            out.push(if (r >> 16).is_multiple_of(7) { b' ' } else { b });
        } else if bucket < 85 || rem < 3 {
            out.extend_from_slice(TWO[((r >> 8) % 4) as usize].as_bytes());
        } else {
            out.extend_from_slice(THREE[((r >> 8) % 4) as usize].as_bytes());
        }
        col += 1;
    }
    assert!(std::str::from_utf8(&out).is_ok());
    out
}

fn generate(dir: &Path, mb: usize) {
    fs::create_dir_all(dir).expect("create fixture dir");
    let len = mb * 1024 * 1024;
    fs::write(dir.join("random.bin"), gen_random(len)).expect("write random");
    fs::write(dir.join("random_nl.bin"), gen_random_nl(len)).expect("write random_nl");
    fs::write(dir.join("utf8.txt"), gen_utf8(len)).expect("write utf8");
}

fn main() {
    let args: Vec<String> = env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("gen") => {
            let dir = Path::new(args.get(2).expect("dir"));
            let mb: usize = args.get(3).expect("mb").parse().expect("mb usize");
            generate(dir, mb);
        }
        Some("read") => {
            let data = fs::read(args.get(2).expect("path")).expect("read");
            black_box(data.len());
            black_box(data);
        }
        Some("baseline") => {
            let data = fs::read(args.get(2).expect("path")).expect("read");
            let copy = data.clone();
            let nl = memchr::memchr_iter(b'\n', &copy).count();
            black_box((copy.len(), nl));
            black_box(copy);
        }
        Some("octets") => {
            let data = fs::read(args.get(2).expect("path")).expect("read");
            let piece = Piece::from_raw(data, true);
            let text = Text::new(&piece, true);
            black_box((text.len_bytes(), text.len_chars(), text.len_lines()));
            black_box((piece, text));
        }
        Some("internal") => {
            let data = fs::read(args.get(2).expect("path")).expect("read");
            let piece = Piece::from_internal(data).expect("internal");
            let text = Text::new(&piece, true);
            black_box((text.len_bytes(), text.len_chars(), text.len_lines()));
            black_box((piece, text));
        }
        _ => panic!("usage: insert_bench <gen|read|baseline|octets|internal> ..."),
    }
}
