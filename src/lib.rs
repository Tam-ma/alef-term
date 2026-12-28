//! alef-term: a terminal emulator that renders Arabic correctly.
//!
//! The grid stores text in logical order exactly as the client program writes
//! it; bidi reordering and Arabic shaping happen at render time, so column
//! arithmetic in full-screen programs keeps working while Arabic still joins,
//! ligates and carries its diacritics.

#[cfg(feature = "app")]
pub mod app;
pub mod boxdraw;
pub mod color;
#[cfg(feature = "app")]
pub mod config;
#[cfg(feature = "app")]
pub mod commands;
#[cfg(feature = "app")]
pub mod cli;
#[cfg(feature = "app")]
mod clipboard;
#[cfg(feature = "app")]
pub mod input;
pub mod font;
#[cfg(feature = "app")]
mod frame;
#[cfg(feature = "app")]
pub mod gpu;
pub mod hash;
#[cfg(feature = "app")]
pub mod frame_hold;
pub mod grid;
#[cfg(feature = "app")]
pub mod keys;
pub mod kitty_graphics;
pub mod layout;
#[cfg(feature = "app")]
pub mod mouse;
#[cfg(feature = "app")]
pub mod notify;
#[cfg(feature = "app")]
pub mod picker;
#[cfg(feature = "app")]
pub mod pty;
pub mod render;
pub mod sixel;
pub mod scroll;
pub mod search;
pub mod selection;
#[cfg(feature = "app")]
pub mod shortcuts;
pub mod term;
