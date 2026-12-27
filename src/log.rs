//! Opt-in log: with the environment variable `LWKDOCK_LOG=1`, events go to
//! `%TEMP%\lwkdock.log`. Costs nothing when off.

use std::sync::OnceLock;

pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LWKDOCK_LOG").is_some())
}

pub fn write(msg: std::fmt::Arguments) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("lwkdock.log")) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let _ = writeln!(f, "{}.{:03} {}", t.as_secs() % 100000, t.subsec_millis(), msg);
    }
}

#[macro_export]
macro_rules! log {
    ($($t:tt)*) => {
        if $crate::log::enabled() {
            $crate::log::write(format_args!($($t)*));
        }
    };
}
