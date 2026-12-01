use std::{env, fs, path::PathBuf};
fn main() {
    println!("cargo:rerun-if-env-changed=RELEASE_VERSION");
    let version = env::var("RELEASE_VERSION")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").into());
    println!("cargo:rustc-env=PANEL_VERSION={version}");
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../..");
    let web = root.join("web/package.json");
    let dist = root.join("web/dist");
    println!("cargo:rerun-if-changed={}", dist.display());
    assert!(
        dist.join("index.html").is_file(),
        "缺少 web/dist/index.html，请先构建网页"
    );
    let theme = root.join("web/dist-theme/default-theme.zip");
    println!("cargo:rerun-if-changed={}", theme.display());
    assert!(
        theme.is_file(),
        "缺少 web/dist-theme/default-theme.zip，请先构建网页"
    );
    println!(
        "cargo:rustc-env=DEFAULT_THEME_ZIP={}",
        theme.canonicalize().unwrap().display()
    );
    let protocol = root.join("agent/protocol/VERSION");
    let agent = root.join("master/agent-release");
    for path in [&web, &protocol, &agent] {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    let package: serde_json::Value = serde_json::from_slice(&fs::read(web).unwrap()).unwrap();
    println!(
        "cargo:rustc-env=WEB_VERSION={}",
        package["version"].as_str().unwrap()
    );
    println!(
        "cargo:rustc-env=PROTOCOL_VERSION={}",
        fs::read_to_string(protocol).unwrap().trim()
    );
    let version = match fs::read_to_string(agent) {
        Ok(version) => version.trim().to_owned(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => "-".to_owned(),
        Err(error) => panic!("读取配套节点端版本失败: {error}"),
    };
    println!("cargo:rustc-env=AGENT_VERSION={version}");
}
