/** Local CLI version, embedded at build time. */
const VERSION: &str = include_str!("../VERSION");

pub fn local_version() -> String {
    VERSION.trim().to_string()
}

/** Compare dotted versions. Returns -1 / 0 / 1. */
pub fn cmp_version(a: &str, b: &str) -> i32 {
    let parse = |s: &str| -> Vec<i64> {
        s.split('.')
            .map(|n| n.trim().parse::<i64>().unwrap_or(0))
            .collect()
    };
    let pa = parse(a);
    let pb = parse(b);
    let len = std::cmp::max(pa.len(), pb.len());
    for i in 0..len {
        let x = pa.get(i).copied().unwrap_or(0);
        let y = pb.get(i).copied().unwrap_or(0);
        if x < y {
            return -1;
        }
        if x > y {
            return 1;
        }
    }
    0
}
