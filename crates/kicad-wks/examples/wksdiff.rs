fn main() {
    for path in std::env::args().skip(1) {
        let bytes = std::fs::read(&path).unwrap();
        let mut m = kicad_wks::DsDataModel::new();
        m.parse_layout_bytes(&bytes, &path, false).unwrap();
        let out = m.save_file_string();
        let orig = String::from_utf8_lossy(&bytes);
        if out == orig {
            println!("{path}: IDENTICAL");
        } else {
            println!("{path}: differs (version at load {})", m.file_format_version_at_load);
            for (i, (a, b)) in orig.lines().zip(out.lines()).enumerate() {
                if a != b {
                    println!("  line {}:\n   orig: {a}\n   ours: {b}", i + 1);
                }
            }
            let (la, lb) = (orig.lines().count(), out.lines().count());
            if la != lb { println!("  line counts: orig {la} ours {lb}"); }
        }
    }
}
