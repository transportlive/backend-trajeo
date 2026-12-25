//! Notifications of a browser (Web Push, RFC 8030). The push service of the browser
//! carries them and cannot read them.

pub mod encryption;
pub mod sender;
pub mod subscription;
pub mod vapid;
