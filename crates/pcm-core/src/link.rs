//! The way to the router: how good the Wi-Fi is, and whose fault a slow
//! ping is, the Wi-Fi's (the router's) or the internet's.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

/// The main adapter's connection to the router.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Link {
    /// Wi-Fi, else a cable.
    pub wifi: bool,
    /// The signal's strength, dBm (about -30 beside the router, -80 far away).
    pub dbm: Option<i32>,
    /// The signal in %, where the driver doesn't tell its strength.
    #[serde(default)]
    pub quality: Option<u32>,
    pub channel: Option<u32>,
    /// The speed the adapter and the router agreed on, Mbit/s.
    pub mbps: Option<u32>,
    /// The usual ping of the last ten seconds to the router and to the
    /// chosen address; None: no answer, or not known yet.
    pub router_ms: Option<u32>,
    pub ping_ms: Option<u32>,
    /// The address was asked often enough to say it doesn't answer.
    pub asked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Good,
    Fair,
    Weak,
}

impl Link {
    /// The signal in %, as Windows counts it: -50 dBm and better is 100.
    pub fn percent(&self) -> Option<u32> {
        self.dbm.map(|d| ((d + 100) * 2).clamp(0, 100) as u32).or(self.quality)
    }

    fn weak(&self) -> bool {
        self.percent().is_some_and(|p| signal(p) == Signal::Weak)
    }
}

/// 66% (-67 dBm) is the usual limit for calls and games, 50% (-75) for browsing.
pub fn signal(percent: u32) -> Signal {
    match percent {
        66.. => Signal::Good,
        50..=65 => Signal::Fair,
        _ => Signal::Weak,
    }
}

/// The band of a channel, GHz. 6 GHz numbers its channels from 1 again: a
/// speed no 2.4 GHz link reaches, or a number 5 GHz doesn't have, tells it.
pub fn band(channel: u32, mbps: Option<u32>) -> Option<&'static str> {
    match channel {
        1..=14 if mbps.is_some_and(|m| m > 600) => Some("6"),
        1..=14 => Some("2.4"),
        36..=144 if channel.is_multiple_of(4) => Some("5"),
        149..=177 if channel % 4 == 1 => Some("5"),
        15..=233 => Some("6"),
        _ => None,
    }
}

/// Why the ping is high.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blame {
    /// The Wi-Fi signal is weak.
    Signal,
    /// The way to the router itself is slow.
    Router,
    /// The router answers at once: the delay is beyond it.
    Internet,
    /// The router answers, the address doesn't.
    NoAnswer,
}

/// A ping from here on is slow.
const SLOW_MS: u32 = 100;
/// A router at home answers within a few ms.
const ROUTER_SLOW_MS: u32 = 30;

/// Whose fault a slow ping is; None while it's fine, or when the router
/// doesn't answer pings (some don't): then there is nothing to compare.
pub fn blame(l: &Link) -> Option<Blame> {
    let router = l.router_ms?;
    match l.ping_ms {
        Some(ms) if ms < SLOW_MS => None,
        None if !l.asked => None,
        _ if router >= ROUTER_SLOW_MS && l.weak() => Some(Blame::Signal),
        _ if router >= ROUTER_SLOW_MS => Some(Blame::Router),
        Some(_) => Some(Blame::Internet),
        None => Some(Blame::NoAnswer),
    }
}

/// The last pings of an address: one late answer is no slow connection.
#[derive(Clone, Debug, Default)]
pub struct Recent(VecDeque<Option<u32>>);

impl Recent {
    const KEEP: usize = 5;
    const ENOUGH: usize = 3;

    pub fn add(&mut self, ms: Option<u32>) {
        self.0.push_back(ms);
        if self.0.len() > Self::KEEP {
            self.0.pop_front();
        }
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Asked often enough to judge.
    pub fn enough(&self) -> bool {
        self.0.len() >= Self::ENOUGH
    }

    /// The middle one, no answer counting as the slowest. None: most got
    /// no answer, or too few were sent.
    pub fn usual(&self) -> Option<u32> {
        if !self.enough() {
            return None;
        }
        let mut v: Vec<u32> = self.0.iter().map(|m| m.unwrap_or(u32::MAX)).collect();
        v.sort_unstable();
        Some(v[v.len() / 2]).filter(|m| *m != u32::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signals() {
        let pct = |dbm, quality| Link { dbm, quality, ..Link::default() }.percent();
        assert_eq!(pct(Some(-30), None), Some(100));
        assert_eq!((pct(Some(-75), None), pct(Some(-110), None)), (Some(50), Some(0)));
        assert_eq!(pct(None, Some(84)), Some(84), "a driver that tells only the quality");
        assert_eq!(pct(Some(-60), Some(99)), Some(80), "the measured one first");
        assert_eq!(pct(None, None), None);
        assert_eq!((signal(100), signal(66)), (Signal::Good, Signal::Good));
        assert_eq!((signal(65), signal(50), signal(49)), (Signal::Fair, Signal::Fair, Signal::Weak));
    }

    #[test]
    fn bands() {
        assert_eq!(band(6, Some(144)), Some("2.4"));
        assert_eq!(band(13, None), Some("2.4"));
        assert_eq!(band(5, Some(2402)), Some("6"));
        assert_eq!((band(36, None), band(100, None), band(149, None)), (Some("5"), Some("5"), Some("5")));
        assert_eq!((band(37, None), band(213, None)), (Some("6"), Some("6")));
        assert_eq!((band(0, None), band(500, None)), (None, None));
    }

    #[test]
    fn whose_fault() {
        let l = |dbm, router_ms, ping_ms| Link {
            wifi: true,
            dbm,
            router_ms,
            ping_ms,
            asked: true,
            ..Link::default()
        };
        assert_eq!(blame(&l(Some(-85), Some(40), Some(60))), None, "the ping is fine");
        assert_eq!(blame(&l(Some(-85), Some(40), Some(180))), Some(Blame::Signal));
        assert_eq!(blame(&l(Some(-50), Some(90), Some(180))), Some(Blame::Router));
        assert_eq!(blame(&l(None, Some(90), None)), Some(Blame::Router), "a cable");
        assert_eq!(blame(&l(Some(-85), Some(3), Some(180))), Some(Blame::Internet), "weak, but quick");
        assert_eq!(blame(&l(Some(-50), Some(3), None)), Some(Blame::NoAnswer));
        assert_eq!(blame(&l(Some(-50), None, Some(180))), None, "the router keeps silent");
        assert_eq!(blame(&Link { asked: false, ..l(None, Some(3), None) }), None, "just started");
    }

    #[test]
    fn the_usual_ping() {
        let mut r = Recent::default();
        r.add(Some(20));
        r.add(Some(400));
        assert_eq!((r.usual(), r.enough()), (None, false), "too few");
        r.add(Some(22));
        assert_eq!(r.usual(), Some(22), "one late answer");
        r.add(None);
        r.add(None);
        assert_eq!(r.usual(), Some(400));
        r.add(None);
        assert_eq!((r.usual(), r.enough()), (None, true), "three of five lost");
        r.clear();
        assert!(!r.enough());
    }
}
