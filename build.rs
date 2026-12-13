//! 윈도우 대상이면 res/statbar.rc(아이콘·매니페스트·버전)를 windres 로 COFF 오브젝트로 만들어 링크한다.
//! windres 는 환경 변수 WINDRES, 없으면 llvm-mingw 기본 위치.
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=res");
    println!("cargo:rerun-if-env-changed=WINDRES");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let windres = std::env::var("WINDRES").unwrap_or_else(|_| {
        let home = std::env::var("HOME").unwrap_or_default();
        format!("{home}/.local/toolchains/llvm-mingw/bin/x86_64-w64-mingw32-windres")
    });
    let res = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("res");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("statbar-res.o");
    let st = Command::new(&windres)
        .arg("--include-dir")
        .arg(&res)
        .arg("-c")
        .arg("65001")
        .arg("-O")
        .arg("coff")
        .arg("-i")
        .arg(res.join("statbar.rc"))
        .arg("-o")
        .arg(&out)
        .status()
        .unwrap_or_else(|e| panic!("windres({windres}) 실행 실패: {e}"));
    assert!(st.success(), "windres 실패");
    println!("cargo:rustc-link-arg-bins={}", out.display());
}
