//! PC Monitor 2.0 core: the data model and every calculation that doesn't
//! need Windows, so it is tested anywhere. Readers of the real hardware live
//! in `pcm-win`; they hand raw numbers here.

pub mod battery_report;
pub mod config;
pub mod drain;
pub mod driver;
pub mod frames;
pub mod gpu_engines;
pub mod grid;
pub mod health;
pub mod history;
pub mod lag;
pub mod leak;
pub mod link;
pub mod merge;
pub mod model;
pub mod month;
pub mod nvme;
pub mod pregame;
pub mod processes;
pub mod rate;
pub mod sensors;
pub mod session;
pub mod smbios;
pub mod span;
pub mod ssd;
pub mod startup;
pub mod throttle;
pub mod update;
pub mod week;
