fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=../../resources/netpulse.rc");
        println!("cargo:rerun-if-changed=../../resources/netpulse.ico");
        let _ = embed_resource::compile("../../resources/netpulse.rc", embed_resource::NONE);
    }
}
