// SPDX-License-Identifier: GPL-3.0-or-later
//! The work of the file browser (the panel is `files_app.rs`): listing a folder, a preview,
//! renaming and deleting, on this computer or over SFTP (`sftp.rs`) on an ssh host, and the
//! copies between the two (download, upload).
//!
//! A host is reached with `ssh -s … sftp` started without a shell: host and user come from
//! `Launch::command` (validated again), the options in front are Patina's shared-connection
//! options when the host's panes share one (`sshmux.rs`), so the file browser rides on that
//! connection, and `BatchMode=yes`, so ssh never asks for a password or a host key here: without
//! a shared connection, a key or an agent the connection simply fails.
//!
//! Downloads never replace a file without `replace` (the user said yes): the copy goes into a
//! new private file (0600, `O_EXCL`, `O_NOFOLLOW`) beside the target, which is then linked to the
//! target name (refused when that name exists, a link included) or, with `replace`, renamed over
//! it (which replaces a link itself, never what it points to). Uploads create the remote file
//! with `O_EXCL` unless `replace`.

use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::connection::Launch;
use crate::graphics::decode::{self, Rgba};
use crate::graphics::Limits;
use crate::hosts;
use crate::i18n::{fill, tr};
use crate::sftp::{self, Client, MAX_LISTING};
pub use crate::sftp::{Entry, Kind, Listing};

/// Most bytes of a text preview.
pub const PREVIEW_TEXT: u64 = 64 * 1024;
/// Largest image file previewed.
pub const PREVIEW_IMAGE: u64 = 1024 * 1024;
/// Longest side of a previewed image, in pixels.
const IMAGE_SIDE: u32 = 2048;
/// How much more than its stated size a download may bring (a file that grows meanwhile).
const DOWNLOAD_MARGIN: u64 = 1 << 20;
/// What is kept of ssh's error output.
const MAX_STDERR: u64 = 4096;
/// Options for the ssh of the file browser: no terminal, never a question (password, host
/// key), give up on a host that does not answer.
const SSH_OPTIONS: [&str; 7] = [
    "-T",
    "-o",
    "BatchMode=yes",
    "-o",
    "ConnectTimeout=15",
    "-o",
    "ServerAliveInterval=15",
];

pub(crate) type Sftp = Client<Box<dyn Read + Send>, Box<dyn Write + Send>>;

/// A running SFTP connection: the client and the ssh process, ended when dropped.
pub struct Session {
    client: Sftp,
    child: Option<Child>,
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Session {
    /// A session over `reader` and `writer` (tests: the fake server).
    #[cfg(test)]
    pub fn over(
        reader: Box<dyn Read + Send>,
        writer: Box<dyn Write + Send>,
    ) -> Result<Session, String> {
        let client = Client::start(reader, writer).map_err(|err| err.text())?;
        Ok(Session {
            client,
            child: None,
        })
    }
}

/// A session shared by the panel and the work on threads. Whether it broke is kept beside
/// the lock, so the panel never waits for a copy that holds it.
#[derive(Clone)]
pub struct Shared {
    session: Arc<Mutex<Session>>,
    broken: Arc<AtomicBool>,
}

impl Shared {
    pub fn new(session: Session) -> Self {
        Shared {
            session: Arc::new(Mutex::new(session)),
            broken: Arc::default(),
        }
    }

    /// The connection broke or the server broke the protocol: it is not used again.
    pub fn broken(&self) -> bool {
        self.broken.load(Ordering::Relaxed)
    }

    /// Runs `work` on the client (waiting for other work on it); a broken connection marks it.
    pub(crate) fn run<T>(
        &self,
        work: impl FnOnce(&mut Sftp) -> Result<T, sftp::Error>,
    ) -> Result<T, String> {
        let mut session = self
            .session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        work(&mut session.client).map_err(|err| {
            if matches!(err, sftp::Error::Io(_) | sftp::Error::Malformed) {
                self.broken.store(true, Ordering::Relaxed);
            }
            err.text()
        })
    }

    /// The login folder.
    pub fn home(&self) -> Result<String, String> {
        self.run(|client| client.realpath("."))
    }

