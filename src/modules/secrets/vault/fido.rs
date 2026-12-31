// SPDX-License-Identifier: GPL-3.0-or-later
//! A security key (YubiKey or another FIDO2 key) as the optional second factor of the vault,
//! and as the touch of the "confirm + touch" approval level.
//!
//! The work is done by the command line tools of libfido2 (`fido2-token`, `fido2-cred`,
//! `fido2-assert`, Debian/Ubuntu package `fido2-tools`), when they are installed; Patina never
//! installs anything. They are started by their absolute path from `PATH`, with arguments only
//! (no shell), an empty environment, no terminal (`setsid`, so a PIN prompt reads the PIN from
//! the pipe Patina gives, never from a terminal Patina was started in), a time limit and a cap
//! on their output.
//!
//! - Setting up makes a non-resident ES256 credential with the `hmac-secret` extension
//!   (relying party [`RP_ID`]); its id and public key go into the vault header.
//! - Unlocking asks the key for `hmac-secret` with the salt from the header (a touch); the
//!   32-byte answer is half of the key material (see `kdf.rs`).
//! - [`Fido2::touch`] asks for a fresh touch: an assertion over a random challenge.
//!
//! Every assertion is checked here, not trusted from the tool: the client data hash and the
//! relying party echo what was sent, the authenticator data has the relying party's hash and
//! the user-presence flag, and the ES256 signature over authenticator data and challenge
//! verifies with the credential's public key from the (authenticated) header.

use std::ffi::OsStr;
use std::fmt;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use aws_lc_rs::digest::{digest, SHA256};
use aws_lc_rs::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_ASN1};
use zeroize::Zeroizing;

use super::kdf::random;
use super::memory::{ct_eq, LockedBytes, Password};
use crate::i18n::tr;

/// The relying party of the vault's credentials (never a web origin).
pub const RP_ID: &str = "patina:secrets";
/// Longest credential id accepted.
pub const CREDENTIAL_ID_MAX: usize = 1024;
/// An uncompressed P-256 public key (`04 ‖ x ‖ y`).
pub const PUBLIC_KEY_LEN: usize = 65;
/// Length of the `hmac-secret` salt and answer.
pub const HMAC_LEN: usize = 32;
/// How long a tool may wait for the touch (the key gives up after about 30 seconds).
pub const TOUCH_TIMEOUT: Duration = Duration::from_secs(40);
/// How long listing the keys may take.
const LIST_TIMEOUT: Duration = Duration::from_secs(10);
/// Most bytes read from a tool.
const MAX_OUTPUT: u64 = 64 * 1024;
/// Most keys looked at.
const MAX_DEVICES: usize = 8;
/// Authenticator data flags.
const FLAG_UP: u8 = 0x01;
const FLAG_AT: u8 = 0x40;
const FLAG_ED: u8 = 0x80;

/// The tools' names.
const TOKEN: &str = "fido2-token";
const CRED: &str = "fido2-cred";
const ASSERT: &str = "fido2-assert";

/// A credential on a security key: its id (the key needs it back) and public key.
#[derive(Clone, PartialEq, Eq)]
pub struct Credential {
    pub id: Vec<u8>,
    pub public: [u8; PUBLIC_KEY_LEN],
}

impl fmt::Debug for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Credential({} byte id)", self.id.len())
    }
}

/// Why the security key did not do its part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FidoError {
    /// `fido2-token`, `fido2-cred` or `fido2-assert` is not installed.
    ToolsMissing,
    /// No security key is plugged in.
    NoKey,
    /// Setting up needs exactly one plugged-in key.
    SeveralKeys,
    /// The key did not confirm: not touched in time, refused, another key, a PIN needed and
    /// not given or wrong, or the tool failed.
    NotConfirmed,
    /// The answer did not verify (a wrong signature, no presence flag, a malformed answer).
    Invalid,
    /// The vault has no security key set up.
    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "part of the vault's API; only its tests use it so far"
        )
    )]
    NotSetUp,
}

impl FidoError {
    /// For the user.
    pub fn message(self) -> &'static str {
        match self {
            FidoError::ToolsMissing => tr(
                "The FIDO2 tools are not installed (fido2-token, fido2-cred, fido2-assert). Install them with: sudo apt install fido2-tools",
            ),
            FidoError::NoKey => tr("No security key found: plug it in and try again."),
            FidoError::SeveralKeys => tr(
                "More than one security key is plugged in: leave only the one to set up.",
            ),
            FidoError::NotConfirmed => tr(
                "The security key did not confirm: not touched in time, another key, or its PIN is needed.",
            ),
            FidoError::Invalid => tr("The answer of the security key did not verify."),
            FidoError::NotSetUp => tr("No security key is set up for the vault."),
        }
    }
}

impl fmt::Display for FidoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

/// A security key: the real one through the libfido2 tools ([`Fido2Cli`]), fakes in tests.
/// Every call blocks (up to [`TOUCH_TIMEOUT`] for a touch): never on the UI thread.
pub trait Fido2: Send + Sync {
    /// Makes a new credential with `hmac-secret` on the one plugged-in key (a touch; the PIN
    /// if the key has one).
    fn make_credential(&self, pin: Option<&Password>) -> Result<Credential, FidoError>;
    /// The key's `hmac-secret` answer for `salt` (a touch).
    fn hmac_secret(
        &self,
        credential: &Credential,
        salt: &[u8; HMAC_LEN],
    ) -> Result<LockedBytes, FidoError>;
    /// A fresh touch, checked against the credential.
    fn touch(&self, credential: &Credential) -> Result<(), FidoError>;
}

/// No security key support (vaults without a second factor, tests).
pub struct NoFido;

