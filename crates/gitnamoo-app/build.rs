//! Windows: embed the app icon and version into gitnamoo.exe.

fn main() {
    println!("cargo:rerun-if-changed=assets/appicon/AppIcon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        #[cfg(windows)]
        {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("assets/appicon/AppIcon.ico");
            res.set("ProductName", "gitnamoo");
            res.set("FileDescription", "gitnamoo — 한국어로 쓰는 가벼운 Git 클라이언트");
            res.compile().expect("Windows 리소스(아이콘)를 넣지 못했습니다");
        }
    }
}
