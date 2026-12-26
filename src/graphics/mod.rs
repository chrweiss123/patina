// SPDX-License-Identifier: GPL-3.0-or-later
//! Images in the terminal: the kitty graphics protocol and Sixel (see README, "Images").
//!
//! The PTY tap's scanner (`osc133.rs`) hands the bodies of `ESC _ G … ESC \` and
//! `ESC P … q … ESC \` to a pane's [`Receiver`]. Every finished command ends the read like a
//! shell mark does (`tap.rs`). In the next pass of the event loop it goes to the pane's
//! [`Decoder`], a thread of its own, and the pass ends, so the loop holds nothing on the
//! terminal while the image decodes (everything after the command is held back meanwhile).
//! Once it is decoded, the next pass applies it with the terminal locked ([`apply_guarded`]),
//! in the state right after its sequence.
//!
//! Placing an image stamps the cells it covers with an internal hyperlink
//! (`patina-image-<random>:<placement>:<row>:<column>`, the random part chosen per process so
//! a program cannot forge a stamp with an OSC 8 link), so the image moves with its cells
//! through scrolling and the history, and disappears where text overwrites them or an erase
//! clears them. The cells of one row share one stamp; its column is where the row was placed,
//! and a row whose cells were moved sideways since (deleting or inserting characters) is drawn
//! where they are now (see `paint.rs`). The view collects those cells while it
//! paints and draws the images over them; the text under an image counts as blank for
//! addresses and the search.
//!
//! Hard limits on sizes, pixels, pending data and memory (per pane and in total) keep a
//! program from using more than a bounded amount of memory and time; only direct
//! transmission is accepted (never a file or shared memory); replies are fixed texts with
//! numbers.

pub mod decode;
pub mod kitty;
pub mod paint;
pub mod sixel;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::{Cell, Hyperlink};
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::Handler;
use iced::advanced::image::Handle;

use decode::Rgba;
use kitty::{Action, Refusal};

/// The limits images are held to. [`Limits::DEFAULT`] in the program; the fuzz targets and
/// tests use smaller ones to reach the limit paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Longest side in pixels.
    pub max_side: u32,
    /// Most pixels of one image.
    pub max_pixels: u64,
    /// Most bytes of decoded payload of one transmission (and of raw Sixel data).
    pub max_pending: usize,
    /// Most bytes the PNG decoder may allocate for itself.
    pub png_alloc: usize,
    /// Decoded image memory per pane.
    pub pane_budget: usize,
    /// Decoded image memory of all panes together.
    pub global_budget: usize,
    /// Images per pane.
    pub max_images: usize,
    /// Placements per pane.
    pub max_placements: usize,
    /// Rows of one placement.
    pub max_rows: u32,
}

impl Limits {
    pub const DEFAULT: Self = Self {
        max_side: 10_000,
        max_pixels: 4096 * 4096,
        max_pending: 64 << 20,
        png_alloc: 80 << 20,
        pane_budget: 128 << 20,
        global_budget: 320 << 20,
        max_images: 512,
        max_placements: 4096,
        max_rows: 1000,
    };
}

/// Decoded image memory of all panes (bytes).
static GLOBAL: AtomicUsize = AtomicUsize::new(0);

#[cfg(any(test, fuzzing))]
/// Decoded image memory of all panes together, in bytes (for tests and measurements).
pub fn global_bytes() -> usize {
    GLOBAL.load(Ordering::Relaxed)
}

/// The start of the scheme of the internal hyperlinks that anchor images to cells.
const SCHEME_START: &str = "patina-image-";

/// The scheme of the image links of this process: `patina-image-<random>:`. A program can
/// print any OSC 8 link, but it cannot guess this one, so it cannot forge an image stamp.
fn scheme() -> &'static str {
    static SCHEME: OnceLock<String> = OnceLock::new();
    SCHEME.get_or_init(|| {
        use std::hash::{BuildHasher, Hasher};
        // `RandomState` is seeded from the system's random source.
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u32(std::process::id());
        format!("{SCHEME_START}{:016x}:", hasher.finish())
    })
}

/// The link stamped on the cells of `row` of a placement starting at `column`.
pub fn uri(placement: u64, row: u32, column: usize) -> String {
    format!("{}{placement}:{row}:{column}", scheme())
}

/// Whether a cell's link is an image stamp of this process (its text is covered by the image).
pub fn is_image_uri(uri: &str) -> bool {
    uri.starts_with(scheme())
}

/// The placement, image row and start column a cell's link names, if it is an image link.
/// The row and column are bounded far above what any placement or grid has, so arithmetic on
/// them cannot overflow.
pub fn parse_uri(uri: &str) -> Option<(u64, u32, usize)> {
    let mut parts = uri.strip_prefix(scheme())?.split(':');
    let placement = parts.next()?.parse().ok()?;
    let row = parts.next()?.parse().ok().filter(|row| *row <= MAX_ROW)?;
    let column = parts
        .next()?
        .parse()
        .ok()
        .filter(|column| *column <= MAX_COLUMN)?;
    parts.next().is_none().then_some((placement, row, column))
}

/// The largest row of a placement in an image link (any limits a pane may have).
const MAX_ROW: u32 = 1 << 20;
/// The largest start column in an image link.
const MAX_COLUMN: usize = 1 << 20;

/// The settings that decide whether a pane shows images.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PolicySetting {
    /// Panes that run locally.
    pub local: bool,
    /// Panes of a host, or with ssh/tsh in the foreground.
    pub ssh: bool,
}

impl Default for PolicySetting {
    fn default() -> Self {
        Self {
            local: true,
            ssh: false,
        }
    }
}

/// How long the answer "ssh runs in the foreground" is reused.
const REMOTE_CHECK: Duration = Duration::from_secs(1);

/// The image state of one pane, shared by its PTY reader, its event loop and the GUI.
#[derive(Clone)]
pub struct Shared(Arc<Inner>);

struct Inner {
    store: Mutex<Store>,
    local: AtomicBool,
    ssh: AtomicBool,
    /// The pane was opened for a host.
    remote: AtomicBool,
    /// The shell of the pane (0: none, as in tests).
    child: AtomicU32,
    /// Cell size in logical pixels: width << 16 | height.
    cell: AtomicU32,
    /// The last look at the foreground program: when, and whether it was ssh/tsh.
    foreground: Mutex<Option<(Instant, bool)>>,
    /// Carrying out a command panicked: images are off for this pane.
    failed: AtomicBool,
    limits: Limits,
}

impl Shared {
    pub fn new(policy: PolicySetting) -> Self {
        Self::with_limits(policy, Limits::DEFAULT, &GLOBAL)
    }

    /// With other limits and another global counter (tests, fuzzing).
    pub fn with_limits(
        policy: PolicySetting,
        limits: Limits,
        global: &'static AtomicUsize,
    ) -> Self {
        Self(Arc::new(Inner {
            store: Mutex::new(Store::new(limits, global)),
            local: AtomicBool::new(policy.local),
            ssh: AtomicBool::new(policy.ssh),
            remote: AtomicBool::new(false),
            child: AtomicU32::new(0),
            cell: AtomicU32::new((8 << 16) | 16),
            foreground: Mutex::new(None),
            failed: AtomicBool::new(false),
            limits,
        }))
    }

    pub fn limits(&self) -> Limits {
        self.0.limits
    }

    /// The images of this pane (lock order: the terminal first, then this).
    pub fn store(&self) -> MutexGuard<'_, Store> {
        self.0
            .store
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Decoded image memory of this pane, in bytes.
    #[cfg(any(test, fuzzing))]
    pub fn bytes(&self) -> usize {
        self.store().bytes
    }

    /// New settings; images the pane may no longer show are dropped.
    pub fn set_policy(&self, policy: PolicySetting) {
        self.0.local.store(policy.local, Ordering::Relaxed);
        self.0.ssh.store(policy.ssh, Ordering::Relaxed);
        if !self.allowed_now() {
            self.store().clear();
        }
    }

    /// The pane was opened for a host (its images follow the ssh setting).
    pub fn set_remote(&self, remote: bool) {
        self.0.remote.store(remote, Ordering::Relaxed);
    }

    pub fn set_child(&self, pid: u32) {
        self.0.child.store(pid, Ordering::Relaxed);
    }

    /// The cell size programs are told about (logical pixels).
    pub fn set_cell(&self, width: u16, height: u16) {
        self.0.cell.store(
            (u32::from(width) << 16) | u32::from(height),
            Ordering::Relaxed,
        );
    }

    fn cell(&self) -> (u32, u32) {
        let packed = self.0.cell.load(Ordering::Relaxed);
        ((packed >> 16).max(1), (packed & 0xffff).max(1))
    }

    /// Whether the pane may show images now (asked when an image starts).
    pub fn allowed_now(&self) -> bool {
        if self.0.failed.load(Ordering::Relaxed) {
            return false;
        }
        let local = self.0.local.load(Ordering::Relaxed);
        let ssh = self.0.ssh.load(Ordering::Relaxed);
        if local == ssh {
            return local;
        }
        if self.0.remote.load(Ordering::Relaxed) || self.foreground_is_remote() {
            ssh
        } else {
            local
        }
    }