    /// Whether `path` is a folder (a link to one counts).
    pub fn is_folder(&self, path: &str) -> Result<bool, String> {
        self.run(|client| client.stat(path, true))
            .map(|attrs| attrs.kind() == Kind::Dir)
    }
}

/// `ssh <sharing> -T -o BatchMode=yes … -s [-l user] -- host sftp`, built from
/// `launch.command()` (host and user validated again). Only ssh hosts.
pub fn argv(launch: &Launch, sharing: &[String]) -> Result<(String, Vec<String>), String> {
    if !launch.connect.is_ssh() {
        return Err(
            crate::modules::files::t("the-file-browser-works-with-ssh-hosts-only").to_owned(),
        );
    }
    let (program, rest) = launch.command()?;
    let mut args: Vec<String> = sharing.to_vec();
    args.extend(SSH_OPTIONS.iter().map(|option| (*option).to_owned()));
    args.push("-s".to_owned());
    args.extend(rest);
    args.push("sftp".to_owned());
    Ok((program, args))
}

/// Starts `program args` (no shell, its own process group) and says hello over SFTP. Its
/// error output says why when that fails.
pub fn connect(program: &str, args: &[String]) -> Result<Session, String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = crate::subprocess::retry_busy(|| command.spawn()).map_err(|err| {
        fill(
            tr("ssh could not be started: {error}"),
            &[("error", &hosts::printable(&err.to_string()))],
        )
    })?;
    let (Some(stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(tr("ssh gave no usable answer.").to_owned());
    };
    // The start of ssh's error output; the rest is read and dropped so ssh never blocks.
    let errors = std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut stderr = stderr;
        let _ = (&mut stderr).take(MAX_STDERR).read_to_end(&mut kept);
        let _ = io::copy(&mut stderr, &mut io::sink());
        kept
    });
    match Client::start(
        Box::new(stdout) as Box<dyn Read + Send>,
        Box::new(stdin) as Box<dyn Write + Send>,
    ) {
        Ok(client) => Ok(Session {
            client,
            child: Some(child),
        }),
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            let said = errors.join().unwrap_or_default();
            let said = String::from_utf8_lossy(&said);
            let line = said.lines().rev().find(|line| !line.trim().is_empty());
            Err(match line {
                Some(line) => crate::modules::files::ta(
                    "no-sftp-connection-reason",
                    &[("reason", &hosts::printable(line))],
                ),
                None => crate::modules::files::t("no-sftp-connection-the-host-does-not-offer")
                    .to_owned(),
            })
        }
    }
}

/// Where the browser works.
#[derive(Clone)]
pub enum Fs {
    Local,
    Remote(Shared),
}

/// What a preview shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Preview {
    /// The start of a text file (cleaned: no control or hidden characters but line breaks and
    /// tabs); `truncated`: there is more.
    Text { text: String, truncated: bool },
    /// A PNG image.
    Image(Rgba),
    /// Neither text nor a PNG image.
    Binary,
    /// An image too large for a preview.
    TooLarge,
}

impl Fs {
    /// The entries of the folder `dir`.
    pub fn list(&self, dir: &str) -> Result<Listing, String> {
        match self {
            Fs::Remote(session) => session.run(|client| client.list(dir)),
            Fs::Local => list_local(Path::new(dir)).map_err(|err| io_text(&err)),
        }
    }

    /// The first `limit` bytes of the file `path`, and whether there is more.
    fn head(&self, path: &str, limit: u64) -> Result<(Vec<u8>, bool), String> {
        let mut data = Vec::new();
        match self {
            Fs::Remote(session) => {
                let (_, more) =
                    session.run(|client| client.read(path, &mut data, limit, &mut |_| {}))?;
                Ok((data, more))
            }
            Fs::Local => {
                if special(Path::new(path)) {
                    return Err(tr("No preview for this kind of file.").to_owned());
                }
                let file = open_local(Path::new(path)).map_err(|err| io_text(&err))?;
                if !file.metadata().is_ok_and(|meta| meta.is_file()) {
                    return Err(tr("No preview for this kind of file.").to_owned());
                }
                file.take(limit + 1)
                    .read_to_end(&mut data)
                    .map_err(|err| io_text(&err))?;
                let more = data.len() as u64 > limit;
                data.truncate(limit as usize);
                Ok((data, more))
            }
        }
    }

    /// The preview of the file `path`: a PNG image up to [`PREVIEW_IMAGE`] bytes and
    /// `IMAGE_SIDE` pixels, else the start of a text, else nothing.
    pub fn preview(&self, path: &str) -> Result<Preview, String> {
        if let Fs::Remote(session) = self {
            // A FIFO or device on the host: its server would wait in the open for good and hold
            // the connection (the lock of every later step).
            if session.run(|client| client.stat(path, true))?.kind() != Kind::File {
                return Err(tr("No preview for this kind of file.").to_owned());
            }
        }
        let (data, more) = self.head(path, PREVIEW_TEXT)?;
        if data.starts_with(b"\x89PNG\r\n\x1a\n") {
            let (data, more) = if more {
                self.head(path, PREVIEW_IMAGE)?
            } else {
                (data, false)
            };
            if more {
                return Ok(Preview::TooLarge);
            }
            return Ok(image(&data));
        }
        Ok(text_preview(&data, more))
    }

    /// Renames `name` in the folder `dir` to `new` (never over an existing name).
    pub fn rename(&self, dir: &str, name: &str, new: &str) -> Result<(), String> {
        let (from, to) = (join(dir, name), join(dir, new));
        match self {
            Fs::Remote(session) => session.run(|client| client.rename(&from, &to)),
            Fs::Local => {
                // shortcut: checked, then renamed (a name made in between is replaced); upgrade
                // to renameat2(RENAME_NOREPLACE) if that ever matters on this computer.
                if fs::symlink_metadata(&to).is_ok() {
                    return Err(crate::modules::files::t("that-name-exists-already").to_owned());
                }
                fs::rename(&from, &to).map_err(|err| io_text(&err))
            }
        }
    }

    /// Deletes `path`: a file or link, or an empty folder (nothing is deleted recursively).
    pub fn delete(&self, path: &str, kind: Kind) -> Result<(), String> {
        let dir = kind == Kind::Dir;
        match self {
            Fs::Remote(session) => session.run(|client| client.remove(path, dir)),
            Fs::Local if dir => fs::remove_dir(path).map_err(|err| io_text(&err)),
            Fs::Local => fs::remove_file(path).map_err(|err| io_text(&err)),
        }
    }
}

