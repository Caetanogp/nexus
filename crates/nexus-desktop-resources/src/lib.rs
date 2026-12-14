//! Nexus Desktop's Resources page (sidebar › More › Resources): every session that holds something on this computer,
//! what each one uses, and the disk Nexus keeps. The design is the Resources design page (boards M1, S1–S3, R1–R4,
//! D1–D3, X1–X2).
//!
//! - [`sampling`]: samples the computer while the page is open, and keeps ten minutes of history.

pub mod sampling;