    /// Whether ssh or tsh runs in the foreground of the pane (looked up at most once a second).
    fn foreground_is_remote(&self) -> bool {
        let pid = self.0.child.load(Ordering::Relaxed);
        if pid == 0 {
            return false;
        }
        let mut last = self
            .0
            .foreground
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let now = Instant::now();
        if let Some((at, remote)) = *last {
            if now.duration_since(at) < REMOTE_CHECK {
                return remote;
            }
        }
        // Any member of the foreground process group: in `cat cmds | ssh host` the leader is
        // `cat`, and it may have ended while ssh still runs.
        let remote = crate::session::foreground_argvs(pid)
            .iter()
            .any(|argv| follows_ssh(argv.as_slice()));
        *last = Some((now, remote));
        remote
    }

    /// Images are off for good in this pane (carrying out a command panicked).
    fn fail(&self) {
        self.0.failed.store(true, Ordering::Relaxed);
        self.store().clear();
    }
}

/// Programs in the foreground that may show another host's output without being ssh or tsh
/// themselves: terminal multiplexers (ssh may run in one of their windows, and tmux passes
/// Sixel images on) and `sshpass`.
const MAY_BE_REMOTE: &[&str] = &["tmux", "screen", "zellij", "byobu", "sshpass"];

/// Whether images under the foreground program `argv` follow the ssh setting: ssh/tsh to a
/// host, or a program of [`MAY_BE_REMOTE`]. (A script that runs ssh is not seen.)
fn follows_ssh(argv: &[String]) -> bool {
    if crate::picker::seen_connection(argv).is_some() {
        return true;
    }
    // tmux renames its client to `tmux: client (…)`: the program is the first word.
    let Some(first) = argv.first().and_then(|arg0| arg0.split([' ', ':']).next()) else {
        return false;
    };
    std::path::Path::new(first)
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            MAY_BE_REMOTE
                .iter()
                .any(|program| name.eq_ignore_ascii_case(program))
        })
}

/// One stored image.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub handle: Handle,
    bytes: usize,
    last_used: u64,
    /// The program's id for it (0: none, such as a Sixel image).
    client_id: u32,
    global: &'static AtomicUsize,
}

impl Drop for Image {
    fn drop(&mut self) {
        self.global.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

/// An image shown in the grid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub image: u64,
    /// The program's placement id (0: none).
    pub client_id: u32,
    /// Size on screen in cells (fractional: the image is drawn this large).
    pub size: (f32, f32),
    /// On the alternate screen.
    pub alt: bool,
}

impl Placement {
    /// The whole cells a row of it covers (cut off at the right edge of the grid when placed).
    pub fn columns(&self) -> usize {
        self.size.0.ceil() as usize
    }
}

/// The images and placements of one pane.
pub struct Store {
    images: HashMap<u64, Image>,
    by_client: HashMap<u32, u64>,
    /// Image numbers (`I`) to the id Patina picked.
    by_number: HashMap<u32, u32>,
    placements: HashMap<u64, Placement>,
    next_key: u64,
    tick: u64,
    next_client_id: u32,
    bytes: usize,
    limits: Limits,
    global: &'static AtomicUsize,
    /// When the grid was last scanned for placements that are gone (see `make_room`), and
    /// the bytes stored since then.
    last_collect: Option<Instant>,
    stored_since_collect: usize,
    /// Placements a delete or an eviction removed since the last command: `apply` gives the
    /// text under their cells back (see `clear_stamps`).
    removed: Vec<u64>,
    /// Scans so far (for tests).
    #[cfg(test)]
    collects: usize,
}

/// How often the grid is scanned at most when stored images take little memory each
/// (otherwise once per quarter of the pane's budget stored).
const COLLECT_EVERY: Duration = Duration::from_millis(250);

/// The ids Patina picks for images sent with a number (`I`) start here, far from the small
/// ids programs choose.
const FIRST_PICKED_ID: u32 = 1 << 31;

impl Store {
    fn new(limits: Limits, global: &'static AtomicUsize) -> Self {
        Self {
            images: HashMap::new(),
            by_client: HashMap::new(),
            by_number: HashMap::new(),
            placements: HashMap::new(),
            next_key: 1,
            tick: 0,
            next_client_id: FIRST_PICKED_ID,
            bytes: 0,
            limits,
            global,
            last_collect: None,
            stored_since_collect: 0,
            removed: Vec::new(),
            #[cfg(test)]
            collects: 0,
        }
    }

    #[cfg(any(test, fuzzing))]
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    #[cfg(any(test, fuzzing))]
    pub fn image_count(&self) -> usize {
        self.images.len()
    }

    #[cfg(any(test, fuzzing))]
    pub fn placement_count(&self) -> usize {
        self.placements.len()
    }

    #[cfg(any(test, fuzzing))]
    pub fn number_count(&self) -> usize {
        self.by_number.len()
    }

    /// Drops everything.
    pub fn clear(&mut self) {
        self.placements.clear();
        self.removed.clear();
        self.by_client.clear();
        self.by_number.clear();
        self.images.clear();
        self.bytes = 0;
    }

    /// A placement and its image, marked as used now.
    pub fn lookup(&mut self, placement: u64) -> Option<(Placement, &Image)> {
        let placement = *self.placements.get(&placement)?;
        self.tick += 1;
        let tick = self.tick;
        let image = self.images.get_mut(&placement.image)?;
        image.last_used = tick;
        Some((placement, image))
    }

    /// A fresh id for a transmission with image number `number` (`I`).
    fn id_for_number(&mut self, number: u32) -> u32 {
        loop {
            let id = self.next_client_id;
            self.next_client_id = self
                .next_client_id
                .checked_add(1)
                .unwrap_or(FIRST_PICKED_ID);
            if !self.by_client.contains_key(&id) {
                if self.by_number.len() >= self.limits.max_images {
                    // Numbers whose image is gone (refused or evicted before it was stored).
                    let by_client = &self.by_client;
                    self.by_number.retain(|_, id| by_client.contains_key(id));
                }
                self.by_number.insert(number, id);
                return id;
            }
        }
    }

    /// Stores an image (replacing one with the same program id and its placements). Older
    /// images are evicted to stay inside the budgets; `Err` if it cannot fit at all.
    fn insert(&mut self, rgba: Rgba, client_id: u32) -> Result<u64, Refusal> {
        let bytes = rgba.pixels.len();
        if bytes > self.limits.pane_budget || bytes > self.limits.global_budget {
            return Err(Refusal::TooBig);
        }
        if client_id != 0 {
            if let Some(old) = self.by_client.get(&client_id).copied() {
                self.remove_image(old);
            }
        }
        while self.bytes + bytes > self.limits.pane_budget
            || self.global.load(Ordering::Relaxed) + bytes > self.limits.global_budget
            || self.images.len() >= self.limits.max_images
        {
            if !self.evict_oldest() {
                return Err(Refusal::NoSpace);
            }
        }
        let key = self.next_key;
        self.next_key += 1;
        self.tick += 1;
        self.global.fetch_add(bytes, Ordering::Relaxed);
        self.bytes += bytes;
        self.stored_since_collect += bytes;
        let image = Image {
            width: rgba.width,
            height: rgba.height,
            handle: Handle::from_rgba(rgba.width, rgba.height, rgba.pixels),
            bytes,
            last_used: self.tick,
            client_id,
            global: self.global,
        };
        self.images.insert(key, image);
        if client_id != 0 {
            self.by_client.insert(client_id, key);
        }
        Ok(key)
    }

    /// Evicts the least recently used image with its placements. `false`: none left.
    fn evict_oldest(&mut self) -> bool {
        let Some(key) = self
            .images
            .iter()
            .min_by_key(|(_, image)| image.last_used)
            .map(|(key, _)| *key)
        else {
            return false;
        };
        self.remove_image(key);
        true
    }

    fn remove_image(&mut self, key: u64) {
        if let Some(image) = self.images.remove(&key) {
            self.bytes -= image.bytes;
            if image.client_id != 0 && self.by_client.get(&image.client_id) == Some(&key) {
                self.by_client.remove(&image.client_id);
                self.by_number.retain(|_, id| *id != image.client_id);
            }
        }
        self.drop_placements(|placement| placement.image != key);
    }

    /// Removes the placements `keep` refuses, and remembers them for `clear_stamps`.
    fn drop_placements(&mut self, mut keep: impl FnMut(&Placement) -> bool) {
        let removed = &mut self.removed;
        self.placements.retain(|key, placement| {
            let kept = keep(placement);
            if !kept {
                removed.push(*key);
            }
            kept
        });
    }

    fn add_placement(&mut self, placement: Placement) -> u64 {
        if placement.client_id != 0 {
            // A placement with the same ids replaces the old one.
            self.drop_placements(|old| {
                !(old.image == placement.image && old.client_id == placement.client_id)
            });
        }
        while self.placements.len() >= self.limits.max_placements {
            let Some(oldest) = self.placements.keys().min().copied() else {
                break;
            };
            self.placements.remove(&oldest);
            self.removed.push(oldest);
        }
        let key = self.next_key;
        self.next_key += 1;
        self.placements.insert(key, placement);
        key
    }