/// The entries of a local folder (links as links, not followed).
fn list_local(dir: &Path) -> io::Result<Listing> {
    let mut listing = Listing::default();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let Ok(meta) = entry.path().symlink_metadata() else {
            continue;
        };
        let kind = if meta.is_dir() {
            Kind::Dir
        } else if meta.is_file() {
            Kind::File
        } else if meta.file_type().is_symlink() {
            Kind::Link
        } else {
            Kind::Other
        };
        let size = (kind == Kind::File).then_some(meta.len());
        if !listing.push(entry.file_name().as_encoded_bytes(), kind, size) {
            break;
        }
    }
    debug_assert!(listing.entries.len() <= MAX_LISTING);
    listing.sort();
    Ok(listing)
}

/// Whether `path` is neither a file nor a link: callers never open it, as opening a device can
/// act (a serial port resets the board on it).
pub(crate) fn special(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| !meta.is_file() && !meta.is_symlink())
}

/// Opens a local file for reading, never through a link, and without waiting: a FIFO would
/// block the open until a writer comes, and a terminal never becomes Patina's (callers check
/// [`special`] before and that it is a file after).
pub(crate) fn open_local(path: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
}

fn image(data: &[u8]) -> Preview {
    let limits = Limits {
        max_side: IMAGE_SIDE,
        max_pixels: u64::from(IMAGE_SIDE) * u64::from(IMAGE_SIDE),
        png_alloc: 32 << 20,
        ..Limits::DEFAULT
    };
    match decode::png(data, &limits) {
        Ok(rgba) => Preview::Image(rgba),
        Err(decode::Error::TooBig) => Preview::TooLarge,
        Err(decode::Error::Invalid) => Preview::Binary,
    }
}

/// The start of a file as text: binary (a NUL byte) gives nothing; control and hidden
/// characters but line breaks and tabs become U+FFFD, carriage returns go.
pub fn text_preview(data: &[u8], more: bool) -> Preview {
    if data.contains(&0) {
        return Preview::Binary;
    }
    let text = String::from_utf8_lossy(data)
        .chars()
        .filter(|&c| c != '\r')
        .map(|c| match c {
            '\n' | '\t' => c,
            c if crate::cleantext::is_hidden(c) => '\u{fffd}',
            c => c,
        })
        .collect();
    Preview::Text {
        text,
        truncated: more,
    }
}

/// How a copy ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Copied {
    /// This many bytes were copied.
    Done(u64),
    /// The target name exists and `replace` was not given: nothing was changed.
    Exists,
}

/// Copies the remote file `remote` into the local folder `dir` as `name` (see the module docs).
pub fn download(
    session: &Shared,
    remote: &str,
    dir: &Path,
    name: &str,
    replace: bool,
    progress: &mut dyn FnMut(u64),
) -> Result<Copied, String> {
    if !sftp::valid_name(name) || name.chars().any(crate::cleantext::is_hidden) {
        return Err(
            crate::modules::files::t("this-name-cannot-be-used-on-this-computer").to_owned(),
        );
    }
    let target = dir.join(name);
    if !replace && fs::symlink_metadata(&target).is_ok() {
        return Ok(Copied::Exists);
    }
    // A host could send without end: no more than the size it states, and a little for a file
    // that grows meanwhile (a log).
    let size = session
        .run(|client| client.stat(remote, true))?
        .size
        .ok_or_else(|| {
            crate::modules::files::t("the-host-does-not-say-how-large-the-file-is").to_owned()
        })?;
    let limit = size.saturating_add(DOWNLOAD_MARGIN);
    let (temp, mut file) = temp_file(dir, name).map_err(|err| io_text(&err))?;
    let copied = session.run(|client| client.read(remote, &mut file, limit, progress));
    let finished = copied.and_then(|(bytes, more)| {
        if more {
            return Err(crate::modules::files::ta(
                "the-host-sent-more-than-the-size-it-stated",
                &[(
                    "size",
                    &crate::modules::case::evidence_list::size_text(size),
                )],
            ));
        }
        file.sync_all().map_err(|err| io_text(&err))?;
        drop(file);
        place(&temp, &target, replace).map(|placed| {
            if placed {
                Copied::Done(bytes)
            } else {
                Copied::Exists
            }
        })
    });
    let _ = fs::remove_file(&temp);
    finished
}