impl Fido2 for NoFido {
    fn make_credential(&self, _: Option<&Password>) -> Result<Credential, FidoError> {
        Err(FidoError::ToolsMissing)
    }

    fn hmac_secret(&self, _: &Credential, _: &[u8; HMAC_LEN]) -> Result<LockedBytes, FidoError> {
        Err(FidoError::ToolsMissing)
    }

    fn touch(&self, _: &Credential) -> Result<(), FidoError> {
        Err(FidoError::ToolsMissing)
    }
}

/// The libfido2 command line tools, found in `PATH`.
pub struct Fido2Cli {
    token: PathBuf,
    cred: PathBuf,
    assert: PathBuf,
    /// Tests: the challenge instead of a random one (so a fake tool can answer with a
    /// signature made beforehand).
    #[cfg(test)]
    challenge: Option<[u8; 32]>,
}

impl Fido2Cli {
    /// The tools in the system folders (not the user's `PATH`: a program planted there would
    /// get the salts and could hand back a secret it chose when a key is enrolled).
    #[cfg_attr(
        test,
        allow(dead_code, reason = "tests never look in the real folders")
    )]
    pub fn find() -> Result<Fido2Cli, FidoError> {
        Self::find_in(Some(std::ffi::OsStr::new(crate::envpath::SYSTEM_BIN)))
    }

    /// The tools in the directories of `path` (a `PATH` value).
    pub fn find_in(path: Option<&OsStr>) -> Result<Fido2Cli, FidoError> {
        let find = |name| crate::envpath::find_in_path(name, path).ok_or(FidoError::ToolsMissing);
        Ok(Fido2Cli {
            token: find(TOKEN)?,
            cred: find(CRED)?,
            assert: find(ASSERT)?,
            #[cfg(test)]
            challenge: None,
        })
    }

    fn challenge(&self) -> Result<[u8; 32], FidoError> {
        #[cfg(test)]
        if let Some(fixed) = self.challenge {
            return Ok(fixed);
        }
        random().map_err(|_| FidoError::NotConfirmed)
    }

    /// The plugged-in keys (`/dev/hidrawN`).
    fn devices(&self) -> Result<Vec<String>, FidoError> {
        let out = run(&self.token, &["-L"], None, b"", LIST_TIMEOUT)?;
        if !out.ok {
            return Err(FidoError::NoKey);
        }
        let text = std::str::from_utf8(&out.stdout).map_err(|_| FidoError::Invalid)?;
        let devices: Vec<String> = text
            .lines()
            .filter_map(|line| line.split_once(':').map(|(path, _)| path))
            .filter(|path| hidraw_path(path))
            .take(MAX_DEVICES)
            .map(str::to_owned)
            .collect();
        if devices.is_empty() {
            Err(FidoError::NoKey)
        } else {
            Ok(devices)
        }
    }

    /// An assertion on the first key that gives one; the `hmac-secret` answer if a salt was
    /// sent.
    fn assertion(
        &self,
        credential: &Credential,
        salt: Option<&[u8; HMAC_LEN]>,
    ) -> Result<Option<LockedBytes>, FidoError> {
        let mut last = FidoError::NotConfirmed;
        for device in self.devices()? {
            let challenge = self.challenge()?;
            let mut input = format!(
                "{}\n{RP_ID}\n{}\n",
                encode_base64(&challenge),
                encode_base64(&credential.id)
            );
            if let Some(salt) = salt {
                input.push_str(&encode_base64(salt));
                input.push('\n');
            }
            let mut args = vec!["-G"];
            if salt.is_some() {
                args.push("-h");
            }
            args.extend(["-p", &device]);
            let out = run(&self.assert, &args, None, input.as_bytes(), TOUCH_TIMEOUT)?;
            if !out.ok {
                // Another key, no touch, or an error: the next key may hold the credential.
                continue;
            }
            match check_assertion(&out.stdout, &challenge, credential, salt.is_some()) {
                Ok(secret) => return Ok(secret),
                Err(err) => last = err,
            }
        }
        Err(last)
    }
}

impl Fido2 for Fido2Cli {
    fn make_credential(&self, pin: Option<&Password>) -> Result<Credential, FidoError> {
        let devices = self.devices()?;
        let [device] = devices.as_slice() else {
            return Err(FidoError::SeveralKeys);
        };
        let challenge = self.challenge()?;
        let user_id: [u8; 32] = random().map_err(|_| FidoError::NotConfirmed)?;
        let input = format!(
            "{}\n{RP_ID}\npatina\n{}\n",
            encode_base64(&challenge),
            encode_base64(&user_id)
        );
        // The parameters go in a file (nothing secret in them), so stdin is free for the PIN.
        let dir = PrivateDir::new().map_err(|_| FidoError::NotConfirmed)?;
        let file = dir.0.join("param");
        crate::config::write_new(&file, input.as_bytes()).map_err(|_| FidoError::NotConfirmed)?;
        let file_arg = file.to_string_lossy().into_owned();
        let pin_line = pin_line(pin);
        let args = ["-M", "-h", "-i", &file_arg, device, "es256"];
        let out = run(&self.cred, &args, Some(&dir.0), &pin_line, TOUCH_TIMEOUT)?;
        if !out.ok {
            return Err(FidoError::NotConfirmed);
        }
        check_credential(&out.stdout, &challenge)
    }

    fn hmac_secret(
        &self,
        credential: &Credential,
        salt: &[u8; HMAC_LEN],
    ) -> Result<LockedBytes, FidoError> {
        self.assertion(credential, Some(salt))?
            .ok_or(FidoError::Invalid)
    }

