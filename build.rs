//! Embed only Vite's production outputs. Frontend dependencies are installed explicitly.
use std::{env, fs, io, path::Path, process::Command, time::SystemTime};

fn newest(path: &Path) -> io::Result<SystemTime> {
    let mut modified = path.metadata()?.modified()?;
    if path.is_dir() {
        for entry in fs::read_dir(path)? {
            modified = modified.max(newest(&entry?.path())?);
        }
    }
    Ok(modified)
}

fn main() -> io::Result<()> {
    let web = Path::new("web");
    let dist = web.join("dist");
    let index = dist.join("index.html");
    let mut rebuild = !index.is_file();
    for name in [
        "src",
        "index.html",
        "vite.config.ts",
        "package.json",
        "pnpm-lock.yaml",
        "tsconfig.json",
    ] {
        println!("cargo:rerun-if-changed=web/{name}");
        if !rebuild {
            rebuild = newest(&web.join(name))? > index.metadata()?.modified()?;
        }
    }
    if rebuild {
        let vite = "node_modules/vite/bin/vite.js";
        assert!(
            web.join(vite).is_file(),
            "请先执行 pnpm --dir web install --frozen-lockfile 和 pnpm --dir web build"
        );
        let status = Command::new("node")
            .current_dir(web)
            .args([vite, "build"])
            .status()?;
        assert!(status.success(), "构建追踪页面失败");
    }
    println!("cargo:rerun-if-changed=web/dist");
    let mut assets = String::from(
        "pub(super) fn asset(name: &str) -> Option<(&'static str, &'static [u8])> {\nmatch name {\n",
    );
    let mut entries = fs::read_dir(dist.join("assets"))?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_str().expect("Vite asset names must be UTF-8");
        assert!(entry.file_type()?.is_file(), "Invalid asset: {name}");
        let mime = match path.extension().and_then(|ext| ext.to_str()) {
            Some("js") => "text/javascript; charset=utf-8",
            Some("css") => "text/css; charset=utf-8",
            Some("woff2") => "font/woff2",
            Some("txt") => "text/plain; charset=utf-8",
            _ => panic!("Unknown asset type: {name}"),
        };
        assets.push_str(&format!(
            "{name:?} => Some(({mime:?}, include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/web/dist/assets/\", {name:?})))),\n"
        ));
    }
    assets.push_str("_ => None,\n}\n}\n");
    let out = env::var_os("OUT_DIR").unwrap();
    fs::write(Path::new(&out).join("web_assets.rs"), assets)
}
