//! These libraries load user32, which cannot start in a process without Win32k.
fn main() {
    for l in ["ole32", "oleaut32", "rpcns4", "winhttp"] {
        println!("cargo:rustc-link-arg-bin=probe=/DELAYLOAD:{l}.dll");
    }
    println!("cargo:rustc-link-arg-bin=probe=delayimp.lib");
}
