fn main() {
    println!("cargo:rerun-if-changed=icon.o");
    println!("cargo:rustc-link-arg=icon.o");
}