    fn touch(&self, credential: &Credential) -> Result<(), FidoError> {
        self.assertion(credential, None).map(|_| ())
    }
}

/// `/dev/hidraw` and a number.
fn hidraw_path(path: &str) -> bool {
    path.strip_prefix("/dev/hidraw")
        .is_some_and(|n| (1..=4).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
}

/// A private temporary folder (mode 700), removed on drop.
struct PrivateDir(PathBuf);

impl PrivateDir {
    fn new() -> std::io::Result<PrivateDir> {
        use std::os::unix::fs::DirBuilderExt;
        let name: [u8; 16] = random()?;
        let dir = std::env::temp_dir().join(format!("patina-fido-{}", hex(&name)));
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        Ok(PrivateDir(dir))
    }
}

impl Drop for PrivateDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// What a tool printed, and whether it succeeded. Its output may hold the `hmac-secret`
/// answer: wiped when dropped.
struct ToolOutput {
    ok: bool,
    stdout: Zeroizing<Vec<u8>>,
}

/// Runs `program` with `args`: no shell, empty environment, no terminal, `input` on stdin,
/// stderr discarded, killed after `timeout` or when it writes more than [`MAX_OUTPUT`].
fn run(
    program: &Path,
    args: &[&str],
    cwd: Option<&Path>,
    input: &[u8],
    timeout: Duration,
) -> Result<ToolOutput, FidoError> {
    use std::os::unix::process::CommandExt;
    let mut command = Command::new(program);
    command
        .args(args)
        .env_clear()
        .current_dir(cwd.unwrap_or(Path::new("/")))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // SAFETY: between fork and exec the child only calls setsid(2) and prctl(2), which are
    // async-signal-safe and touch no memory of the parent.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            Ok(())
        });
    }
    let mut child = match crate::subprocess::retry_busy(|| command.spawn()) {
        Ok(child) => child,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(FidoError::ToolsMissing)
        }
        Err(_) => return Err(FidoError::NotConfirmed),
    };
    let kill = |child: &mut std::process::Child| {
        let _ = child.kill();
        let _ = child.wait();
    };
    // The input is small (well below a pipe's buffer): written at once, then closed.
    if let Some(mut stdin) = child.stdin.take() {
        if !input.is_empty() && stdin.write_all(input).is_err() {
            // The tool ended before reading (it failed); its status tells.
        }
    }
    let Some(mut stdout) = child.stdout.take() else {
        kill(&mut child);
        return Err(FidoError::NotConfirmed);
    };
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(read_output(&mut stdout));
    });
    let deadline = Instant::now() + timeout;
    let stdout = loop {
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(Ok(bytes)) if bytes.len() as u64 <= MAX_OUTPUT => break bytes,
            Ok(_) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                kill(&mut child);
                return Err(FidoError::Invalid);
            }
            Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() >= deadline => {
                kill(&mut child);
                return Err(FidoError::NotConfirmed);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    };
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return Ok(ToolOutput {
                    ok: status.success(),
                    stdout,
                })
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                kill(&mut child);
                return Err(FidoError::NotConfirmed);
            }
        }
    }
}

/// The PIN and a line break for a tool's stdin, reserved at once: the PIN never moves to a
/// bigger buffer (which would leave an unwiped copy behind).
fn pin_line(pin: Option<&Password>) -> Zeroizing<Vec<u8>> {
    let mut line = Zeroizing::new(Vec::with_capacity(pin.map_or(0, |pin| pin.len() + 1)));
    if let Some(pin) = pin {
        line.extend_from_slice(pin.as_bytes());
        line.push(b'\n');
    }
    line
}

/// A tool's output up to one byte over [`MAX_OUTPUT`] (to tell), into a buffer of that size
/// reserved at once: the output (the `hmac-secret` answer) never moves to a bigger buffer.
fn read_output(out: &mut impl Read) -> std::io::Result<Zeroizing<Vec<u8>>> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(MAX_OUTPUT as usize + 1));
    out.take(MAX_OUTPUT + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn encode_base64(bytes: &[u8]) -> String {
    crate::base64::encode(bytes)
}

/// Strict standard base64 with padding (as OpenSSL writes it), at most `max` bytes decoded;
/// the result is wiped when dropped.
fn decode_base64(text: &str, max: usize) -> Option<Zeroizing<Vec<u8>>> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) || bytes.len() / 4 * 3 > max + 2 {
        return None;
    }
    let value = |c: u8| -> Option<u32> {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        Some(u32::from(v))
    };
    let mut out = Zeroizing::new(Vec::with_capacity(bytes.len() / 4 * 3));
    let chunks = bytes.len() / 4;
    for (i, chunk) in bytes.chunks(4).enumerate() {
        let last = i + 1 == chunks;
        let pad = chunk.iter().rev().take_while(|c| **c == b'=').count();
        if pad > 2 || (pad > 0 && !last) {
            return None;
        }
        let mut n = 0u32;
        for (j, c) in chunk.iter().enumerate() {
            let v = if j >= 4 - pad { 0 } else { value(*c)? };
            n = (n << 6) | v;
        }
        let three = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        // The bits that padding leaves over must be zero (one encoding per value).
        if (pad == 1 && three[2] != 0) || (pad == 2 && (three[1] != 0 || three[2] != 0)) {
            return None;
        }
        out.extend_from_slice(&three[..3 - pad]);
    }
    (out.len() <= max).then_some(out)
}

/// The content of a CBOR byte string that is all of `bytes`.
fn cbor_bytes(bytes: &[u8]) -> Option<&[u8]> {
    let mut r = Cbor { bytes, at: 0 };
    let (major, len) = r.head()?;
    if major != 2 {
        return None;
    }
    let content = r.take(usize::try_from(len).ok()?)?;
    (r.at == bytes.len()).then_some(content)
}

