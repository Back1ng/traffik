fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("TARGET").as_deref() != Ok("x86_64-pc-windows-msvc") {
        return;
    }

    // pcap brings in windows-sys 0.36, whose windows.lib maps these symbols
    // to the enclave runtime (vertdll.dll). Resolve all three from the SDK
    // before the linker reaches windows.lib, including late uses from std.
    println!("cargo:rustc-link-lib=synchronization");
    for symbol in ["WaitOnAddress", "WakeByAddressAll", "WakeByAddressSingle"] {
        println!("cargo:rustc-link-arg=/INCLUDE:__imp_{symbol}");
    }
}
