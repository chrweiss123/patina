//! Limits: connection counts (total, per access key, per client address), the bandwidth of an
//! access key, and the brake that slows down failed attempts from a client address.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::time::{Duration, Instant};

/// What the brake and the per-address limits count a client by: its IPv4 address (also when
/// written IPv4-mapped, `::ffff:a.b.c.d`), or its IPv6 /64, since one subscriber usually gets a
/// whole /64.
pub fn client_key(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => IpAddr::V6((u128::from(v6) & !u128::from(u64::MAX)).into()),
        v4 => v4,
    }
}

/// The most client addresses the brake remembers; beyond, the oldest failures are forgotten
/// first. Bounded memory, and every failure is still recorded.
pub const BRAKE_ENTRIES: usize = 65_536;

/// Exponential brake per client address: every failure doubles the wait (from `base` up to
/// `max`). The failing connection gets its answer only after the wait, and for as long again
/// the address gets no answer at all. A success clears it.
pub struct Brake {
    base: Duration,
    max: Duration,
    entries: HashMap<IpAddr, Entry>,
    /// Addresses in the order of their failures; an item whose `seq` no longer matches its
    /// entry is stale and skipped.
    order: VecDeque<(IpAddr, u64)>,
    next: u64,
}

struct Entry {
    fails: u32,
    until: Instant,
    seq: u64,
}

impl Brake {
    pub fn new(base: Duration, max: Duration) -> Self {
        Self {
            base,
            max,
            entries: HashMap::new(),
            order: VecDeque::new(),
            next: 0,
        }
    }

    /// Whether `ip` must wait now.
    pub fn braked(&self, ip: IpAddr, now: Instant) -> bool {
        self.entries.get(&ip).is_some_and(|e| now < e.until)
    }

    /// Records a failure; returns how long `ip` is braked.
    pub fn fail(&mut self, ip: IpAddr, now: Instant) -> Duration {
        self.forget(now);
        let seq = self.next;
        self.next += 1;
        let entry = self.entries.entry(ip).or_insert(Entry {
            fails: 0,
            until: now,
            seq,
        });
        entry.fails = entry.fails.saturating_add(1);
        let wait = self
            .base
            .saturating_mul(1u32 << (entry.fails - 1).min(20))
            .min(self.max);
        entry.until = now + wait * 2;
        entry.seq = seq;
        self.order.push_back((ip, seq));
        while self.entries.len() > BRAKE_ENTRIES {
            self.drop_oldest();
        }
        if self.order.len() > 2 * BRAKE_ENTRIES {
            let entries = &self.entries;
            self.order
                .retain(|(ip, seq)| entries.get(ip).is_some_and(|e| e.seq == *seq));
        }
        wait
    }

    /// Forgets, oldest failure first, addresses whose brake ran out long ago.
    fn forget(&mut self, now: Instant) {
        let forget = self.max * 4;
        while let Some(&(ip, seq)) = self.order.front() {
            if let Some(e) = self.entries.get(&ip).filter(|e| e.seq == seq) {
                if now.saturating_duration_since(e.until) < forget {
                    break;
                }
                self.entries.remove(&ip);
            }
            self.order.pop_front();
        }
    }

    fn drop_oldest(&mut self) {
        while let Some((ip, seq)) = self.order.pop_front() {
            if self.entries.get(&ip).is_some_and(|e| e.seq == seq) {
                self.entries.remove(&ip);
                return;
            }
        }
    }

    pub fn succeed(&mut self, ip: IpAddr) {
        self.entries.remove(&ip);
    }

    /// How many addresses the brake remembers.
    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

/// A token bucket: `rate` bytes per second, bursts up to one second's worth.
pub struct Bucket {
    rate: u64,
    tokens: f64,
    last: Instant,
}

impl Bucket {
    pub fn new(rate: u64, now: Instant) -> Self {
        Self {
            rate,
            tokens: rate as f64,
            last: now,
        }
    }

