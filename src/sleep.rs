//! An async sleep on WASI's monotonic clock, which std already imports but doesn't expose.

#[cfg(target_family = "wasm")]
mod bindings {
    wit_bindgen::generate!({
        inline: r"
            package chunky-carved:clock;
            world clock {
                import wasi:clocks/monotonic-clock@0.3.0;
            }
            package wasi:clocks@0.3.0 {
                interface types {
                    type duration = u64;
                }
                interface monotonic-clock {
                    use types.{duration};
                    wait-for: async func(how-long: duration);
                }
            }
        ",
        world: "chunky-carved:clock/clock",
        generate_all,
    });
}

#[cfg(target_family = "wasm")]
pub async fn sleep_nanos(nanos: u64) {
    bindings::wasi::clocks::monotonic_clock::wait_for(nanos).await;
}

#[cfg(not(target_family = "wasm"))]
pub async fn sleep_nanos(_nanos: u64) {}

pub async fn sleep_millis(millis: u64) {
    sleep_nanos(millis.saturating_mul(1_000_000)).await;
}