/// Just enough CBOR for authenticator data and an EC2 COSE key.
struct Cbor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cbor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let part = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(part)
    }

    /// Major type and argument of the next item (no indefinite lengths).
    fn head(&mut self) -> Option<(u8, u64)> {
        let first = self.take(1)?[0];
        let major = first >> 5;
        let info = first & 0x1f;
        let arg = match info {
            0..=23 => u64::from(info),
            24 => u64::from(self.take(1)?[0]),
            25 => u64::from(u16::from_be_bytes(self.take(2)?.try_into().ok()?)),
            26 => u64::from(u32::from_be_bytes(self.take(4)?.try_into().ok()?)),
            27 => u64::from_be_bytes(self.take(8)?.try_into().ok()?),
            _ => return None,
        };
        Some((major, arg))
    }

    /// An integer item (major 0 or 1).
    fn int(&mut self) -> Option<i64> {
        match self.head()? {
            (0, n) => i64::try_from(n).ok(),
            (1, n) => i64::try_from(n).ok().map(|n| -1 - n),
            _ => None,
        }
    }
}

/// The public key in an EC2 COSE key (P-256, ES256); the reader stands after it.
fn cose_p256(r: &mut Cbor<'_>) -> Option<[u8; PUBLIC_KEY_LEN]> {
    let (major, pairs) = r.head()?;
    if major != 5 || pairs > 16 {
        return None;
    }
    let (mut kty, mut alg, mut crv, mut x, mut y) = (None, None, None, None, None);
    for _ in 0..pairs {
        let key = r.int()?;
        let save = r.at;
        let (major, arg) = r.head()?;
        match major {
            0 | 1 => {
                r.at = save;
                let value = r.int()?;
                match key {
                    1 => kty = Some(value),
                    3 => alg = Some(value),
                    -1 => crv = Some(value),
                    _ => {}
                }
            }
            2 => {
                let value = r.take(usize::try_from(arg).ok()?)?;
                match key {
                    -2 => x = Some(value),
                    -3 => y = Some(value),
                    _ => {}
                }
            }
            _ => return None,
        }
    }
    // kty EC2 (2), alg ES256 (-7), crv P-256 (1), 32-byte coordinates.
    if (kty, alg, crv) != (Some(2), Some(-7), Some(1)) {
        return None;
    }
    let (x, y) = (x?, y?);
    if x.len() != 32 || y.len() != 32 {
        return None;
    }
    let mut public = [0u8; PUBLIC_KEY_LEN];
    public[0] = 0x04;
    public[1..33].copy_from_slice(x);
    public[33..].copy_from_slice(y);
    Some(public)
}

/// Checks the start of authenticator data: our relying party and the presence flag. The flags.
fn check_auth_data(auth: &[u8]) -> Result<u8, FidoError> {
    if auth.len() < 37 {
        return Err(FidoError::Invalid);
    }
    let rp_hash = digest(&SHA256, RP_ID.as_bytes());
    if !ct_eq(&auth[..32], rp_hash.as_ref()) {
        return Err(FidoError::Invalid);
    }
    let flags = auth[32];
    if flags & FLAG_UP == 0 {
        return Err(FidoError::Invalid);
    }
    Ok(flags)
}

/// The lines of a tool's output (at most `max`).
fn lines(out: &[u8], max: usize) -> Result<Vec<&str>, FidoError> {
    let text = std::str::from_utf8(out).map_err(|_| FidoError::Invalid)?;
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() > max {
        return Err(FidoError::Invalid);
    }
    Ok(lines)
}

/// The credential in the output of `fido2-cred -M`.
fn check_credential(out: &[u8], challenge: &[u8; 32]) -> Result<Credential, FidoError> {
    let lines = lines(out, 8)?;
    // client data hash, relying party, format, authenticator data, credential id, signature,
    // [certificate], [largeBlobKey]
    if lines.len() < 6 {
        return Err(FidoError::Invalid);
    }
    let invalid = || FidoError::Invalid;
    let echoed = decode_base64(lines[0], 32).ok_or_else(invalid)?;
    if !ct_eq(&echoed, challenge) || lines[1] != RP_ID || lines[2].is_empty() {
        return Err(FidoError::Invalid);
    }
    let auth_cbor = decode_base64(lines[3], 16 * 1024).ok_or_else(invalid)?;
    let auth = cbor_bytes(&auth_cbor).ok_or_else(invalid)?;
    let id = decode_base64(lines[4], CREDENTIAL_ID_MAX).ok_or_else(invalid)?;
    let flags = check_auth_data(auth)?;
    if flags & FLAG_AT == 0 {
        return Err(FidoError::Invalid);
    }
    // rpIdHash 32, flags 1, counter 4, AAGUID 16, id length 2, id, COSE key, [extensions]
    let mut r = Cbor {
        bytes: auth,
        at: 37 + 16,
    };
    let len = usize::from(u16::from_be_bytes(
        r.take(2)
            .ok_or_else(invalid)?
            .try_into()
            .map_err(|_| invalid())?,
    ));
    let in_auth = r.take(len).ok_or_else(invalid)?;
    if id.is_empty() || in_auth != id.as_slice() {
        return Err(FidoError::Invalid);
    }
    let public = cose_p256(&mut r).ok_or_else(invalid)?;
    if r.at != auth.len() && flags & FLAG_ED == 0 {
        return Err(FidoError::Invalid);
    }
    Ok(Credential {
        id: id.to_vec(),
        public,
    })
}