    /// The image a put or a delete names: by id, or by number (the newest with it).
    fn image_of(&self, id: u32, number: u32) -> Option<u64> {
        let id = if id != 0 {
            id
        } else {
            *self.by_number.get(&number)?
        };
        self.by_client.get(&id).copied()
    }

    /// Deletes what `a=d` names (see `kitty.rs`); `alt`: the alternate screen is active.
    /// Upper case also frees the image data that no placement shows any more.
    fn delete(&mut self, what: u8, id: u32, number: u32, placement: u32, alt: bool) {
        let free = what.is_ascii_uppercase();
        match what.to_ascii_lowercase() {
            b'a' => {
                self.drop_placements(|p| p.alt != alt);
                if free {
                    self.drop_unplaced(|_| true);
                }
            }
            kind @ (b'i' | b'n') => {
                let key = if kind == b'i' {
                    self.image_of(id, 0)
                } else {
                    self.image_of(0, number)
                };
                let Some(key) = key else {
                    return;
                };
                self.drop_placements(|p| {
                    !(p.image == key && (placement == 0 || p.client_id == placement))
                });
                if free && !self.placements.values().any(|p| p.image == key) {
                    self.remove_image(key);
                }
            }
            // Other kinds (by position, column, z-index, ...) are accepted and ignored.
            _ => {}
        }
    }

    /// Removes the images that no placement shows and `pick` selects.
    fn drop_unplaced(&mut self, pick: impl Fn(&Image) -> bool) {
        let placed: HashSet<u64> = self.placements.values().map(|p| p.image).collect();
        let unplaced: Vec<u64> = self
            .images
            .iter()
            .filter(|(key, image)| !placed.contains(key) && pick(image))
            .map(|(key, _)| *key)
            .collect();
        for key in unplaced {
            self.remove_image(key);
        }
    }

    /// Forgets the placements of the active screen whose cells are gone (overwritten,
    /// erased, out of the history), and the images without an id that nothing shows then.
    fn collect<T>(&mut self, term: &Term<T>) {
        #[cfg(test)]
        {
            self.collects += 1;
        }
        self.last_collect = Some(Instant::now());
        self.stored_since_collect = 0;
        let alt = term.mode().contains(TermMode::ALT_SCREEN);
        let mut live = HashSet::new();
        let grid = term.grid();
        let mut last: Option<Hyperlink> = None;
        for line in grid.topmost_line().0..=grid.bottommost_line().0 {
            let row = &grid[Line(line)];
            for column in 0..grid.columns() {
                let Some(link) = row[Column(column)].hyperlink() else {
                    continue;
                };
                if last.as_ref() == Some(&link) {
                    continue;
                }
                if let Some((placement, _, _)) = parse_uri(link.uri()) {
                    live.insert(placement);
                }
                last = Some(link);
            }
        }
        self.placements
            .retain(|key, placement| placement.alt != alt || live.contains(key));
        self.drop_unplaced(|image| image.client_id == 0);
    }
}

/// What a finished image command is (the scanner's cut).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cut {
    Kitty(kitty::Command),
    /// The data of a Sixel image.
    Sixel(Vec<u8>),
}

/// Collects image commands from the stream for the scanner (one per pane).
pub struct Receiver {
    shared: Option<Shared>,
    kitty: kitty::Receiver,
    sixel: Vec<u8>,
    sixel_over: bool,
    limits: Limits,
}

impl std::fmt::Debug for Receiver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Receiver").finish_non_exhaustive()
    }
}

impl Receiver {
    /// A receiver for a pane; `None`: images are never accepted (as for scanners in tests).
    pub fn new(shared: Option<Shared>) -> Self {
        let limits = shared.as_ref().map_or(Limits::DEFAULT, Shared::limits);
        Self {
            shared,
            kitty: kitty::Receiver::new(limits),
            sixel: Vec::new(),
            sixel_over: false,
            limits,
        }
    }

    fn allowed(&self) -> bool {
        self.shared.as_ref().is_some_and(Shared::allowed_now)
    }

    #[cfg(any(test, fuzzing))]
    /// Bytes held for commands in progress (for tests and measurements).
    pub fn pending_bytes(&self) -> usize {
        self.kitty.pending_bytes() + self.sixel.capacity()
    }

    /// `ESC _ G` was seen: `false` if images are off (the body is then skipped).
    pub fn apc_start(&mut self) -> bool {
        if !self.allowed() {
            self.kitty.reset();
            return false;
        }
        self.kitty.start();
        true
    }

    pub fn apc_data(&mut self, bytes: &[u8]) {
        self.kitty.data(bytes);
    }

    pub fn apc_end(&mut self) -> Option<Cut> {
        self.kitty.end().map(Cut::Kitty)
    }

    pub fn apc_abort(&mut self) {
        self.kitty.abort();
    }

    /// `ESC P … q` was seen: `false` if images are off.
    pub fn sixel_start(&mut self) -> bool {
        self.sixel = Vec::new();
        self.sixel_over = false;
        self.allowed()
    }

    pub fn sixel_data(&mut self, bytes: &[u8]) {
        if self.sixel_over {
            return;
        }
        if self.sixel.len() + bytes.len() > self.limits.max_pending {
            self.sixel_over = true;
            self.sixel = Vec::new();
            return;
        }
        self.sixel.extend_from_slice(bytes);
    }

    pub fn sixel_end(&mut self) -> Option<Cut> {
        let body = std::mem::take(&mut self.sixel);
        (!self.sixel_over && !body.is_empty()).then_some(Cut::Sixel(body))
    }

    pub fn sixel_abort(&mut self) {
        self.sixel = Vec::new();
    }
}

/// A command decoded and ready to be applied to the terminal.
pub struct Prepared {
    control: Option<kitty::Control>,
    /// The decoded image (for a transmission or a Sixel image), or why there is none.
    image: Result<Option<Rgba>, Refusal>,
}

impl Prepared {
    /// The decoded image, if any (for the fuzz targets).
    #[cfg(any(test, fuzzing))]
    pub fn image(&self) -> Option<&Rgba> {
        self.image.as_ref().ok().and_then(Option::as_ref)
    }
}

/// Decodes a command's image; no lock is held (this may take a while for a large PNG).
pub fn prepare(cut: Cut, limits: &Limits) -> Prepared {
    match cut {
        Cut::Sixel(body) => Prepared {
            control: None,
            image: Ok(sixel::decode(&body, limits)),
        },
        Cut::Kitty(command) => {
            let control = command.control;
            let image = match (control.action, command.payload) {
                (_, Err(refusal)) => Err(refusal),
                (Action::Transmit | Action::TransmitDisplay | Action::Query, Ok(payload)) => {
                    decode_kitty(&control, payload, limits).map(Some)
                }
                (_, Ok(_)) => Ok(None),
            };
            Prepared {
                control: Some(control),
                image,
            }
        }
    }
}

/// Pixels of a kitty transmission.
fn decode_kitty(
    control: &kitty::Control,
    payload: Vec<u8>,
    limits: &Limits,
) -> Result<Rgba, Refusal> {
    let bytes_per_pixel = match control.format {
        24 => 3,
        32 => 4,
        100 => 0,
        _ => return Err(Refusal::Format),
    };
    let expected = if bytes_per_pixel == 0 {
        limits.max_pending
    } else {
        decode::check_size(control.width, control.height, limits)?;
        control.width as usize * control.height as usize * bytes_per_pixel
    };
    let data = if control.zlib {
        decode::inflate(&payload, expected)?
    } else {
        payload
    };
    let rgba = if bytes_per_pixel == 0 {
        decode::png(&data, limits)?
    } else {
        decode::raw(data, control.width, control.height, bytes_per_pixel, limits)?
    };
    Ok(rgba)
}

/// Where the cursor goes after an image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum After {
    /// kitty: right of the image on its last row.
    Right,
    /// Sixel: the start column on the image's last row.
    Start,
    /// `C=1`: where it was.
    Stay,
}

/// Carries out a prepared command with the terminal locked; returns the reply for the
/// program, if one is due. `place`: the terminal is in the state right after the command
/// (not so inside a synchronized update the tap could not split), so images may be placed.
pub fn apply<T: EventListener>(
    shared: &Shared,
    term: &mut Term<T>,
    prepared: Prepared,
    place: bool,
) -> Option<String> {
    let cell = shared.cell();
    let mut store = shared.store();
    let reply = carry_out(&mut store, term, prepared, place, cell);
    if !store.removed.is_empty() {
        let removed: HashSet<u64> = store.removed.drain(..).collect();
        clear_stamps(term, &removed);
    }
    reply
}

