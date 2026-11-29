//! Private unit fixtures disappear from public source exports.
fn main() {
    println!("cargo:rustc-check-cfg=cfg(hp2_research_tests)");
    println!("cargo:rerun-if-changed=tests");
    if std::fs::read_dir("tests/research").is_ok_and(|mut files| files.next().is_some()) {
        println!("cargo:rustc-cfg=hp2_research_tests");
    }
}