/// A new private file beside the target: `.<name>.<pid>-<n>.part`, 0600, never through a link.
fn temp_file(dir: &Path, name: &str) -> io::Result<(PathBuf, fs::File)> {
    let short = short_name(name);
    for n in 0..100u32 {
        let temp = dir.join(format!(".{short}.{}-{n}.part", std::process::id()));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&temp)
        {
            Ok(file) => return Ok((temp, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::from(io::ErrorKind::AlreadyExists))
}

/// Puts the finished copy `temp` at `target`: renamed over it with `replace`, else linked
/// (`Ok(false)`: the name exists now). A folder that has no hard links gets a new file copied
/// from `temp` instead, still never over an existing name.
fn place(temp: &Path, target: &Path, replace: bool) -> Result<bool, String> {
    if replace {
        return fs::rename(temp, target)
            .map(|()| true)
            .map_err(|err| io_text(&err));
    }
    match fs::hard_link(temp, target) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(_) => {
            let mut out = match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(target)
            {
                Ok(out) => out,
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
                Err(err) => return Err(io_text(&err)),
            };
            let copied = open_local(temp)
                .and_then(|mut input| io::copy(&mut input, &mut out))
                .and_then(|_| out.sync_all());
            if let Err(err) = copied {
                let _ = fs::remove_file(target);
                return Err(io_text(&err));
            }
            Ok(true)
        }
    }
}

/// Copies the local file `local` into the remote folder `dir` as `name` (see the module docs).
pub fn upload(
    session: &Shared,
    local: &Path,
    dir: &str,
    name: &str,
    replace: bool,
    progress: &mut dyn FnMut(u64),
) -> Result<Copied, String> {
    upload_until(
        session,
        local,
        dir,
        name,
        replace,
        progress,
        &AtomicBool::new(false),
    )
}

/// Reads `inner` until `stop` is set, then ends as if the file ended: the SFTP file is closed
/// cleanly and the connection stays usable.
struct Stoppable<'a, R> {
    inner: R,
    stop: &'a AtomicBool,
}

impl<R: Read> Read for Stoppable<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.stop.load(Ordering::Relaxed) {
            return Ok(0);
        }
        self.inner.read(buf)
    }
}

/// [`upload`] that ends early once `stop` is set (a drop's upload, see `dnd_app.rs`). A file
/// this call created is removed again then; a file it was to replace stays as it was (see
/// [`replace_remote`]). Either way the answer is an error that says so.
pub fn upload_until(
    session: &Shared,
    local: &Path,
    dir: &str,
    name: &str,
    replace: bool,
    progress: &mut dyn FnMut(u64),
    stop: &AtomicBool,
) -> Result<Copied, String> {
    if special(local) {
        return Err(crate::modules::files::t("only-files-can-be-copied").to_owned());
    }
    let input = open_local(local).map_err(|err| io_text(&err))?;
    let meta = input.metadata().map_err(|err| io_text(&err))?;
    if !meta.is_file() {
        return Err(crate::modules::files::t("only-files-can-be-copied").to_owned());
    }
    let mut input = Stoppable { inner: input, stop };
    let target = join(dir, name);
    if replace {
        return replace_remote(session, &mut input, dir, name, progress, stop);
    }
    match session.run(|client| client.write(&target, &mut input, progress)) {
        Ok(_) if stop.load(Ordering::Relaxed) => {
            // Created with O_EXCL by this call: nobody else's file.
            let _ = session.run(|client| client.remove(&target, false));
            Err(crate::modules::files::t("cancelled-the-incomplete-file-was-removed").to_owned())
        }
        Ok(bytes) => Ok(Copied::Done(bytes)),
        // A new file was refused: is the name taken?
        Err(error) if !session.broken() => {
            match session.run(|client| client.stat(&target, false)) {
                Ok(_) => Ok(Copied::Exists),
                Err(_) => Err(error),
            }
        }
        Err(error) => Err(error),
    }
}

/// Replaces `dir/name` on the host without ever losing it: the copy goes to a new file beside
/// it (`.<name>.<pid>-<n>.part`, created exclusively), which gets the old file's permission
/// bits (not its owner: a normal user cannot give files away) and only then its name, in one
/// step with `posix-rename@openssh.com`, else by removing the old file and renaming. Cancelled
/// or failed before that, the new file is removed and the old one stays as it was.
fn replace_remote(
    session: &Shared,
    input: &mut dyn Read,
    dir: &str,
    name: &str,
    progress: &mut dyn FnMut(u64),
    stop: &AtomicBool,
) -> Result<Copied, String> {
    let target = join(dir, name);
    let old = session.run(|client| client.stat(&target, false)).ok();
    // The server's open follows links: a link someone put in a shared folder would have its
    // target replaced (SFTP version 3 has no O_NOFOLLOW; the check narrows that to a race).
    if old.as_ref().is_some_and(|attrs| attrs.kind() == Kind::Link) {
        return Err(tr("This is a link; it is not followed.").to_owned());
    }
    let short = short_name(name);
    // A name nobody uses yet (an older leftover keeps its own); the open is exclusive anyway.
    let mut free = None;
    for n in 0..100u32 {
        let temp = join(dir, &format!(".{short}.{}-{n}.part", std::process::id()));
        let unused = session.run(|client| match client.stat(&temp, false) {
            Ok(_) => Ok(false),
            Err(sftp::Error::Status(sftp::NO_SUCH_FILE, _)) => Ok(true),
            Err(error) => Err(error),
        })?;
        if unused {
            free = Some(temp);
            break;
        }
    }
    let temp = free.ok_or_else(|| {
        crate::modules::files::t("no-free-name-for-the-new-copy-on-the-host").to_owned()
    })?;
    let drop_temp = || {
        let _ = session.run(|client| client.remove(&temp, false));
    };
    let bytes = match session.run(|client| client.write(&temp, input, progress)) {
        Ok(bytes) => bytes,
        Err(error) => {
            if !session.broken() {
                drop_temp();
            }
            return Err(error);
        }
    };
    if stop.load(Ordering::Relaxed) {
        drop_temp();
        return Err(
            crate::modules::files::t("cancelled-the-file-on-the-host-was-left-as-it").to_owned(),
        );
    }
    if let Some(mode) = old.and_then(|attrs| attrs.permissions) {
        // Without it the copy keeps 0600: stricter, never wider.
        let _ = session.run(|client| client.set_permissions(&temp, mode & 0o7777));
    }
    let atomic = session.run(|client| Ok(client.offers_posix_rename()))?;
    let placed = session.run(|client| {
        if atomic {
            return client.posix_rename(&temp, &target);
        }
        match client.remove(&target, false) {
            Ok(()) | Err(sftp::Error::Status(sftp::NO_SUCH_FILE, _)) => Ok(()),
            Err(error) => Err(error),
        }
    });
    if let Err(error) = placed {
        drop_temp();
        return Err(error);
    }
    if atomic {
        return Ok(Copied::Done(bytes));
    }
    // The old file is gone now: the new copy stays where it is if it cannot take the name.
    session
        .run(|client| client.rename(&temp, &target))
        .map(|()| Copied::Done(bytes))
        .map_err(|error| {
            crate::modules::files::ta(
                "the-old-file-was-removed-but-the-new-copy",
                &[("error", &error), ("file", &temp)],
            )
        })
}