    /// Takes `bytes`; returns how long the sender has to wait before it may go on.
    pub fn take(&mut self, bytes: usize, now: Instant) -> Duration {
        let elapsed = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = now;
        self.tokens = (self.tokens + elapsed * self.rate as f64).min(self.rate as f64);
        self.tokens -= bytes as f64;
        if self.tokens >= 0.0 {
            Duration::ZERO
        } else {
            Duration::from_secs_f64(-self.tokens / self.rate as f64)
        }
    }
}

/// Open connections counted by key; `try_add` refuses beyond `max` per key.
pub struct Counter<K> {
    counts: HashMap<K, usize>,
}

impl<K> Default for Counter<K> {
    fn default() -> Self {
        Self {
            counts: HashMap::new(),
        }
    }
}

impl<K: std::hash::Hash + Eq + Clone> Counter<K> {
    pub fn try_add(&mut self, key: &K, max: usize) -> bool {
        let count = self.counts.entry(key.clone()).or_insert(0);
        if *count >= max {
            return false;
        }
        *count += 1;
        true
    }

    pub fn remove(&mut self, key: &K) {
        if let Some(count) = self.counts.get_mut(key) {
            *count -= 1;
            if *count == 0 {
                self.counts.remove(key);
            }
        }
    }

    pub fn get(&self, key: &K) -> usize {
        self.counts.get(key).copied().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_brake_doubles_up_to_its_maximum_and_clears_on_success() {
        let ip: IpAddr = "192.0.2.1".parse().unwrap();
        let mut brake = Brake::new(Duration::from_secs(1), Duration::from_secs(5));
        let t = Instant::now();
        assert!(!brake.braked(ip, t));
        assert_eq!(brake.fail(ip, t), Duration::from_secs(1));
        assert!(brake.braked(ip, t));
        assert_eq!(brake.fail(ip, t), Duration::from_secs(2));
        assert_eq!(brake.fail(ip, t), Duration::from_secs(4));
        assert_eq!(brake.fail(ip, t), Duration::from_secs(5));
        assert!(brake.braked(ip, t + Duration::from_secs(9)));
        assert!(!brake.braked(ip, t + Duration::from_secs(10)));
        brake.succeed(ip);
        assert_eq!(brake.fail(ip, t), Duration::from_secs(1));
    }

    #[test]
    fn the_brake_remembers_a_bounded_number_of_addresses_oldest_out_first() {
        let mut brake = Brake::new(Duration::from_secs(60), Duration::from_secs(300));
        let t = Instant::now();
        let ip = |i: usize| IpAddr::from([10, (i >> 16) as u8, (i >> 8) as u8, i as u8]);
        for i in 0..BRAKE_ENTRIES + 10 {
            brake.fail(ip(i), t);
        }
        assert_eq!(brake.len(), BRAKE_ENTRIES);
        assert!(!brake.braked(ip(0), t) && !brake.braked(ip(9), t));
        assert!(brake.braked(ip(10), t) && brake.braked(ip(BRAKE_ENTRIES + 9), t));
        // A failure renews an address: it is no longer among the oldest.
        brake.fail(ip(10), t);
        brake.fail(ip(0), t);
        assert!(brake.braked(ip(10), t) && !brake.braked(ip(11), t));
        assert_eq!(brake.len(), BRAKE_ENTRIES);
    }

    #[test]
    fn clients_count_by_ipv4_address_or_ipv6_prefix() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert_eq!(client_key(ip("::ffff:192.0.2.1")), ip("192.0.2.1"));
        assert_eq!(client_key(ip("192.0.2.1")), ip("192.0.2.1"));
        assert_eq!(client_key(ip("2001:db8:1:2:aaaa::1")), ip("2001:db8:1:2::"));
        assert_eq!(
            client_key(ip("2001:db8:1:2:ffff:ffff:ffff:ffff")),
            client_key(ip("2001:db8:1:2::7"))
        );
        assert_ne!(client_key(ip("2001:db8:1:3::7")), ip("2001:db8:1:2::"));
    }

    #[test]
    fn the_bucket_lets_a_burst_through_and_then_paces() {
        let t = Instant::now();
        let mut bucket = Bucket::new(1000, t);
        assert_eq!(bucket.take(1000, t), Duration::ZERO);
        assert_eq!(bucket.take(500, t), Duration::from_millis(500));
        assert_eq!(bucket.take(0, t + Duration::from_secs(2)), Duration::ZERO);
    }

    #[test]
    fn the_counter_refuses_beyond_its_maximum() {
        let mut counter = Counter::default();
        assert!(counter.try_add(&"k", 2) && counter.try_add(&"k", 2));
        assert!(!counter.try_add(&"k", 2));
        counter.remove(&"k");
        assert!(counter.try_add(&"k", 2));
        assert_eq!(counter.get(&"x"), 0);
    }
}
