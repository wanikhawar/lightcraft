use lightcraft_engine::{sony_tags, verify_sony};
use lightcraft_raw::{decode, write_dng};
use std::fs;
fn main() {
    let phase = std::env::args().nth(1).unwrap();
    for input in std::env::args().skip(2) {
        let b = fs::read(&input).unwrap();
        let old = format!("{input}.old.dng");
        let current = format!("{input}.current.dng");
        let invalid = format!("{input}.invalid.dng");
        let changed = format!("{input}.changed.dng");
        if phase != "before" {
            let mut raw = decode(&b).unwrap();
            sony_tags(&mut raw, &b);
            println!("{input} {phase} balance {:?}", raw.color.analog_balance);
            fs::write(if phase == "base" { &old } else { &current }, write_dng(&raw, &Default::default()).unwrap()).unwrap();
            if phase == "base" {
                raw.color.analog_balance = Some([1., 0., 1.]);
                fs::write(&invalid, write_dng(&raw, &Default::default()).unwrap()).unwrap();
                raw.color.analog_balance = None;
                raw.color.baseline_exposure += 1.;
                fs::write(&changed, write_dng(&raw, &Default::default()).unwrap()).unwrap();
            }
        }
        let ok = verify_sony(&old, &input, &b);
        let substituted = verify_sony(&changed, &input, &b);
        println!("{phase} {input} legacy={ok} substituted={substituted}");
        assert!(ok);
        let malformed = verify_sony(&invalid, &input, &b);
        println!("{phase} {input} invalid gain accepted={malformed}");
        assert_eq!(malformed, phase != "after");
        assert!(!substituted);
        if phase == "after" {
            assert!(verify_sony(&current, &input, &b));
        }
    }
}