/// The start of `name` for a temporary name beside it: at most 100 bytes, whole characters.
fn short_name(name: &str) -> &str {
    let end = name
        .char_indices()
        .map(|(at, c)| at + c.len_utf8())
        .take_while(|&end| end <= 100)
        .last()
        .unwrap_or(0);
    &name[..end]
}

/// `dir/name` with one slash.
pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// The folder above `dir` (`/` stays `/`).
pub fn parent(dir: &str) -> String {
    let trimmed = dir.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) | None => "/".to_owned(),
        Some(end) => trimmed[..end].to_owned(),
    }
}

/// `path` as one word for a POSIX shell and for fish.
pub use crate::rules::template::shell_quote as quote;

/// `cd '<path>'` for the input of a pane; `None` when the path has a control or hidden
/// character (a line break in it would run the command).
pub fn cd_command(path: &str) -> Option<String> {
    if path.chars().any(crate::cleantext::is_hidden) {
        return None;
    }
    Some(format!("cd {}", quote(path)))
}

/// Why `name` cannot be a new name (`None`: it can): one path component, no control or hidden
/// characters.
pub fn new_name_problem(name: &str) -> Option<&'static str> {
    if name.trim().is_empty() {
        return Some(crate::modules::files::t("type-a-name"));
    }
    if !sftp::valid_name(name) || name.chars().any(crate::cleantext::is_hidden) {
        return Some(crate::modules::files::t(
            "a-name-cannot-contain-a-slash-or-control",
        ));
    }
    None
}

