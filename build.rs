fn main() {
    println!("cargo:rerun-if-changed=assets/gameboost.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/gameboost.ico");
        if let Err(e) = res.compile() {
            println!("cargo:warning=falha ao embutir ícone no .exe: {e}");
        }
    }
}