/// Checks the output of `fido2-assert -G` against what was asked; the `hmac-secret` answer
/// when one was asked for.
fn check_assertion(
    out: &[u8],
    challenge: &[u8; 32],
    credential: &Credential,
    hmac: bool,
) -> Result<Option<LockedBytes>, FidoError> {
    let lines = lines(out, 6)?;
    // client data hash, relying party, authenticator data, signature, [hmac secret]
    let want = if hmac { 5 } else { 4 };
    if lines.len() != want {
        return Err(FidoError::Invalid);
    }
    let invalid = || FidoError::Invalid;
    let echoed = decode_base64(lines[0], 32).ok_or_else(invalid)?;
    if !ct_eq(&echoed, challenge) || lines[1] != RP_ID {
        return Err(FidoError::Invalid);
    }
    let auth_cbor = decode_base64(lines[2], 16 * 1024).ok_or_else(invalid)?;
    let auth = cbor_bytes(&auth_cbor).ok_or_else(invalid)?;
    check_auth_data(auth)?;
    let signature = decode_base64(lines[3], 256).ok_or_else(invalid)?;
    let mut signed = Vec::with_capacity(auth.len() + 32);
    signed.extend_from_slice(auth);
    signed.extend_from_slice(challenge);
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, &credential.public)
        .verify(&signed, &signature)
        .map_err(|_| invalid())?;
    if !hmac {
        return Ok(None);
    }
    let secret = decode_base64(lines[4], HMAC_LEN).ok_or_else(invalid)?;
    if secret.len() != HMAC_LEN {
        return Err(FidoError::Invalid);
    }
    Ok(Some(LockedBytes::from_slice(&secret)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use aws_lc_rs::rand::SystemRandom;
    use aws_lc_rs::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};
    use std::os::unix::fs::PermissionsExt;

    pub(crate) const CHALLENGE: [u8; 32] = [0x5a; 32];

    /// A software security key: signs what the fake tools print.
    pub(crate) struct SoftKey {
        pair: EcdsaKeyPair,
        pub id: Vec<u8>,
    }

    impl SoftKey {
        pub(crate) fn new() -> SoftKey {
            SoftKey {
                pair: EcdsaKeyPair::generate(&ECDSA_P256_SHA256_ASN1_SIGNING).unwrap(),
                id: vec![0xc7; 48],
            }
        }

        pub(crate) fn credential(&self) -> Credential {
            Credential {
                id: self.id.clone(),
                public: self.pair.public_key().as_ref().try_into().unwrap(),
            }
        }

        fn cbor_bytes(content: &[u8]) -> Vec<u8> {
            let mut out = Vec::new();
            match content.len() {
                n @ 0..=23 => out.push(0x40 | n as u8),
                n @ 24..=255 => out.extend([0x58, n as u8]),
                n => {
                    out.push(0x59);
                    out.extend((n as u16).to_be_bytes());
                }
            }
            out.extend_from_slice(content);
            out
        }

        fn auth_base(flags: u8) -> Vec<u8> {
            let mut auth = digest(&SHA256, RP_ID.as_bytes()).as_ref().to_vec();
            auth.push(flags);
            auth.extend(7u32.to_be_bytes());
            auth
        }

        /// The output of `fido2-cred -M` for this key.
        pub(crate) fn cred_output(&self, challenge: &[u8; 32]) -> String {
            let public = self.pair.public_key().as_ref();
            let mut auth = Self::auth_base(FLAG_UP | FLAG_AT | FLAG_ED);
            auth.extend([0u8; 16]);
            auth.extend((self.id.len() as u16).to_be_bytes());
            auth.extend(&self.id);
            auth.extend([0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21, 0x58, 0x20]);
            auth.extend(&public[1..33]);
            auth.extend([0x22, 0x58, 0x20]);
            auth.extend(&public[33..]);
            // extensions: {"hmac-secret": true}
            auth.extend([0xa1, 0x6b]);
            auth.extend(b"hmac-secret");
            auth.push(0xf5);
            format!(
                "{}\n{RP_ID}\npacked\n{}\n{}\n{}\n",
                encode_base64(challenge),
                encode_base64(&Self::cbor_bytes(&auth)),
                encode_base64(&self.id),
                encode_base64(b"attestation signature, not checked"),
            )
        }

        /// The output of `fido2-assert -G` for this key; `hmac`: the answer to include.
        pub(crate) fn assert_output(
            &self,
            challenge: &[u8; 32],
            flags: u8,
            hmac: Option<&[u8]>,
        ) -> String {
            let auth = Self::auth_base(flags);
            let mut signed = auth.clone();
            signed.extend_from_slice(challenge);
            let signature = self.pair.sign(&SystemRandom::new(), &signed).unwrap();
            let mut out = format!(
                "{}\n{RP_ID}\n{}\n{}\n",
                encode_base64(challenge),
                encode_base64(&Self::cbor_bytes(&auth)),
                encode_base64(signature.as_ref()),
            );
            if let Some(hmac) = hmac {
                out.push_str(&encode_base64(hmac));
                out.push('\n');
            }
            out
        }
    }

    /// Fake libfido2 tools in a temporary folder: each records its arguments and input there
    /// and prints the prepared `<tool>.out`, or fails when `<tool>.fail` exists.
    pub(crate) struct FakeTools {
        pub dir: crate::test_dir::TempDir,
    }

    impl FakeTools {
        pub(crate) fn new(devices: &str) -> FakeTools {
            let dir = crate::test_dir::TempDir::for_programs();
            let tools = FakeTools { dir };
            tools.set("fido2-token.out", devices);
            for tool in [TOKEN, CRED, ASSERT] {
                tools.install(tool);
            }
            tools
        }

        pub(crate) fn path(&self, name: &str) -> PathBuf {
            self.dir.0.join(name)
        }

        pub(crate) fn install(&self, tool: &str) {
            let d = self.dir.0.display();
            let script = format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{d}/{tool}.args'\n\
                 while [ $# -gt 0 ]; do [ \"$1\" = -i ] && cp \"$2\" '{d}/{tool}.param'; shift; done\n\
                 cat > '{d}/{tool}.in'\n\
                 [ -e '{d}/{tool}.fail' ] && exit 1\n\
                 cat '{d}/{tool}.out'\n"
            );
            let path = self.path(tool);
            crate::config::write_new(&path, script.as_bytes()).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }

        pub(crate) fn set(&self, name: &str, content: &str) {
            let path = self.path(name);
            let _ = std::fs::remove_file(&path);
            crate::config::write_new(&path, content.as_bytes()).unwrap();
        }

        pub(crate) fn read(&self, name: &str) -> String {
            std::fs::read_to_string(self.path(name)).unwrap_or_default()
        }

        pub(crate) fn cli(&self) -> Fido2Cli {
            let mut cli = Fido2Cli::find_in(Some(self.dir.0.as_os_str())).unwrap();
            cli.challenge = Some(CHALLENGE);
            cli
        }
    }

    pub(crate) const ONE_KEY: &str =
        "/dev/hidraw3: vendor=0x1050, product=0x0407 (Yubico YubiKey OTP+FIDO+CCID)\n";

    #[test]
    fn missing_tools_name_the_package() {
        let tools = FakeTools::new(ONE_KEY);
        std::fs::remove_file(tools.path(ASSERT)).unwrap();
        let err = Fido2Cli::find_in(Some(tools.dir.0.as_os_str())).err();
        assert_eq!(err, Some(FidoError::ToolsMissing));
        assert!(FidoError::ToolsMissing
            .message()
            .contains("sudo apt install fido2-tools"));
        assert_eq!(Fido2Cli::find_in(None).err(), Some(FidoError::ToolsMissing));
    }

    #[test]
    fn a_credential_is_made_and_checked() {
        let tools = FakeTools::new(ONE_KEY);
        let key = SoftKey::new();
        tools.set("fido2-cred.out", &key.cred_output(&CHALLENGE));
        let credential = tools.cli().make_credential(None).unwrap();
        assert_eq!(credential, key.credential());
        // Arguments only, the device from the list, hmac-secret, ES256; no PIN on stdin.
        let args = tools.read("fido2-cred.args");
        let args: Vec<&str> = args.lines().collect();
        assert_eq!(args[..3], ["-M", "-h", "-i"]);
        assert_eq!(args[4..], ["/dev/hidraw3", "es256"]);
        let param = tools.read("fido2-cred.param");
        let param: Vec<&str> = param.lines().collect();
        assert_eq!(param[0], encode_base64(&CHALLENGE));
        assert_eq!(param[1..3], [RP_ID, "patina"]);
        assert_eq!(decode_base64(param[3], 32).unwrap().len(), 32);
        assert_eq!(tools.read("fido2-cred.in"), "");
        // The parameter folder is gone again.
        assert!(!Path::new(args[3]).exists());
        // With a PIN: on stdin, one line.
        tools
            .cli()
            .make_credential(Some(&Password::new(b"123456")))
            .unwrap();
        assert_eq!(tools.read("fido2-cred.in"), "123456\n");
    }

    #[test]
    fn making_a_credential_needs_exactly_one_key_and_a_valid_answer() {
        let tools = FakeTools::new("");
        let cli = tools.cli();
        assert_eq!(cli.make_credential(None).err(), Some(FidoError::NoKey));
        tools.set(
            "fido2-token.out",
            &format!("{ONE_KEY}/dev/hidraw9: vendor=0x1050, product=0x0407 (Second)\n"),
        );
        assert_eq!(
            cli.make_credential(None).err(),
            Some(FidoError::SeveralKeys)
        );
        // Lines that are no hidraw device do not count.
        tools.set(
            "fido2-token.out",
            &format!("{ONE_KEY}pcsc://slot0: vendor=0x0000\n/dev/hidraw1x: odd\n; rm -rf ~: x\n"),
        );
        let key = SoftKey::new();
        tools.set("fido2-cred.out", &key.cred_output(&CHALLENGE));
        assert!(cli.make_credential(None).is_ok());
        // No touch (the tool fails).
        tools.set("fido2-cred.fail", "");
        assert_eq!(
            cli.make_credential(None).err(),
            Some(FidoError::NotConfirmed)
        );
        std::fs::remove_file(tools.path("fido2-cred.fail")).unwrap();
        // Another challenge echoed, another relying party, a broken key: refused.
        for bad in [
            key.cred_output(&[1; 32]),
            key.cred_output(&CHALLENGE).replace(RP_ID, "example.com"),
            key.cred_output(&CHALLENGE).replacen("packed", "", 1),
            "garbage\n".into(),
            String::new(),
        ] {
            tools.set("fido2-cred.out", &bad);
            assert_eq!(
                cli.make_credential(None).err(),
                Some(FidoError::Invalid),
                "{bad}"
            );
        }
    }

    #[test]
    fn hmac_secret_is_checked_and_returned() {
        let tools = FakeTools::new(ONE_KEY);
        let key = SoftKey::new();
        let answer = [0x42u8; 32];
        tools.set(
            "fido2-assert.out",
            &key.assert_output(&CHALLENGE, FLAG_UP | FLAG_ED, Some(&answer)),
        );
        let salt = [0x33u8; 32];
        let secret = tools.cli().hmac_secret(&key.credential(), &salt).unwrap();
        assert_eq!(secret.as_slice(), answer);
        assert_eq!(
            tools.read("fido2-assert.args"),
            "-G\n-h\n-p\n/dev/hidraw3\n"
        );
        assert_eq!(
            tools.read("fido2-assert.in"),
            format!(
                "{}\n{RP_ID}\n{}\n{}\n",
                encode_base64(&CHALLENGE),
                encode_base64(&key.id),
                encode_base64(&salt)
            )
        );
    }

    #[test]
    fn assertions_without_touch_or_with_a_wrong_signature_fail() {
        let tools = FakeTools::new(ONE_KEY);
        let key = SoftKey::new();
        let other = SoftKey::new();
        let cli = tools.cli();
        let salt = [0x33u8; 32];
        // No touch: the tool fails.
        tools.set("fido2-assert.fail", "");
        assert_eq!(
            cli.hmac_secret(&key.credential(), &salt).err(),
            Some(FidoError::NotConfirmed)
        );
        assert_eq!(
            cli.touch(&key.credential()).err(),
            Some(FidoError::NotConfirmed)
        );
        std::fs::remove_file(tools.path("fido2-assert.fail")).unwrap();
        let answer = [0x42u8; 32];
        for bad in [
            // Signed by another key.
            other.assert_output(&CHALLENGE, FLAG_UP, Some(&answer)),
            // Without the presence flag.
            key.assert_output(&CHALLENGE, 0, Some(&answer)),
            // An old challenge (replayed answer).
            key.assert_output(&[9; 32], FLAG_UP, Some(&answer)),
            // A short answer.
            key.assert_output(&CHALLENGE, FLAG_UP, Some(&answer[..16])),
            // No answer.
            key.assert_output(&CHALLENGE, FLAG_UP, None),
            "\n\n\n\n\n".into(),
        ] {
            tools.set("fido2-assert.out", &bad);
            assert_eq!(
                cli.hmac_secret(&key.credential(), &salt).err(),
                Some(FidoError::Invalid),
                "{bad}"
            );
        }
        // No key plugged in.
        tools.set("fido2-token.out", "");
        assert_eq!(cli.touch(&key.credential()).err(), Some(FidoError::NoKey));
    }

    #[test]
    fn a_fresh_touch_is_verified() {
        let tools = FakeTools::new(ONE_KEY);
        let key = SoftKey::new();
        tools.set(
            "fido2-assert.out",
            &key.assert_output(&CHALLENGE, FLAG_UP, None),
        );
        tools.cli().touch(&key.credential()).unwrap();
        assert_eq!(tools.read("fido2-assert.args"), "-G\n-p\n/dev/hidraw3\n");
        // An hmac answer where none was asked for is a malformed answer.
        tools.set(
            "fido2-assert.out",
            &key.assert_output(&CHALLENGE, FLAG_UP, Some(&[1; 32])),
        );
        assert_eq!(
            tools.cli().touch(&key.credential()).err(),
            Some(FidoError::Invalid)
        );
    }

    /// Attack: device names from `fido2-token -L` that are options, paths elsewhere or
    /// garbage never become an argument of `fido2-assert`.
    #[test]
    fn hostile_device_names_never_reach_the_tool() {
        let key = SoftKey::new();
        for devices in [
            "-h: evil\n",
            "--output=/tmp/x: evil\n",
            "/dev/hidraw3 -o /tmp/x: evil\n",
            "/dev/hidraw3/../sda: evil\n",
            "/dev/hidraw99999: evil\n",
            " /dev/hidraw3: evil\n",
            "/dev/hidraw3\n",
            "",
        ] {
            let tools = FakeTools::new(devices);
            tools.set(
                "fido2-assert.out",
                &key.assert_output(&CHALLENGE, FLAG_UP, None),
            );
            assert_eq!(
                tools.cli().touch(&key.credential()).err(),
                Some(FidoError::NoKey),
                "{devices:?}"
            );
            assert_eq!(tools.read("fido2-assert.args"), "", "{devices:?}");
        }
    }

    /// Attack: the tools get nothing of Patina's environment (no `BW_SESSION`, no
    /// `LD_PRELOAD`, no `HOME`) and no terminal to read a PIN from (a session of their own).
    #[test]
    fn the_tools_run_without_environment_or_terminal() {
        let tools = FakeTools::new(ONE_KEY);
        let key = SoftKey::new();
        tools.set(
            "fido2-assert.out",
            &key.assert_output(&CHALLENGE, FLAG_UP, None),
        );
        let d = tools.dir.0.display();
        let script = format!(
            "#!/bin/sh\nenv > '{d}/env'\ncat /proc/$$/stat > '{d}/stat'\necho $$ > '{d}/pid'\n\
             cat > /dev/null\ncat '{d}/fido2-assert.out'\n"
        );
        let path = tools.path(ASSERT);
        std::fs::remove_file(&path).unwrap();
        crate::config::write_new(&path, script.as_bytes()).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        tools.cli().touch(&key.credential()).unwrap();
        let env = tools.read("env");
        for name in ["HOME=", "XDG_", "BW_SESSION", "LD_PRELOAD", "USER="] {
            assert!(!env.contains(name), "{name} in {env:?}");
        }
        // /proc/<pid>/stat: pid (comm) state ppid pgrp session tty_nr ...
        let stat = tools.read("stat");
        let after = stat.rsplit_once(')').expect("a stat line").1;
        let fields: Vec<&str> = after.split_whitespace().collect();
        let pid = tools.read("pid").trim().to_owned();
        assert_eq!(fields[3], pid, "a session of its own: {stat}");
        assert_eq!(fields[4], "0", "no controlling terminal: {stat}");
    }

    /// Attack: a tool that floods its output is cut off at the cap; nothing it printed is
    /// taken.
    #[test]
    fn a_flooding_tool_is_cut_off() {
        let flood = format!("/dev/hidraw3: {}\n", "x".repeat(MAX_OUTPUT as usize + 10));
        let tools = FakeTools::new(&flood);
        let key = SoftKey::new();
        assert_eq!(
            tools.cli().touch(&key.credential()).err(),
            Some(FidoError::Invalid)
        );
        assert_eq!(tools.read("fido2-assert.args"), "");
        // An answer over the cap from the assert tool: refused as well.
        let tools = FakeTools::new(ONE_KEY);
        let mut answer = key.assert_output(&CHALLENGE, FLAG_UP, None);
        answer.push_str(&"A".repeat(MAX_OUTPUT as usize));
        tools.set("fido2-assert.out", &answer);
        assert_eq!(
            tools.cli().touch(&key.credential()).err(),
            Some(FidoError::Invalid)
        );
    }

    /// Attack: a recorded answer (to an earlier challenge) is replayed; the fresh challenge
    /// makes it fail even though its signature is genuine.
    #[test]
    fn a_replayed_touch_does_not_verify() {
        let tools = FakeTools::new(ONE_KEY);
        let key = SoftKey::new();
        let old = [0x11; 32];
        tools.set("fido2-assert.out", &key.assert_output(&old, FLAG_UP, None));
        assert_eq!(
            tools.cli().touch(&key.credential()).err(),
            Some(FidoError::Invalid)
        );
        // The echo forged to the fresh challenge, the signature still over the old one.
        let replay = key.assert_output(&old, FLAG_UP, None);
        let forged = replay.replacen(&encode_base64(&old), &encode_base64(&CHALLENGE), 1);
        tools.set("fido2-assert.out", &forged);
        assert_eq!(
            tools.cli().touch(&key.credential()).err(),
            Some(FidoError::Invalid)
        );
    }

    /// The PIN and the tool's output (the `hmac-secret` answer) stay in the one buffer they
    /// got: nothing is left behind in a buffer given up when it grew.
    #[test]
    fn pin_and_tool_output_never_move() {
        let pin = Password::new(b"12345678901234567890");
        let line = pin_line(Some(&pin));
        assert_eq!(line.as_slice(), b"12345678901234567890\n");
        assert_eq!(line.capacity(), 21);
        assert!(pin_line(None).is_empty());
        /// A reader that hands out its bytes a few at a time.
        struct Trickle(Vec<u8>, usize);
        impl Read for Trickle {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let n = buf.len().min(7).min(self.0.len() - self.1);
                buf[..n].copy_from_slice(&self.0[self.1..self.1 + n]);
                self.1 += n;
                Ok(n)
            }
        }
        for len in [0, 100, 5000, MAX_OUTPUT as usize, MAX_OUTPUT as usize + 50] {
            let out = read_output(&mut Trickle(vec![b'a'; len], 0)).unwrap();
            assert_eq!(out.len(), len.min(MAX_OUTPUT as usize + 1));
            assert_eq!(out.capacity(), MAX_OUTPUT as usize + 1, "{len}");
        }
    }

    #[test]
    fn strict_base64_and_cbor() {
        assert_eq!(decode_base64("aGk=", 10).unwrap().as_slice(), b"hi");
        assert_eq!(decode_base64("aGVsbG8=", 10).unwrap().as_slice(), b"hello");
        for bad in [
            "", "aGk", "aG=k", "aGl=", "a===", "aGk=aGk=", "aGk\n", "aG k",
        ] {
            assert!(decode_base64(bad, 10).is_none(), "{bad:?}");
        }
        assert!(decode_base64("aGVsbG8=", 4).is_none());
        for len in 0..40 {
            let data: Vec<u8> = (0..len as u8).collect();
            assert_eq!(
                decode_base64(&encode_base64(&data), 64).map(|d| d.to_vec()),
                (len > 0).then_some(data)
            );
        }
        assert_eq!(cbor_bytes(&[0x43, 1, 2, 3]), Some(&[1u8, 2, 3][..]));
        assert_eq!(cbor_bytes(&[0x43, 1, 2]), None);
        assert_eq!(cbor_bytes(&[0x43, 1, 2, 3, 4]), None);
        assert_eq!(cbor_bytes(&[0x63, 1, 2, 3]), None);
        assert_eq!(
            cbor_bytes(&[0x5b, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]),
            None
        );
        assert_eq!(cbor_bytes(&[0x5f]), None);
        assert!(hidraw_path("/dev/hidraw0") && hidraw_path("/dev/hidraw12"));
        for bad in [
            "/dev/hidraw",
            "/dev/hidraw1x",
            "/dev/sda",
            "dev/hidraw1",
            "/dev/hidraw12345",
        ] {
            assert!(!hidraw_path(bad), "{bad}");
        }
    }

    #[test]
    fn malformed_authenticator_data_never_panics() {
        let key = SoftKey::new();
        let good = key.cred_output(&CHALLENGE);
        let lines: Vec<&str> = good.lines().collect();
        let auth = decode_base64(lines[3], 4096).unwrap();
        for cut in 0..auth.len() {
            for flip in [None, Some(0x01u8), Some(0x80)] {
                let mut bad = auth.to_vec();
                if let Some(flip) = flip {
                    bad[cut] ^= flip;
                } else {
                    bad.truncate(cut);
                }
                let mut out = lines.clone();
                let encoded = encode_base64(&bad);
                out[3] = &encoded;
                let _ = check_credential(out.join("\n").as_bytes(), &CHALLENGE);
            }
        }
    }
}