/// The text of a local file error.
pub(crate) fn io_text(err: &io::Error) -> String {
    match err.kind() {
        io::ErrorKind::NotFound => tr("No such file or folder.").to_owned(),
        io::ErrorKind::PermissionDenied => tr("Permission denied.").to_owned(),
        _ if err.raw_os_error() == Some(libc::ELOOP) => {
            tr("This is a link; it is not followed.").to_owned()
        }
        _ => hosts::printable(&err.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use crate::hosts::Connect;
    use std::os::unix::fs::MetadataExt;

    use super::*;
    use crate::test_dir::TempDir;

    /// A file that only its owner may read or write.
    fn private_file(path: &Path) -> bool {
        fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && meta.mode() & 0o077 == 0)
    }

    fn remote(root: &Path) -> Shared {
        let (reader, writer) = sftp::fake::start(root);
        Shared::new(Session::over(reader, writer).expect("hello"))
    }

    #[test]
    fn the_ssh_command_has_no_shell_and_validated_names() {
        let launch = Launch {
            extras: Default::default(),
            host: "web01".into(),
            user: Some("admin".into()),
            connect: Connect::Ssh,
        };
        let sharing = vec!["-o".to_owned(), "ControlMaster=auto".to_owned()];
        let (program, args) = argv(&launch, &sharing).unwrap();
        assert_eq!(program, "ssh");
        assert_eq!(
            args,
            [
                "-o",
                "ControlMaster=auto",
                "-T",
                "-o",
                "BatchMode=yes",
                "-o",
                "ConnectTimeout=15",
                "-o",
                "ServerAliveInterval=15",
                "-s",
                "-l",
                "admin",
                "--",
                "web01",
                "sftp"
            ]
        );
        let bad = Launch {
            extras: Default::default(),
            host: "-oProxyCommand=x".into(),
            ..launch.clone()
        };
        assert!(argv(&bad, &[]).is_err());
        let tsh = Launch {
            extras: Default::default(),
            connect: Connect::Tsh,
            ..launch
        };
        assert!(argv(&tsh, &[]).is_err());
    }

    #[test]
    fn a_failed_connection_says_why_and_leaves_no_process() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::for_programs();
        // A stand-in for ssh: complains like ssh without a key and ends.
        let fake = dir.join("ssh");
        std::fs::write(
            &fake,
            "#!/bin/sh\necho 'debug noise' >&2\necho 'admin@web01: Permission denied (publickey).' >&2\nexit 255\n",
        )
        .unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o700)).unwrap();
        let error = connect(&fake.display().to_string(), &["-s".into()])
            .err()
            .expect("no SFTP");
        assert_eq!(
            error,
            "No SFTP connection: admin@web01: Permission denied (publickey)."
        );
        // A program that is not there.
        let missing = dir.join("missing").display().to_string();
        assert!(connect(&missing, &[]).is_err());
    }

    #[test]
    fn a_quoted_path_is_one_word_in_bash_and_fish() {
        let path = r"/x\'; echo INJECTED; # a\\b \ $HOME `id` 'q'";
        for (shell, flags) in [
            ("bash", &["--norc", "-c"][..]),
            ("fish", &["--no-config", "-c"][..]),
        ] {
            let Some(program) =
                crate::envpath::find_in_path(shell, std::env::var_os("PATH").as_deref())
            else {
                continue;
            };
            let output = Command::new(program)
                .args(flags)
                .arg(format!("printf %s {}", quote(path)))
                .stdin(Stdio::null())
                .output()
                .unwrap();
            assert_eq!(String::from_utf8_lossy(&output.stdout), path, "{shell}");
        }
    }

    #[test]
    fn paths_and_the_cd_command() {
        assert_eq!(join("/", "a"), "/a");
        assert_eq!(join("/x", "a"), "/x/a");
        assert_eq!(parent("/x/y"), "/x");
        assert_eq!(parent("/x/"), "/");
        assert_eq!(parent("/"), "/");
        assert_eq!(
            cd_command("/tmp/it's here").unwrap(),
            r"cd '/tmp/it'\''s here'"
        );
        assert_eq!(cd_command("/a/$(rm -rf ~)").unwrap(), "cd '/a/$(rm -rf ~)'");
        // A backslash before a quote would end the word in fish (`\'` is an escape there).
        assert_eq!(
            cd_command(r"/x\'; id; #").unwrap(),
            r"cd '/x'\\''\''; id; #'"
        );
        assert_eq!(cd_command("/a\nrm -rf ~"), None);
        assert_eq!(cd_command("/a\u{202e}b"), None);
        assert!(new_name_problem("ok.txt").is_none());
        for bad in ["", " ", "a/b", "..", ".", "a\nb", "a\0"] {
            assert!(new_name_problem(bad).is_some(), "{bad:?}");
        }
    }

    #[test]
    fn previews_are_bounded_and_clean() {
        assert_eq!(
            text_preview(b"a\x1b[31mb\r\n\tc", false),
            Preview::Text {
                text: "a\u{fffd}[31mb\n\tc".into(),
                truncated: false
            }
        );
        assert_eq!(text_preview(b"bin\0ary", false), Preview::Binary);
        let dir = TempDir::sub("files-preview");
        std::fs::write(dir.join("big.txt"), vec![b'a'; 100_000]).unwrap();
        let local = Fs::Local;
        match local
            .preview(&dir.join("big.txt").display().to_string())
            .unwrap()
        {
            Preview::Text { text, truncated } => {
                assert_eq!(text.len() as u64, PREVIEW_TEXT);
                assert!(truncated);
            }
            other => panic!("{other:?}"),
        }
        // A PNG: decoded; one claiming a huge size is refused before decoding.
        let png = crate::graphics::decode::tests::encode_png(
            3,
            2,
            png::ColorType::Rgba,
            png::BitDepth::Eight,
            &[200; 24],
        );
        std::fs::write(dir.join("p.png"), &png).unwrap();
        let shared = remote(dir.path());
        match Fs::Remote(shared).preview("/p.png").unwrap() {
            Preview::Image(rgba) => assert_eq!((rgba.width, rgba.height), (3, 2)),
            other => panic!("{other:?}"),
        }
        let mut huge = b"\x89PNG\r\n\x1a\n".to_vec();
        huge.resize(PREVIEW_IMAGE as usize + 10, 0);
        std::fs::write(dir.join("huge.png"), &huge).unwrap();
        assert_eq!(
            local.preview(&dir.join("huge.png").display().to_string()),
            Ok(Preview::TooLarge)
        );
        // A link is never followed for a local preview.
        std::os::unix::fs::symlink(dir.join("big.txt"), dir.join("link")).unwrap();
        assert!(local
            .preview(&dir.join("link").display().to_string())
            .is_err());
        // A FIFO is refused at once (opening it the usual way waits for a writer forever).
        let fifo = dir.join("fifo");
        crate::config::make_fifo(&fifo);
        let (tx, rx) = std::sync::mpsc::channel();
        let path = fifo.display().to_string();
        std::thread::spawn(move || tx.send(Fs::Local.preview(&path)).unwrap());
        let answer = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the preview of a FIFO answers");
        assert!(answer.is_err());
        // On a host as well: the server would wait in the open and hold the connection.
        let shared = remote(dir.path());
        let (tx, rx) = std::sync::mpsc::channel();
        let fs = Fs::Remote(shared.clone());
        std::thread::spawn(move || tx.send(fs.preview("/fifo")).unwrap());
        let answer = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the preview of a FIFO on a host answers");
        assert!(answer.is_err());
        assert!(Fs::Remote(shared).preview("/big.txt").is_ok());
    }

    #[test]
    fn a_local_preview_or_upload_never_opens_what_is_no_file() {
        // Opening a device can act (a serial port resets the board on it); a FIFO shows whether
        // it was opened: its writer waits in the open until a reader comes.
        let dir = TempDir::sub("files-special");
        let fifo = dir.join("fifo");
        crate::config::make_fifo(&fifo);
        let opened = Arc::new(AtomicBool::new(false));
        let writer = {
            let (fifo, opened) = (fifo.clone(), opened.clone());
            std::thread::spawn(move || {
                let file = fs::OpenOptions::new().write(true).open(&fifo);
                opened.store(true, Ordering::SeqCst);
                drop(file);
            })
        };
        let path = fifo.display().to_string();
        assert!(Fs::Local.preview(&path).is_err());
        let shared = remote(dir.path());
        assert!(upload(&shared, &fifo, "/", "copy", false, &mut |_| {}).is_err());
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!opened.load(Ordering::SeqCst), "the FIFO was opened");
        // Lets the writer go.
        drop(open_local(&fifo));
        writer.join().unwrap();
    }

    #[test]
    fn a_download_with_a_long_name_of_wide_characters_works() {
        let host = TempDir::sub("files-host-long");
        let here = TempDir::sub("files-here-long");
        // 240 bytes: a valid name, too long for the temporary name if cut by characters.
        let name = "日".repeat(80);
        std::fs::write(host.join(&name), b"data").unwrap();
        let shared = remote(host.path());
        let copied = download(
            &shared,
            &join("/", &name),
            here.path(),
            &name,
            false,
            &mut |_| {},
        );
        assert_eq!(copied, Ok(Copied::Done(4)));
        assert_eq!(std::fs::read(here.join(&name)).unwrap(), b"data");
    }

    #[test]
    fn a_download_is_private_atomic_and_never_replaces_without_asking() {
        let host = TempDir::sub("files-host");
        let here = TempDir::sub("files-here");
        std::fs::write(host.join("report.txt"), b"remote data").unwrap();
        let shared = remote(host.path());
        let mut seen = 0;
        let copied = download(
            &shared,
            "/report.txt",
            here.path(),
            "report.txt",
            false,
            &mut |n| seen = n,
        );
        assert_eq!(copied, Ok(Copied::Done(11)));
        assert_eq!(seen, 11);
        let target = here.join("report.txt");
        assert_eq!(std::fs::read(&target).unwrap(), b"remote data");
        assert!(private_file(&target));
        // Again: the existing file is kept until the user says yes.
        std::fs::write(&target, b"mine").unwrap();
        assert_eq!(
            download(
                &shared,
                "/report.txt",
                here.path(),
                "report.txt",
                false,
                &mut |_| {}
            ),
            Ok(Copied::Exists)
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"mine");
        // A link at the target name is not followed: with replace the link itself goes.
        let elsewhere = here.join("elsewhere");
        std::fs::write(&elsewhere, b"keep").unwrap();
        std::fs::remove_file(&target).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &target).unwrap();
        assert_eq!(
            download(
                &shared,
                "/report.txt",
                here.path(),
                "report.txt",
                false,
                &mut |_| {}
            ),
            Ok(Copied::Exists)
        );
        assert_eq!(
            download(
                &shared,
                "/report.txt",
                here.path(),
                "report.txt",
                true,
                &mut |_| {}
            ),
            Ok(Copied::Done(11))
        );
        assert_eq!(std::fs::read(&elsewhere).unwrap(), b"keep");
        assert!(private_file(&target));
        // No temporary files are left, also after a failed copy.
        assert!(download(
            &shared,
            "/missing",
            here.path(),
            "missing",
            false,
            &mut |_| {}
        )
        .is_err());
        let left: Vec<_> = std::fs::read_dir(here.path())
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".part"))
            .collect();
        assert!(left.is_empty());
        // Names that are not one plain component are refused.
        assert!(download(
            &shared,
            "/report.txt",
            here.path(),
            "../x",
            false,
            &mut |_| {}
        )
        .is_err());
    }

    #[test]
    fn an_upload_asks_before_it_replaces() {
        let host = TempDir::sub("files-up-host");
        let here = TempDir::sub("files-up-here");
        std::fs::write(here.join("a.txt"), b"local").unwrap();
        std::fs::write(host.join("a.txt"), b"theirs").unwrap();
        let shared = remote(host.path());
        assert_eq!(
            upload(
                &shared,
                &here.join("a.txt"),
                "/",
                "a.txt",
                false,
                &mut |_| {}
            ),
            Ok(Copied::Exists)
        );
        assert_eq!(std::fs::read(host.join("a.txt")).unwrap(), b"theirs");
        assert_eq!(
            upload(
                &shared,
                &here.join("a.txt"),
                "/",
                "a.txt",
                true,
                &mut |_| {}
            ),
            Ok(Copied::Done(5))
        );
        assert_eq!(std::fs::read(host.join("a.txt")).unwrap(), b"local");
        assert_eq!(
            upload(
                &shared,
                &here.join("a.txt"),
                "/",
                "b.txt",
                false,
                &mut |_| {}
            ),
            Ok(Copied::Done(5))
        );
    }

    /// Temporary `.part` files in `dir`.
    fn leftovers(dir: &Path) -> usize {
        std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".part"))
            .count()
    }

    #[test]
    fn a_replace_keeps_the_old_file_until_the_new_copy_is_complete() {
        use std::os::unix::fs::PermissionsExt;
        // With `posix-rename@openssh.com` (one step) and without it (remove, then rename).
        for atomic in [true, false] {
            let host = TempDir::sub("files-replace-host");
            let here = TempDir::sub("files-replace-here");
            std::fs::write(here.join("a.txt"), b"new content").unwrap();
            std::fs::write(host.join("a.txt"), b"old").unwrap();
            std::fs::set_permissions(host.join("a.txt"), std::fs::Permissions::from_mode(0o640))
                .unwrap();
            let (reader, writer) = sftp::fake::start_with(host.path(), atomic);
            let shared = Shared::new(Session::over(reader, writer).expect("hello"));
            // While the copy runs, the old file is still whole.
            let mut seen_old = false;
            let copied = upload(
                &shared,
                &here.join("a.txt"),
                "/",
                "a.txt",
                true,
                &mut |_| seen_old = std::fs::read(host.join("a.txt")).unwrap() == b"old",
            );
            assert_eq!(copied, Ok(Copied::Done(11)), "{atomic}");
            assert!(seen_old, "{atomic}");
            assert_eq!(std::fs::read(host.join("a.txt")).unwrap(), b"new content");
            let mode = host.join("a.txt").metadata().unwrap().permissions().mode();
            assert_eq!(
                mode & 0o777,
                0o640,
                "the old file's permission bits, {atomic}"
            );
            assert_eq!(leftovers(host.path()), 0, "{atomic}");
            // A name that did not exist yet is simply created.
            assert_eq!(
                upload(
                    &shared,
                    &here.join("a.txt"),
                    "/",
                    "b.txt",
                    true,
                    &mut |_| {}
                ),
                Ok(Copied::Done(11))
            );
            assert_eq!(leftovers(host.path()), 0, "{atomic}");
        }
    }

    #[test]
    fn a_download_takes_no_more_than_the_stated_size() {
        let here = TempDir::sub("files-endless-here");
        // A host that states 5 bytes and then sends without end.
        let framed = |response: &sftp::Response| {
            let packet = sftp::encode(response);
            let mut out = (packet.len() as u32).to_be_bytes().to_vec();
            out.extend_from_slice(&packet);
            out
        };
        let mut replies = framed(&sftp::Response::Version(3));
        replies.extend(framed(&sftp::Response::Attrs {
            id: 1,
            attrs: sftp::Attrs {
                size: Some(5),
                ..sftp::Attrs::default()
            },
        }));
        replies.extend(framed(&sftp::Response::Handle {
            id: 2,
            handle: b"h".to_vec(),
        }));
        let limit = 5 + DOWNLOAD_MARGIN;
        let (mut id, mut offset) = (3, 0u64);
        loop {
            let want = (limit + 1 - offset).min(u64::from(sftp::CHUNK));
            replies.extend(framed(&sftp::Response::Data {
                id,
                data: vec![b'x'; want as usize],
            }));
            id += 1;
            let room = (limit - offset).min(want);
            offset += room;
            if room < want {
                break;
            }
        }
        replies.extend(framed(&sftp::Response::Status {
            id,
            code: sftp::OK,
            message: Vec::new(),
        }));
        let session =
            Session::over(Box::new(io::Cursor::new(replies)), Box::new(io::sink())).expect("hello");
        let shared = Shared::new(session);
        let copied = download(&shared, "/x", here.path(), "x", false, &mut |_| {});
        assert!(copied.is_err_and(|error| error.contains("more than")));
        assert!(!here.join("x").exists());
        assert_eq!(leftovers(here.path()), 0);
    }

    #[test]
    fn a_stopped_upload_removes_only_the_file_it_created() {
        let host = TempDir::sub("files-stop-host");
        let here = TempDir::sub("files-stop-here");
        // Several chunks, so the stop comes in the middle.
        std::fs::write(here.join("big.bin"), vec![7u8; 1 << 20]).unwrap();
        std::fs::write(host.join("old.bin"), b"theirs").unwrap();
        let shared = remote(host.path());
        let stop = AtomicBool::new(false);
        let stopped = upload_until(
            &shared,
            &here.join("big.bin"),
            "/",
            "big.bin",
            false,
            &mut |_| stop.store(true, Ordering::Relaxed),
            &stop,
        );
        assert!(stopped.is_err_and(|error| error.contains("removed")));
        assert!(!host.join("big.bin").exists(), "the partial file is gone");
        // A file to be replaced stays as it was, and the new copy goes.
        let stop = AtomicBool::new(false);
        let stopped = upload_until(
            &shared,
            &here.join("big.bin"),
            "/",
            "old.bin",
            true,
            &mut |_| stop.store(true, Ordering::Relaxed),
            &stop,
        );
        assert!(stopped.is_err_and(|error| error.contains("left as it was")));
        assert_eq!(std::fs::read(host.join("old.bin")).unwrap(), b"theirs");
        assert_eq!(leftovers(host.path()), 0);
        // The connection is still good.
        assert!(!shared.broken());
        assert_eq!(shared.is_folder("/"), Ok(true));
        assert_eq!(shared.is_folder("/old.bin"), Ok(false));
        assert!(shared.is_folder("/missing").is_err());
    }
}