/// Gives the text under removed placements back: their stamps go from the cells, so copy,
/// search and links read the text that is shown again. Only the screen lines are looked at
/// (a delete or an eviction may come with every frame of an animation; a whole history scan
/// each time would hold the terminal too long). Stamps left in the history keep their text
/// out of copies, which is the safe side.
fn clear_stamps<T>(term: &mut Term<T>, removed: &HashSet<u64>) {
    let columns = term.columns();
    let grid = term.grid_mut();
    for line in 0..grid.screen_lines() {
        let row = &mut grid[Line(line as i32)];
        for column in 0..columns {
            let cell = &mut row[Column(column)];
            let gone = cell
                .hyperlink()
                .and_then(|link| parse_uri(link.uri()))
                .is_some_and(|(placement, _, _)| removed.contains(&placement));
            if gone {
                cell.set_hyperlink(None);
            }
        }
    }
}

/// `apply` without the clean-up of removed placements.
fn carry_out<T: EventListener>(
    store: &mut Store,
    term: &mut Term<T>,
    prepared: Prepared,
    place: bool,
    cell: (u32, u32),
) -> Option<String> {
    let Some(control) = prepared.control else {
        // Sixel: shown, never answered.
        if let Ok(Some(rgba)) = prepared.image {
            make_room(store, term, rgba.pixels.len());
            if let Ok(key) = store.insert(rgba, 0) {
                if place {
                    place_image(term, store, key, 0, (0, 0), After::Start, cell);
                }
            }
        }
        return None;
    };
    if control.action == Action::Delete {
        let alt = term.mode().contains(TermMode::ALT_SCREEN);
        store.delete(
            control.delete,
            control.id,
            control.number,
            control.placement,
            alt,
        );
        // kitty never answers a delete.
        return None;
    }
    let mut id = control.id;
    let result = (|| {
        if control.id != 0 && control.number != 0 {
            return Err(Refusal::BadControl);
        }
        match control.action {
            Action::Query => prepared.image.map(|_| ()),
            Action::Transmit | Action::TransmitDisplay => {
                let rgba = prepared.image?.ok_or(Refusal::Data)?;
                if control.number != 0 {
                    id = store.id_for_number(control.number);
                }
                make_room(store, term, rgba.pixels.len());
                let key = store.insert(rgba, id)?;
                if control.action == Action::TransmitDisplay && place {
                    put(term, store, key, &control, cell);
                }
                Ok(())
            }
            Action::Put => {
                let key = store
                    .image_of(control.id, control.number)
                    .ok_or(Refusal::NotFound)?;
                id = store.images.get(&key).map_or(id, |image| image.client_id);
                if place {
                    put(term, store, key, &control, cell);
                }
                Ok(())
            }
            Action::Delete | Action::Unsupported => Err(Refusal::Action),
        }
    })();
    kitty::reply(&control, id, result)
}

/// Before an image of `bytes` is stored: if storing it would evict an image, forget the
/// placements whose cells are gone first, so evicting hits garbage first. That scans the
/// whole grid with the terminal locked, so it is done at most once per quarter of the
/// pane's budget stored, or after [`COLLECT_EVERY`] (a flood of tiny images while large ones
/// fill the budget would scan for every image otherwise).
fn make_room<T>(store: &mut Store, term: &Term<T>, bytes: usize) {
    let would_evict = store.bytes + bytes > store.limits.pane_budget
        || store.global.load(Ordering::Relaxed) + bytes > store.limits.global_budget
        || store.images.len() >= store.limits.max_images;
    let due = store.stored_since_collect + bytes >= store.limits.pane_budget / 4
        || store
            .last_collect
            .is_none_or(|at| at.elapsed() >= COLLECT_EVERY);
    if would_evict && due {
        store.collect(term);
    }
}

fn put<T: EventListener>(
    term: &mut Term<T>,
    store: &mut Store,
    key: u64,
    control: &kitty::Control,
    cell: (u32, u32),
) {
    let after = if control.keep_cursor {
        After::Stay
    } else {
        After::Right
    };
    place_image(
        term,
        store,
        key,
        control.placement,
        (control.columns, control.rows),
        after,
        cell,
    );
}

/// The size on screen in cells: whole cells covered, and the exact size the image is drawn
/// at. `requested`: columns and rows asked for (0: from the pixel size, keeping the aspect).
fn cell_size(
    pixels: (u32, u32),
    requested: (u32, u32),
    cell: (u32, u32),
) -> ((u32, u32), (f32, f32)) {
    let (w, h) = (pixels.0.max(1) as f32, pixels.1.max(1) as f32);
    let (cw, ch) = (cell.0.max(1) as f32, cell.1.max(1) as f32);
    let size = match requested {
        (0, 0) => (w / cw, h / ch),
        (c, 0) => (c as f32, c as f32 * cw * h / w / ch),
        (0, r) => (r as f32 * ch * w / h / cw, r as f32),
        (c, r) => (c as f32, r as f32),
    };
    // Bounded, so the whole cells below stay small numbers.
    let size = (size.0.clamp(0.01, 100_000.0), size.1.clamp(0.01, 100_000.0));
    let covered = (size.0.ceil() as u32, size.1.ceil() as u32);
    (covered, size)
}

/// Shows an image at the cursor: stamps the cells it covers (scrolling like text does,
/// unless the cursor stays) and moves the cursor after it.
fn place_image<T: EventListener>(
    term: &mut Term<T>,
    store: &mut Store,
    key: u64,
    client_placement: u32,
    requested: (u32, u32),
    after: After,
    cell: (u32, u32),
) {
    let Some(image) = store.images.get(&key) else {
        return;
    };
    let ((columns, rows), size) = cell_size((image.width, image.height), requested, cell);
    let rows = rows.clamp(1, store.limits.max_rows);
    let alt = term.mode().contains(TermMode::ALT_SCREEN);
    let placement = store.add_placement(Placement {
        image: key,
        client_id: client_placement,
        size,
        alt,
    });
    let start = term.grid().cursor.point;
    let col0 = start.column.0;
    let last_column = term.columns().saturating_sub(1);
    // Cut off at the right edge of the grid.
    let visible = (columns as usize).clamp(1, term.columns().saturating_sub(col0).max(1));
    let screen = term.screen_lines() as i32;
    let mut line = start.line.0;
    for row in 0..rows {
        if row > 0 {
            if after == After::Stay {
                line += 1;
                if line >= screen {
                    break;
                }
            } else {
                term.linefeed();
                line = term.grid().cursor.point.line.0;
            }
        }
        let uri = uri(placement, row, col0);
        // One link for the whole row: cells without other extras share it (one allocation
        // per row, not per cell); the others get it added to theirs.
        let mut stamp = Cell::default();
        stamp.set_hyperlink(Some(Hyperlink::new(Some(uri.clone()), uri)));
        let grid_row = &mut term.grid_mut()[Line(line)];
        for column in col0..(col0 + visible).min(last_column + 1) {
            let cell = &mut grid_row[Column(column)];
            if cell.zerowidth().is_none_or(<[char]>::is_empty) && cell.underline_color().is_none() {
                cell.extra.clone_from(&stamp.extra);
            } else {
                cell.set_hyperlink(stamp.hyperlink());
            }
        }
    }
    let cursor = &mut term.grid_mut().cursor;
    // The column is set directly: `goto_col` would move the line in origin mode.
    match after {
        After::Stay => cursor.point = start,
        After::Right => {
            cursor.point.column = Column((col0 + columns as usize).min(last_column));
        }
        After::Start => cursor.point.column = Column(col0),
    }
    cursor.input_needs_wrap = false;
}

/// Applies a decoded command with the terminal locked (see [`apply`]). A panic in here turns
/// images off for the pane (and is logged) instead of ending the event loop. Returns the
/// reply for the program, if one is due.
pub fn apply_guarded<T: EventListener>(
    shared: &Shared,
    term: &FairMutex<Term<T>>,
    prepared: Prepared,
    place: bool,
) -> Option<String> {
    if shared.0.failed.load(Ordering::Relaxed) {
        return None;
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut term = term.lock_unfair();
        apply(shared, &mut term, prepared, place)
    }));
    result.unwrap_or_else(|_| {
        failed(shared);
        None
    })
}

fn failed(shared: &Shared) {
    shared.fail();
    log::error!(target: "patina::graphics", "showing an image failed; images are off for this pane");
}

/// Calls its function when dropped.
struct WakeOnDrop(Arc<dyn Fn() + Send + Sync>);

impl Drop for WakeOnDrop {
    fn drop(&mut self) {
        (self.0)();
    }
}

/// The answer of [`Decoder::take`].
pub enum Decoded {
    /// Still decoding.
    Pending,
    /// Done; `None`: nothing to apply (decoding failed, images are off for the pane now).
    Done(Option<Prepared>),
}

/// A command handed to the decoder's thread, with its number.
type Job = (u64, Cut);
/// A decoded command with its number (`None`: decoding panicked).
type Outcome = (u64, Option<Prepared>);

