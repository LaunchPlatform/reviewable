// Standalone measurement, built in a temporary directory by run.ps1.
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::File,
    io::{self, BufReader},
    time::Instant,
};

fn main() -> io::Result<()> {
    let mut args = env::args().skip(1);
    let mode = args.next().unwrap();
    let path = args.next().unwrap();
    #[cfg(not(target_arch = "x86_64"))]
    let has_sha = false;
    #[cfg(target_arch = "x86_64")]
    let has_sha = is_x86_feature_detected!("sha")
        && is_x86_feature_detected!("sse2")
        && is_x86_feature_detected!("ssse3")
        && is_x86_feature_detected!("sse4.1");
    let mut hash = Sha256::new();
    let mut first = None;
    let mut total = 0;
    let start;
    if mode == "ram" {
        let bytes = std::fs::read(&path)?;
        start = Instant::now();
        hash.update(&bytes);
        total = bytes.len() as u64;
    } else {
        start = Instant::now();
        for pass in 0..if mode.starts_with("read") { 1 } else { 2 } {
            let mut file = File::open(&path)?;
            if pass == 1 {
                first = Some(hash.finalize());
                hash = Sha256::new();
            }
            total += match mode.as_str() {
                "read" => io::copy(&mut file, &mut io::sink())?,
                "read-large" => io::copy(
                    &mut BufReader::with_capacity(256 * 1024, file),
                    &mut io::sink(),
                )?,
                "copy" => io::copy(&mut file, &mut hash)?,
                "large" => io::copy(&mut BufReader::with_capacity(256 * 1024, file), &mut hash)?,
                _ => panic!("unknown benchmark"),
            };
        }
    }
    let digest = hash.finalize();
    if let Some(expected) = first {
        assert_eq!(digest, expected);
    }
    let secs = start.elapsed().as_secs_f64();
    println!(
        "sha_cpu={has_sha} ms={:.2} MiBs={:.1} digest={digest:x}",
        secs * 1000.,
        total as f64 / 1048576. / secs
    );
    Ok(())
}
