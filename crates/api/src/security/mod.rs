//! HTTP-level protection: rate limiting per client address and cross-site request rejection.

pub mod client_ip;
pub mod rate_limit;
pub mod same_origin;