/// Decodes the image commands of one pane on a thread of its own (started with the first
/// image), so the terminal's event loop never decodes while it holds its lease on the
/// terminal: a large PNG or Sixel image takes a while, and the GUI waits for that lease.
/// One command at a time: the PTY tap holds everything after it back until it is applied.
pub struct Decoder {
    shared: Shared,
    /// Called on the decoder's thread when a command is decoded (asks for another pass).
    wake: Arc<dyn Fn() + Send + Sync>,
    worker: Option<(mpsc::Sender<Job>, mpsc::Receiver<Outcome>)>,
    /// The number of the command being decoded.
    current: Option<u64>,
    next: u64,
}

impl Decoder {
    pub fn new(shared: Shared, wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            shared,
            wake: Arc::new(wake),
            worker: None,
            current: None,
            next: 0,
        }
    }

    /// Starts decoding `cut`. `false`: it cannot be (images are off for the pane, or there is
    /// no thread for it), the command is dropped.
    pub fn start(&mut self, cut: Cut) -> bool {
        if self.shared.0.failed.load(Ordering::Relaxed) {
            return false;
        }
        if self.worker.is_none() {
            self.worker = self.spawn();
        }
        let Some((jobs, _)) = &self.worker else {
            return false;
        };
        let number = self.next;
        self.next += 1;
        if jobs.send((number, cut)).is_err() {
            self.worker = None;
            return false;
        }
        self.current = Some(number);
        true
    }

    fn spawn(&self) -> Option<(mpsc::Sender<Job>, mpsc::Receiver<Outcome>)> {
        let (jobs_tx, jobs) = mpsc::channel::<Job>();
        let (outcomes, outcomes_rx) = mpsc::channel::<Outcome>();
        let limits = self.shared.limits();
        let wake = self.wake.clone();
        let spawned = std::thread::Builder::new()
            .name("patina-images".to_owned())
            .spawn(move || {
                // Should the thread ever end early, the loop still gets its pass (and finds the
                // decoder gone instead of waiting for it with the PTY paused).
                let _wake_at_end = WakeOnDrop(wake.clone());
                // Ends when the pane goes (its decoder drops the sender).
                for (number, cut) in jobs {
                    let prepared = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        prepare(cut, &limits)
                    }))
                    .ok();
                    if outcomes.send((number, prepared)).is_err() {
                        break;
                    }
                    wake();
                }
            });
        match spawned {
            Ok(_) => Some((jobs_tx, outcomes_rx)),
            Err(err) => {
                log::warn!(target: "patina::graphics", "no thread to decode images ({:?})", err.kind());
                None
            }
        }
    }

    /// The command started last, once it is decoded.
    pub fn take(&mut self) -> Decoded {
        let (Some(current), Some((_, outcomes))) = (self.current, &self.worker) else {
            self.current = None;
            return Decoded::Done(None);
        };
        loop {
            match outcomes.try_recv() {
                Ok((number, prepared)) if number == current => {
                    self.current = None;
                    if prepared.is_none() {
                        failed(&self.shared);
                    }
                    return Decoded::Done(prepared);
                }
                // One that was abandoned.
                Ok(_) => {}
                Err(mpsc::TryRecvError::Empty) => return Decoded::Pending,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.current = None;
                    return Decoded::Done(None);
                }
            }
        }
    }

    /// Forgets the command being decoded (its result is dropped when it comes).
    pub fn abandon(&mut self) {
        self.current = None;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::search::tests::{term_with_history, Quiet};

    /// A counter of its own per test, so tests running at the same time do not disturb it.
    pub(crate) fn counter() -> &'static AtomicUsize {
        Box::leak(Box::new(AtomicUsize::new(0)))
    }

    fn rgba(width: u32, height: u32) -> Rgba {
        Rgba {
            width,
            height,
            pixels: vec![0x80; (width * height * 4) as usize],
        }
    }

    fn store(limits: Limits) -> (Store, &'static AtomicUsize) {
        let global = counter();
        (Store::new(limits, global), global)
    }

    #[test]
    fn uris_round_trip_and_others_are_not_images() {
        assert_eq!(parse_uri(&uri(7, 3, 12)), Some((7, 3, 12)));
        let scheme = scheme();
        assert!(scheme.starts_with(SCHEME_START) && scheme.len() == SCHEME_START.len() + 17);
        for other in [
            "https://x".to_owned(),
            scheme.to_owned(),
            format!("{scheme}1:2"),
            format!("{scheme}1:2:3:4"),
            format!("{scheme}a:2:3"),
            format!("{scheme}1:4294967295:0"),
            format!("{scheme}1:0:99999999"),
            // The scheme without this process's number: what a program could print.
            "patina-image:1:2:3".to_owned(),
            "patina-image-0000000000000000:1:2:3".to_owned(),
        ] {
            assert_eq!(parse_uri(&other), None, "{other}");
        }
        assert!(is_image_uri(&uri(1, 2, 3)));
        assert!(!is_image_uri("patina-image:1:2:3"));
    }

    #[test]
    fn a_program_cannot_forge_an_image_stamp_with_an_osc_8_link() {
        let mut term = term_with_history(4, 20, 10, "");
        crate::search::tests::feed(
            &mut term,
            "\x1b]8;;patina-image:1:0:0\x1b\\X\x1b]8;;patina-image-0123456789abcdef:1:0:0\x1b\\Y",
        );
        let mut runs = paint::Runs::default();
        for column in 0..2 {
            runs.cell(0, column, &term.grid()[Line(0)][Column(column)]);
        }
        assert!(runs.is_empty());
    }

    #[test]
    fn budgets_evict_the_least_recently_used_and_the_counter_follows() {
        let limits = Limits {
            pane_budget: 1000,
            ..Limits::DEFAULT
        };
        let (mut store, global) = store(limits);
        let a = store.insert(rgba(10, 10), 1).unwrap(); // 400 bytes
        let b = store.insert(rgba(10, 10), 2).unwrap();
        let pa = store.add_placement(Placement {
            image: a,
            client_id: 0,
            size: (1.0, 1.0),
            alt: false,
        });
        // Using `a` makes `b` the oldest.
        assert!(store.lookup(pa).is_some());
        assert_eq!(global.load(Ordering::Relaxed), 800);
        let c = store.insert(rgba(10, 10), 3).unwrap();
        assert!(store.images.contains_key(&a) && store.images.contains_key(&c));
        assert!(!store.images.contains_key(&b));
        assert_eq!((store.bytes(), global.load(Ordering::Relaxed)), (800, 800));
        // Too big for the pane at all.
        assert_eq!(store.insert(rgba(20, 20), 4).err(), Some(Refusal::TooBig));
        // The same id replaces the image and its placements.
        store.insert(rgba(5, 5), 1).unwrap();
        assert_eq!(store.placement_count(), 0);
        store.clear();
        assert_eq!((store.bytes(), global.load(Ordering::Relaxed)), (0, 0));
    }

    #[test]
    fn the_global_budget_is_shared_and_refuses_when_full() {
        let limits = Limits {
            global_budget: 1000,
            ..Limits::DEFAULT
        };
        let global = counter();
        let mut first = Store::new(limits, global);
        let mut second = Store::new(limits, global);
        first.insert(rgba(10, 10), 0).unwrap();
        first.insert(rgba(10, 10), 0).unwrap();
        // The second pane evicts its own images only; it has none, so it is refused.
        assert_eq!(second.insert(rgba(10, 10), 0).err(), Some(Refusal::NoSpace));
        assert_eq!(first.image_count(), 2);
        drop(first);
        assert_eq!(global.load(Ordering::Relaxed), 0);
        assert!(second.insert(rgba(10, 10), 0).is_ok());
    }

    #[test]
    fn image_and_placement_counts_are_capped() {
        let limits = Limits {
            max_images: 3,
            max_placements: 2,
            ..Limits::DEFAULT
        };
        let (mut store, _) = store(limits);
        for id in 1..=5 {
            store.insert(rgba(1, 1), id).unwrap();
        }
        assert_eq!(store.image_count(), 3);
        let image = store.image_of(5, 0).unwrap();
        for _ in 0..5 {
            store.add_placement(Placement {
                image,
                client_id: 0,
                size: (1.0, 1.0),
                alt: false,
            });
        }
        assert_eq!(store.placement_count(), 2);
    }

    #[test]
    fn deletes_follow_the_screen_and_the_ids() {
        let (mut store, _) = store(Limits::DEFAULT);
        let a = store.insert(rgba(1, 1), 1).unwrap();
        let b = store.insert(rgba(1, 1), 2).unwrap();
        let place = |store: &mut Store, image, client_id, alt| {
            store.add_placement(Placement {
                image,
                client_id,
                size: (1.0, 1.0),
                alt,
            })
        };
        place(&mut store, a, 1, false);
        place(&mut store, a, 2, false);
        place(&mut store, b, 0, true);
        // By id and placement id; lower case keeps the data.
        store.delete(b'i', 1, 0, 2, false);
        assert_eq!(store.placement_count(), 2);
        store.delete(b'i', 1, 0, 0, false);
        assert_eq!((store.placement_count(), store.image_count()), (1, 2));
        store.delete(b'I', 1, 0, 0, false);
        assert_eq!(store.image_count(), 1);
        // `a` deletes the active screen's placements only.
        store.delete(b'a', 0, 0, 0, false);
        assert_eq!(store.placement_count(), 1);
        store.delete(b'A', 0, 0, 0, true);
        assert_eq!((store.placement_count(), store.image_count()), (0, 0));
        // Unknown ids and kinds do nothing.
        store.delete(b'i', 99, 0, 0, false);
        store.delete(b'x', 0, 0, 0, false);
    }

    fn shared() -> Shared {
        Shared::with_limits(PolicySetting::default(), Limits::DEFAULT, counter())
    }

    fn kitty(body: &[u8]) -> Cut {
        let mut receiver = kitty::Receiver::new(Limits::DEFAULT);
        receiver.start();
        receiver.data(body);
        Cut::Kitty(receiver.end().expect("a command"))
    }

    fn run(shared: &Shared, term: &mut Term<Quiet>, cut: Cut) -> Option<String> {
        let prepared = prepare(cut, &shared.limits());
        apply(shared, term, prepared, true)
    }

    /// The placement stamped at a cell (line relative to the screen top).
    fn stamp(term: &Term<Quiet>, line: i32, column: usize) -> Option<(u64, u32, usize)> {
        term.grid()[Line(line)][Column(column)]
            .hyperlink()
            .and_then(|link| parse_uri(link.uri()))
    }

    /// A 16x32-pixel RGBA image (2 x 2 cells of 8 x 16) with id 4, shown; `extra` keys
    /// come after (and override) these.
    fn image_command(extra: &str) -> Cut {
        let mut body = b"a=T,f=32,s=16,v=32,i=4".to_vec();
        if !extra.is_empty() {
            body.push(b',');
            body.extend_from_slice(extra.as_bytes());
        }
        body.push(b';');
        body.extend(b64(&[0x80; 16 * 32 * 4]));
        kitty(&body)
    }

    #[test]
    fn a_displayed_image_covers_its_cells_and_moves_the_cursor_after_it() {
        let shared = shared();
        let mut term = term_with_history(10, 20, 100, "ab");
        let reply = run(&shared, &mut term, image_command(""));
        assert_eq!(reply.as_deref(), Some("\x1b_Gi=4;OK\x1b\\"));
        let first = stamp(&term, 0, 2).expect("stamped");
        assert_eq!((first.1, first.2), (0, 2));
        assert_eq!(stamp(&term, 1, 3).map(|s| s.1), Some(1));
        assert_eq!(stamp(&term, 0, 4), None);
        assert_eq!(stamp(&term, 2, 2), None);
        let cursor = term.grid().cursor.point;
        assert_eq!((cursor.line.0, cursor.column.0), (1, 4));
        // Text written over a cell removes the image there.
        crate::search::tests::feed(&mut term, "\x1b[1;3HX");
        assert_eq!(stamp(&term, 0, 2), None);
        assert!(stamp(&term, 0, 3).is_some());
        // An erase of the screen clears every stamp.
        crate::search::tests::feed(&mut term, "\x1b[2J");
        assert_eq!(stamp(&term, 1, 3), None);
    }

    #[test]
    fn deleting_an_image_gives_its_cells_text_back() {
        use alacritty_terminal::index::Point;
        let row_text = |term: &Term<Quiet>| {
            crate::selection_text::range_text(
                term,
                Point::new(Line(0), Column(0)),
                Point::new(Line(0), Column(5)),
            )
        };
        // Deleted by id.
        let shared = shared();
        let mut term = term_with_history(10, 20, 100, "secret\r");
        run(&shared, &mut term, image_command("c=6,r=1,C=1,i=5"));
        assert!(stamp(&term, 0, 0).is_some() && stamp(&term, 0, 5).is_some());
        assert_eq!(row_text(&term).trim(), "", "the image hides the text");
        run(&shared, &mut term, kitty(b"a=d,d=i,i=5"));
        assert_eq!(stamp(&term, 0, 0), None);
        assert_eq!(stamp(&term, 0, 5), None);
        assert_eq!(row_text(&term), "secret");
        // Deleted with all of the screen's placements.
        let shared = self::shared();
        let mut term = term_with_history(10, 20, 100, "secret\r");
        run(&shared, &mut term, image_command("c=6,r=1,C=1,i=5"));
        run(&shared, &mut term, kitty(b"a=d,d=a"));
        assert_eq!(stamp(&term, 0, 0), None);
        assert_eq!(row_text(&term), "secret");
        // Evicted by a newer image: the older one's cells get their text back, the newer
        // one keeps its stamps.
        let limits = Limits {
            pane_budget: 3000,
            ..Limits::DEFAULT
        };
        let shared = Shared::with_limits(PolicySetting::default(), limits, counter());
        let mut term = term_with_history(10, 20, 100, "secret\r");
        run(&shared, &mut term, image_command("c=6,r=1,C=1,i=5"));
        crate::search::tests::feed(&mut term, "\x1b[4;1H");
        run(&shared, &mut term, image_command("c=2,r=1,C=1,i=6"));
        assert_eq!(shared.store().image_count(), 1);
        assert_eq!(stamp(&term, 0, 0), None);
        assert_eq!(row_text(&term), "secret");
        assert!(stamp(&term, 3, 0).is_some());
    }

    #[test]
    fn the_cells_of_a_row_share_one_stamp() {
        let shared = shared();
        let mut term = term_with_history(10, 40, 2000, "");
        // An underline colour on one cell: it keeps its own extra, with the link added.
        crate::search::tests::feed(&mut term, "\x1b[58:2::1:2:3m\x1b[4mU\x1b[0m\r");
        run(&shared, &mut term, image_command("c=30,r=1000"));
        let history = term.history_size() as i32;
        assert!(history > 900, "the rows scrolled into the history");
        for line in [-history, -1, 0] {
            let row = &term.grid()[Line(line)];
            let first = row[Column(1)].extra.clone().expect("stamped");
            for column in 1..30 {
                let extra = row[Column(column)].extra.as_ref().expect("stamped");
                assert!(Arc::ptr_eq(&first, extra), "line {line} column {column}");
            }
        }
        let top = &term.grid()[Line(-history)][Column(0)];
        assert!(top.underline_color().is_some());
        assert!(top.hyperlink().is_some_and(|link| is_image_uri(link.uri())));
    }

    #[test]
    fn text_under_an_image_is_neither_a_link_nor_found() {
        let shared = shared();
        let mut term = term_with_history(10, 40, 100, "https://evil.example/\r");
        assert!(crate::links::link_at(&term, 0, 3).is_some());
        assert_eq!(crate::search::find_all(&term, "evil", false).0.len(), 1);
        // The image covers the address (c=25: 25 cells wide).
        run(&shared, &mut term, image_command("c=25,r=1"));
        assert!(crate::links::link_at(&term, 0, 3).is_none());
        assert!(crate::search::find_all(&term, "evil", false).0.is_empty());
    }

    #[test]
    fn at_the_bottom_the_image_scrolls_the_screen_like_text() {
        let shared = shared();
        let mut term = term_with_history(4, 20, 100, "\r\n\r\n\r\nlast");
        run(&shared, &mut term, image_command("r=3"));
        assert_eq!(term.history_size(), 2);
        assert!(stamp(&term, 1, 4).is_some() && stamp(&term, 3, 4).is_some());
        assert_eq!(term.grid().cursor.point.line.0, 3);
        // With C=1 nothing scrolls and the cursor stays; rows below the screen are cut off.
        let mut term = term_with_history(4, 20, 100, "\r\n\r\n\r\nlast");
        run(&shared, &mut term, image_command("r=3,C=1,i=5"));
        assert_eq!(term.history_size(), 0);
        assert_eq!(term.grid().cursor.point.column.0, 4);
        assert!(stamp(&term, 3, 4).is_some());
    }

    #[test]
    fn requested_sizes_keep_the_aspect_and_are_clipped_at_the_edge() {
        assert_eq!(cell_size((16, 32), (0, 0), (8, 16)), ((2, 2), (2.0, 2.0)));
        assert_eq!(cell_size((16, 32), (4, 0), (8, 16)), ((4, 4), (4.0, 4.0)));
        assert_eq!(cell_size((16, 32), (0, 1), (8, 16)).1, (1.0, 1.0));
        assert_eq!(cell_size((17, 33), (0, 0), (8, 16)).0, (3, 3));
        let shared = shared();
        let mut term = term_with_history(10, 6, 100, "abcd");
        run(&shared, &mut term, image_command("c=10"));
        assert!(stamp(&term, 0, 5).is_some());
        assert_eq!(term.grid().cursor.point.column.0, 5);
    }

    #[test]
    fn put_query_and_errors_reply_with_fixed_texts() {
        let shared = shared();
        let mut term = term_with_history(10, 20, 100, "");
        assert_eq!(
            run(&shared, &mut term, kitty(b"a=p,i=9")).as_deref(),
            Some("\x1b_Gi=9;ENOENT:image not found\x1b\\")
        );
        run(&shared, &mut term, image_command("a=t"));
        assert_eq!(stamp(&term, 0, 0), None, "a=t only stores");
        assert_eq!(
            run(&shared, &mut term, kitty(b"a=p,i=4,p=3")).as_deref(),
            Some("\x1b_Gi=4,p=3;OK\x1b\\")
        );
        assert!(stamp(&term, 0, 0).is_some());
        assert_eq!(
            run(&shared, &mut term, kitty(b"a=q,i=31,s=1,v=1,f=24;AAAA")).as_deref(),
            Some("\x1b_Gi=31;OK\x1b\\")
        );
        assert_eq!(shared.store().image_count(), 1, "a query stores nothing");
        assert_eq!(
            run(&shared, &mut term, kitty(b"a=q,i=31,s=2,v=1,f=24;AAAA")).as_deref(),
            Some("\x1b_Gi=31;EINVAL:bad image data\x1b\\")
        );
        assert_eq!(
            run(&shared, &mut term, kitty(b"a=q,i=31,t=f;AAAA")).as_deref(),
            Some("\x1b_Gi=31;EINVAL:unsupported transmission medium\x1b\\")
        );
        assert_eq!(
            run(&shared, &mut term, kitty(b"a=T,i=1,s=10001,v=1,f=24;AAAA")).as_deref(),
            Some("\x1b_Gi=1;EFBIG:image too large\x1b\\")
        );
        assert_eq!(
            run(&shared, &mut term, kitty(b"a=T,i=1,f=7;AAAA")).as_deref(),
            Some("\x1b_Gi=1;EINVAL:unsupported format\x1b\\")
        );
        // A number gets an id picked by Patina.
        assert_eq!(
            run(&shared, &mut term, kitty(b"a=t,I=3,s=1,v=1,f=24;AAAA")).as_deref(),
            Some(&*format!("\x1b_Gi={FIRST_PICKED_ID},I=3;OK\x1b\\"))
        );
        // A delete never answers.
        assert_eq!(run(&shared, &mut term, kitty(b"a=d,d=I,i=4")), None);
        assert_eq!(shared.store().image_count(), 1);
    }

    #[test]
    fn a_png_and_a_zlib_image_are_shown() {
        use std::io::Write;
        let shared = shared();
        let mut term = term_with_history(10, 20, 100, "");
        let png = decode::tests::encode_png(
            1,
            1,
            png::ColorType::Rgba,
            png::BitDepth::Eight,
            &[1, 2, 3, 4],
        );
        let mut body = b"a=T,f=100,i=2;".to_vec();
        body.extend(b64(&png));
        assert_eq!(
            run(&shared, &mut term, kitty(&body)).as_deref(),
            Some("\x1b_Gi=2;OK\x1b\\")
        );
        let mut encoder =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(&[7; 12]).unwrap();
        let mut body = b"a=T,f=24,s=2,v=2,o=z,i=3;".to_vec();
        body.extend(b64(&encoder.finish().unwrap()));
        assert_eq!(
            run(&shared, &mut term, kitty(&body)).as_deref(),
            Some("\x1b_Gi=3;OK\x1b\\")
        );
        assert_eq!(shared.store().image_count(), 2);
    }

    fn b64(input: &[u8]) -> Vec<u8> {
        const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = Vec::new();
        for chunk in input.chunks(3) {
            let v = (u32::from(chunk[0]) << 16)
                | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
                | u32::from(*chunk.get(2).unwrap_or(&0));
            for i in 0..=chunk.len() {
                out.push(ABC[(v >> (18 - 6 * i)) as usize & 63]);
            }
        }
        out
    }

    #[test]
    fn a_sixel_image_is_shown_and_leaves_the_cursor_at_its_start_column() {
        let shared = shared();
        let mut term = term_with_history(10, 20, 100, "  ");
        // 20 x 12 pixels: 3 x 1 cells of 8 x 16.
        let cut = Cut::Sixel(b"#1;2;100;0;0#1!20~-!20~".to_vec());
        assert_eq!(run(&shared, &mut term, cut), None);
        assert!(stamp(&term, 0, 2).is_some() && stamp(&term, 0, 4).is_some());
        assert_eq!(stamp(&term, 0, 5), None);
        assert_eq!(term.grid().cursor.point.column.0, 2);
        assert_eq!(shared.bytes(), 20 * 12 * 4);
    }

    /// The rectangles the view draws for the screen of `term` (collected as `view.rs` does).
    fn drawn(shared: &Shared, term: &Term<Quiet>) -> Vec<paint::Rect> {
        let mut runs = paint::Runs::default();
        for line in 0..term.screen_lines() as i32 {
            let row = &term.grid()[Line(line)];
            for column in 0..term.columns() {
                runs.cell(line, column, &row[Column(column)]);
            }
        }
        runs.rects_for(&shared.store())
    }

    #[test]
    fn rows_moved_sideways_take_their_image_along() {
        let shared = shared();
        // A 2 x 2 cell image at column 4 of the first two rows, then `input`: what is drawn
        // (top, rows, column of the image, first and end of the cells shown).
        let drawn_after = |input: &str| {
            let mut term = term_with_history(10, 20, 100, "abcd");
            run(&shared, &mut term, image_command(""));
            crate::search::tests::feed(&mut term, input);
            drawn(&shared, &term)
                .iter()
                .map(|rect| (rect.top, rect.rows, rect.column, rect.first, rect.end))
                .collect::<Vec<_>>()
        };
        assert_eq!(drawn_after(""), [(0, 2, 4, 4, 6)]);
        // Two characters deleted before it on both rows: the whole image moves left.
        assert_eq!(
            drawn_after("\x1b[1;1H\x1b[2P\x1b[2;1H\x1b[2P"),
            [(0, 2, 2, 2, 4)]
        );
        // Only on its first row: that row moves, the other one stays.
        assert_eq!(
            drawn_after("\x1b[1;1H\x1b[2P"),
            [(0, 1, 2, 2, 4), (1, 1, 4, 4, 6)]
        );
        // Characters inserted before it, or typed in insert mode: it moves right.
        assert_eq!(
            drawn_after("\x1b[2;1H\x1b[3@"),
            [(0, 1, 4, 4, 6), (1, 1, 7, 7, 9)]
        );
        assert_eq!(
            drawn_after("\x1b[1;1H\x1b[4hXY\x1b[4l"),
            [(0, 1, 6, 6, 8), (1, 1, 4, 4, 6)]
        );
        // A character deleted inside it, or text written over its first cell: the rest of
        // the row stays where it is.
        assert_eq!(
            drawn_after("\x1b[1;6H\x1b[P"),
            [(0, 1, 4, 4, 5), (1, 1, 4, 4, 6)]
        );
        assert_eq!(
            drawn_after("\x1b[1;5HX"),
            [(0, 1, 4, 5, 6), (1, 1, 4, 4, 6)]
        );
    }

    /// Feeds `stream` to `term` the way the PTY tap hands it on: each image command is carried
    /// out right after its sequence.
    fn feed_with_images(shared: &Shared, term: &mut Term<Quiet>, stream: &[u8]) {
        use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};
        let mut scanner = crate::osc133::Scanner::with_images(shared.clone());
        let mut parser: Processor<StdSyncHandler> = Processor::new();
        let mut rest = stream;
        while let Some((end, found)) = scanner.scan_found(rest) {
            parser.advance(term, &rest[..end]);
            rest = &rest[end..];
            if let crate::osc133::Found::Graphics(cut) = found {
                run(shared, term, cut);
            }
        }
        parser.advance(term, rest);
    }

    /// Inputs of the fuzz target `terminal` (see `fuzz/README.md`) that showed a problem with
    /// images, without the target's three set-up bytes (a grid of 22 columns and 26 lines).
    const FUZZ_INPUTS: &[&[u8]] = &[
        // A Sixel image on the first row, then twice `CSI 2;5 r` (which puts the cursor home)
        // and a character deleted there (`CSI P`): the image's cell ends up left of the column
        // its link names.
        b"13\x1b[?2026l\x1b[?\xd3\xcf26hh3;C\x07 e\xcc\x08\x00\x00\x00\x00\x00\x00\
        \x00\x01 \x1bPq\x00:\x00\x00\x00\x14\x08\x05te\xdc\xdc\xdc\xdc\xdc\xdc\
        \xdc\xdc\xdc\xdc\xdc\xdc\xdc\xdc\xdc\xdc\xdc\xdc\xdc\xdc\xdc\xdc\xdc\xdc\
        \xdc\xdc\xdc\x1b[2B\x1b[=h\x1b[2;5r\x1b[P\x18\x10\x1b]133;A\x07$y \x1b]1\
        33;B\x07ls -l\x0d\x0a\x1b]133;C\x07to\x00\x01# \x1bPq\xf0\x9ftxt \x00\
        \x00\x00\x00\x00\x00\x10#tal 0\x0d\x0aps://xn-[=h\x1b[2;5r\x1b[P\x18\x10\
        \x1b]133;A\x07$y \x1b]13",
    ];

    #[test]
    fn fuzz_inputs_draw_every_image_over_its_cells() {
        for input in FUZZ_INPUTS {
            let shared = shared();
            let mut term = term_with_history(26, 22, 200, "");
            feed_with_images(&shared, &mut term, input);
            // Cells moved left of the column their link names, as the input does.
            let moved = (0..term.screen_lines() as i32).any(|line| {
                (0..term.columns()).any(|column| {
                    stamp(&term, line, column).is_some_and(|(_, _, placed)| placed > column)
                })
            });
            assert!(moved, "{input:?}");
            let rects = drawn(&shared, &term);
            assert!(!rects.is_empty());
            for rect in rects {
                assert!(rect.column <= rect.first, "drawn right of a cell: {rect:?}");
            }
        }
    }

    #[test]
    fn the_alternate_screen_keeps_its_own_placements() {
        let shared = shared();
        let mut term = term_with_history(10, 20, 100, "");
        run(&shared, &mut term, image_command(""));
        crate::search::tests::feed(&mut term, "\x1b[?1049h");
        run(&shared, &mut term, image_command("i=5"));
        assert_eq!(shared.store().placement_count(), 2);
        // Deleting all on the alternate screen leaves the main screen's image.
        run(&shared, &mut term, kitty(b"a=d"));
        assert_eq!(shared.store().placement_count(), 1);
        crate::search::tests::feed(&mut term, "\x1b[?1049l");
        assert!(stamp(&term, 0, 0).is_some());
    }

    #[test]
    fn overwritten_sixel_images_are_collected_before_anything_is_evicted() {
        let limits = Limits {
            pane_budget: 4 * 20 * 12 * 4,
            ..Limits::DEFAULT
        };
        let shared = Shared::with_limits(PolicySetting::default(), limits, counter());
        let mut term = term_with_history(10, 20, 0, "");
        for _ in 0..10 {
            run(
                &shared,
                &mut term,
                Cut::Sixel(b"#1;2;100;0;0#1!20~-!20~".to_vec()),
            );
            // Each image is overwritten right away.
            crate::search::tests::feed(&mut term, "\x1b[2J\x1b[H");
        }
        assert!(shared.store().image_count() <= 3);
        assert!(shared.bytes() <= limits.pane_budget);
    }

    #[test]
    fn a_flood_of_tiny_images_next_to_large_ones_scans_the_grid_rarely() {
        let limits = Limits {
            pane_budget: 40_000,
            ..Limits::DEFAULT
        };
        let shared = Shared::with_limits(PolicySetting::default(), limits, counter());
        let mut term = term_with_history(10, 20, 1000, "");
        // Two images with an id fill the budget; they are never collected.
        let large = |id: u32| {
            let mut body = format!("a=t,f=32,s=100,v=48,i={id};").into_bytes();
            body.extend(b64(&vec![0x80; 100 * 48 * 4]));
            kitty(&body)
        };
        run(&shared, &mut term, large(1));
        run(&shared, &mut term, large(2));
        for _ in 0..1000 {
            run(&shared, &mut term, Cut::Sixel(b"~".to_vec()));
        }
        let store = shared.store();
        assert!(store.collects <= 30, "{} scans", store.collects);
        assert!(store.bytes() <= limits.pane_budget);
    }

    #[test]
    fn image_numbers_are_forgotten_with_their_images() {
        let limits = Limits {
            max_images: 8,
            ..Limits::DEFAULT
        };
        let shared = Shared::with_limits(PolicySetting::default(), limits, counter());
        let mut term = term_with_history(10, 20, 100, "");
        for number in 1..=1000 {
            let body = format!("a=t,I={number},s=1,v=1,f=24;AAAA");
            run(&shared, &mut term, kitty(body.as_bytes()));
            // A refused one (too large) leaves no number behind either.
            let body = format!("a=t,I={},s=1,v=1,f=24;AAAAAAAA", number + 5000);
            run(&shared, &mut term, kitty(body.as_bytes()));
        }
        let store = shared.store();
        assert!(store.image_count() <= limits.max_images);
        assert!(
            store.number_count() <= limits.max_images + 1,
            "{} numbers",
            store.number_count()
        );
    }

    #[test]
    fn policies_follow_local_and_ssh_settings() {
        let shared = shared();
        assert!(shared.allowed_now());
        shared.set_remote(true);
        assert!(!shared.allowed_now());
        shared.set_policy(PolicySetting {
            local: true,
            ssh: true,
        });
        assert!(shared.allowed_now());
        // Switching off drops what is stored.
        let mut term = term_with_history(10, 20, 100, "");
        run(&shared, &mut term, image_command(""));
        assert_eq!(shared.store().image_count(), 1);
        shared.set_policy(PolicySetting {
            local: false,
            ssh: false,
        });
        assert!(!shared.allowed_now());
        assert_eq!(shared.store().image_count(), 0);
    }

    #[test]
    fn multiplexers_and_sshpass_follow_the_ssh_setting() {
        let argv = |args: &[&str]| args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>();
        for remote in [
            argv(&["ssh", "host"]),
            argv(&["tmux", "attach"]),
            argv(&["/usr/bin/tmux"]),
            argv(&["tmux: client (/tmp/tmux-1000/default)"]),
            argv(&["SCREEN", "-r"]),
            argv(&["zellij"]),
            argv(&["sshpass", "-e", "ssh", "host"]),
        ] {
            assert!(follows_ssh(&remote), "{remote:?}");
        }
        for local in [
            argv(&["vim", "tmux.conf"]),
            argv(&["bash"]),
            argv(&["./connect.sh"]),
            argv(&["mosh", "host"]),
            argv(&[]),
        ] {
            assert!(!follows_ssh(&local), "{local:?}");
        }
    }

    #[test]
    fn a_failed_pane_shows_no_more_images() {
        let shared = shared();
        shared.fail();
        assert!(!shared.allowed_now());
        let term = FairMutex::new(term_with_history(10, 20, 100, ""));
        let prepared = prepare(image_command(""), &shared.limits());
        assert_eq!(apply_guarded(&shared, &term, prepared, true), None);
        assert_eq!(shared.store().image_count(), 0);
        let mut decoder = Decoder::new(shared, || {});
        assert!(!decoder.start(image_command("")));
    }

    /// Waits for the decoder's answer (at most a few seconds).
    fn wait_decoded(decoder: &mut Decoder) -> Option<Prepared> {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            match decoder.take() {
                Decoded::Done(prepared) => return prepared,
                Decoded::Pending => {
                    assert!(Instant::now() < until, "the decoder does not answer");
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        }
    }

    #[test]
    fn the_decoder_decodes_on_its_own_thread_and_wakes_the_loop() {
        let shared = shared();
        let wakes = Arc::new(AtomicUsize::new(0));
        let counter = wakes.clone();
        let mut decoder = Decoder::new(shared.clone(), move || {
            counter.fetch_add(1, Ordering::Relaxed);
        });
        // Nothing started: nothing to wait for.
        assert!(matches!(decoder.take(), Decoded::Done(None)));
        assert!(decoder.start(image_command("")));
        let prepared = wait_decoded(&mut decoder).expect("decoded");
        assert_eq!(
            prepared.image().map(|i| (i.width, i.height)),
            Some((16, 32))
        );
        assert_eq!(wakes.load(Ordering::Relaxed), 1);
        let term = FairMutex::new(term_with_history(10, 20, 100, ""));
        assert_eq!(
            apply_guarded(&shared, &term, prepared, true).as_deref(),
            Some("\x1b_Gi=4;OK\x1b\\")
        );
        // An abandoned command's result is dropped; the next one is answered.
        assert!(decoder.start(Cut::Sixel(b"#1~".to_vec())));
        decoder.abandon();
        assert!(decoder.start(image_command("i=7")));
        let prepared = wait_decoded(&mut decoder).expect("decoded");
        assert_eq!(
            prepared.image().map(|i| (i.width, i.height)),
            Some((16, 32))
        );
        assert!(matches!(decoder.take(), Decoded::Done(None)));
    }

    #[test]
    fn the_counters_follow_what_is_held() {
        let prepared = prepare(kitty(b"a=T,f=24,s=1,v=1,i=1;AQID"), &Limits::DEFAULT);
        assert_eq!(prepared.image().map(|i| (i.width, i.height)), Some((1, 1)));
        // The program's own counter (shared by all panes, so only a lower bound here).
        let shared = Shared::new(PolicySetting::default());
        let mut term = term_with_history(10, 20, 100, "");
        run(&shared, &mut term, image_command(""));
        assert_eq!(shared.bytes(), 16 * 32 * 4);
        assert!(global_bytes() >= shared.bytes());
        // Bytes of a transmission in progress.
        let mut scanner = crate::osc133::Scanner::with_images(shared.clone());
        assert_eq!(scanner.scan_found(b"\x1b_Ga=t,i=9,m=1;AAAA\x1b\\"), None);
        assert!(scanner.pending_image_bytes() > 0);
        assert!(scanner.scan_found(b"\x1b_Gm=0;AAAA\x1b\\").is_some());
        assert_eq!(scanner.pending_image_bytes(), 0);
    }
}
