//! `vela-drm` — put Vela on the real panel.
//!
//! The implementation is unix-only (`/dev/dri`, `/dev/input`), so it lives in
//! `src/drm.rs` behind a `cfg`. On Windows this binary builds to a stub that
//! explains itself instead of failing the workspace build.

#[cfg(unix)]
mod drm;
#[cfg(unix)]
mod probe;

fn main() {
    #[cfg(unix)]
    drm::run();

    #[cfg(not(unix))]
    {
        eprintln!("vela-drm 只在 unix 上编译：它是给手机的 DRM/KMS + evdev 后端。");
        eprintln!(
            "交叉编译：cargo build --release --target aarch64-unknown-linux-musl -p vela-drm"
        );
        std::process::exit(2);
    }
}
