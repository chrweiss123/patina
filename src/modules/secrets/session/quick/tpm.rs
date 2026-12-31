// SPDX-License-Identifier: GPL-3.0-or-later
//! `Q` sealed to the TPM 2.0, mode "tpm". It needs the `tpm2-tools` (`tpm2_createprimary`,
//! `tpm2_createpolicy`, `tpm2_create`, `tpm2_load`, `tpm2_unseal`) in `PATH` and access to the
//! resource manager `/dev/tpmrm0` (a member of the group `tss`); Patina installs nothing and
//! changes no permission. Without both the mode is shown as not available, with the reason.
//!
//! * Seal: a primary key in the owner hierarchy, a PCR policy over **PCR 7** (the secure boot
//!   state: the firmware's keys and the signed boot path), and a sealed data object holding `Q`.
//!   The tools get `Q` on standard input; contexts live in a private temporary folder that is
//!   removed at once and hold no secret. The object's public and private parts (useless on any
//!   other TPM) are kept in a file in the runtime folder next to the blob.
//! * Unseal: load the object under the same primary key and unseal with the PCR policy. A changed
//!   secure boot state (other firmware keys, booting something else) makes the TPM refuse.
//!
//! The tools are looked for in the system folders only (never in the user's `PATH`: a program
//! planted there would get `Q`) and run by absolute path, with arguments only (no shell), an empty environment, no
//! terminal, a time limit and a cap on their output. The tool layer is [`TpmTools`], so the
//! steps are tested with a fake.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use zeroize::Zeroizing;

use super::{KeyHolder, QuickError, Unavailable};
use crate::modules::secrets::session::settings::QuickMode;

const TIMEOUT: Duration = Duration::from_secs(20);
const DEVICE: &str = "/dev/tpmrm0";
const TOOLS: [&str; 5] = [
    "tpm2_createprimary",
    "tpm2_createpolicy",
    "tpm2_create",
    "tpm2_load",
    "tpm2_unseal",
];
/// The PCR bank and index of the policy.
const PCR: &str = "sha256:7";

/// What the TPM steps need from the outside: run a tool, say whether the TPM is usable.
pub trait TpmTools: Send + Sync {
    fn usable(&self) -> bool;
    /// Runs the tool `name` in `dir` with `args` and `input` on standard input; the output on
    /// standard output (wiped when dropped), `None` if it failed.
    fn run(
        &self,
        name: &str,
        args: &[&str],
        dir: &Path,
        input: &[u8],
    ) -> Option<Zeroizing<Vec<u8>>>;
}

/// The real tools.
pub struct SystemTools {
    paths: Vec<(&'static str, PathBuf)>,
}

impl SystemTools {
    pub fn find() -> SystemTools {
        SystemTools {
            paths: TOOLS
                .iter()
                .filter_map(|name| crate::envpath::find_system(name).map(|p| (*name, p)))
                .collect(),
        }
    }
}

impl TpmTools for SystemTools {
    fn usable(&self) -> bool {
        self.paths.len() == TOOLS.len()
            && std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(DEVICE)
                .is_ok()
    }

    fn run(
        &self,
        name: &str,
        args: &[&str],
        dir: &Path,
        input: &[u8],
    ) -> Option<Zeroizing<Vec<u8>>> {
        use std::os::unix::process::CommandExt;
        let program = &self.paths.iter().find(|(n, _)| *n == name)?.1;
        let mut command = Command::new(program);
        command
            .args(args)
            .env_clear()
            .current_dir(dir)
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
        let mut child = crate::subprocess::retry_busy(|| command.spawn()).ok()?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input);
        }
        let mut stdout = child.stdout.take()?;
        // The answer is at most a few hundred bytes (a context or a 32-byte secret): one
        // buffer of a fixed size, so nothing is copied when it grows.
        let reader = std::thread::spawn(move || {
            let mut buf = Zeroizing::new(vec![0u8; 4096]);
            let mut len = 0;
            while len < buf.len() {
                match stdout.read(&mut buf[len..]) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => len += n,
                }
            }
            buf.truncate(len);
            buf
        });
        let deadline = Instant::now() + TIMEOUT;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = reader.join();
                    return None;
                }
            }
        };
        let out = reader.join().ok()?;
        status.success().then_some(out)
    }
}

pub struct TpmHolder {
    tools: Box<dyn TpmTools>,
    dir: Option<PathBuf>,
}

impl TpmHolder {
    #[cfg(not(test))]
    pub fn system() -> TpmHolder {
        TpmHolder {
            tools: Box::new(SystemTools::find()),
            dir: crate::instance::socket_dir(std::env::var_os("XDG_RUNTIME_DIR")).ok(),
        }
    }

    #[cfg(test)]
    pub fn new(tools: Box<dyn TpmTools>, dir: &Path) -> TpmHolder {
        TpmHolder {
            tools,
            dir: Some(dir.to_owned()),
        }
    }

    fn file(&self, label: &str) -> Option<PathBuf> {
        Some(self.dir.as_ref()?.join(format!("quick-{label}.tpm")))
    }

    /// A private folder for the contexts; removed on drop.
    fn work(&self) -> Option<WorkDir> {
        use std::os::unix::fs::DirBuilderExt;
        let parent = self.dir.as_ref()?;
        let random: [u8; 8] = crate::modules::secrets::vault2::crypto::random().ok()?;
        let name: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let path = parent.join(format!("tpm-{name}"));
        std::fs::DirBuilder::new().mode(0o700).create(&path).ok()?;
        Some(WorkDir(path))
    }

    fn primary(&self, dir: &Path) -> Option<()> {
        self.tools.run(
            "tpm2_createprimary",
            &["-C", "o", "-G", "ecc", "-g", "sha256", "-c", "primary.ctx"],
            dir,
            b"",
        )?;
        Some(())
    }
}

struct WorkDir(PathBuf);

impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl KeyHolder for TpmHolder {
    fn mode(&self) -> QuickMode {
        QuickMode::Tpm
    }

    fn available(&self) -> Result<(), Unavailable> {
        if self.dir.is_none() {
            return Err(Unavailable::RuntimeDir);
        }
        self.tools.usable().then_some(()).ok_or(Unavailable::Tpm)
    }

    fn put(&self, label: &str, key: &[u8; 32]) -> Result<(), QuickError> {
        self.available().map_err(QuickError::Unavailable)?;
        let (work, file) = self
            .work()
            .zip(self.file(label))
            .ok_or(QuickError::Failed)?;
        let dir = &work.0;
        self.primary(dir).ok_or(QuickError::Failed)?;
        let policy = ["--policy-pcr", "-l", PCR, "-L", "policy.dat"];
        self.tools
            .run("tpm2_createpolicy", &policy, dir, b"")
            .ok_or(QuickError::Failed)?;
        // The secret goes in on standard input (`-i -`), never into a file.
        self.tools
            .run(
                "tpm2_create",
                &[
                    "-C",
                    "primary.ctx",
                    "-i",
                    "-",
                    "-u",
                    "seal.pub",
                    "-r",
                    "seal.priv",
                    "-L",
                    "policy.dat",
                    "-a",
                    "fixedtpm|fixedparent|noda",
                ],
                dir,
                key,
            )
            .ok_or(QuickError::Failed)?;
        let public = std::fs::read(dir.join("seal.pub")).map_err(|_| QuickError::Failed)?;
        let private = std::fs::read(dir.join("seal.priv")).map_err(|_| QuickError::Failed)?;
        if public.len() > 2048 || private.len() > 2048 {
            return Err(QuickError::Failed);
        }
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&(public.len() as u16).to_be_bytes());
        bytes.extend_from_slice(&public);
        bytes.extend_from_slice(&private);
        let mut tmp = file.as_os_str().to_owned();
        tmp.push(".new");
        let tmp = PathBuf::from(tmp);
        let _ = std::fs::remove_file(&tmp);
        crate::config::write_new(&tmp, &bytes).map_err(|_| QuickError::Failed)?;
        std::fs::rename(&tmp, &file).map_err(|_| {
            let _ = std::fs::remove_file(&tmp);
            QuickError::Failed
        })
    }

    fn get(&self, label: &str) -> Result<Option<Zeroizing<[u8; 32]>>, QuickError> {
        self.available().map_err(QuickError::Unavailable)?;
        let file = self.file(label).ok_or(QuickError::Failed)?;
        let bytes = match std::fs::read(&file) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(QuickError::Failed),
        };
        let split = bytes
            .get(..2)
            .map(|b| usize::from(u16::from_be_bytes([b[0], b[1]])))
            .filter(|n| 2 + n <= bytes.len())
            .ok_or(QuickError::Failed)?;
        let work = self.work().ok_or(QuickError::Failed)?;
        let dir = &work.0;
        std::fs::write(dir.join("seal.pub"), &bytes[2..2 + split])
            .map_err(|_| QuickError::Failed)?;
        std::fs::write(dir.join("seal.priv"), &bytes[2 + split..])
            .map_err(|_| QuickError::Failed)?;
        self.primary(dir).ok_or(QuickError::Failed)?;
        self.tools
            .run(
                "tpm2_load",
                &[
                    "-C",
                    "primary.ctx",
                    "-u",
                    "seal.pub",
                    "-r",
                    "seal.priv",
                    "-c",
                    "seal.ctx",
                ],
                dir,
                b"",
            )
            .ok_or(QuickError::Failed)?;
        let out = self
            .tools
            .run(
                "tpm2_unseal",
                &["-c", "seal.ctx", "-p", &format!("pcr:{PCR}")],
                dir,
                b"",
            )
            .ok_or(QuickError::Failed)?;
        let key: [u8; 32] = out.as_slice().try_into().map_err(|_| QuickError::Failed)?;
        Ok(Some(Zeroizing::new(key)))
    }

    fn delete(&self, label: &str) {
        if let Some(file) = self.file(label) {
            let _ = std::fs::remove_file(file);
        }
    }
}

#[cfg(test)]
pub mod fake {
    use std::sync::Mutex;

    use super::*;

    pub type Call = (String, Vec<String>, Vec<u8>);

    /// A TPM in memory: `create` keeps the secret it got in the "object" files, `unseal` gives
    /// it back only while `pcr_ok`. Records the calls.
    pub struct FakeTpm {
        pub ok: bool,
        pub pcr_ok: Mutex<bool>,
        pub calls: Mutex<Vec<Call>>,
    }

    impl FakeTpm {
        pub fn new() -> FakeTpm {
            FakeTpm {
                ok: true,
                pcr_ok: Mutex::new(true),
                calls: Mutex::default(),
            }
        }
    }

    impl TpmTools for std::sync::Arc<FakeTpm> {
        fn usable(&self) -> bool {
            self.ok
        }

        fn run(
            &self,
            name: &str,
            args: &[&str],
            dir: &Path,
            input: &[u8],
        ) -> Option<Zeroizing<Vec<u8>>> {
            self.calls.lock().unwrap().push((
                name.to_owned(),
                args.iter().map(|a| (*a).to_owned()).collect(),
                input.to_vec(),
            ));
            match name {
                "tpm2_create" => {
                    // The "TPM" scrambles the secret (xor) so the files never hold it.
                    let sealed: Vec<u8> = input.iter().map(|b| b ^ 0x5a).collect();
                    std::fs::write(dir.join("seal.pub"), b"public part").ok()?;
                    std::fs::write(dir.join("seal.priv"), sealed).ok()?;
                    Some(Zeroizing::new(Vec::new()))
                }
                "tpm2_unseal" => {
                    if !*self.pcr_ok.lock().unwrap() {
                        return None;
                    }
                    let sealed = std::fs::read(dir.join("seal.priv")).ok()?;
                    Some(Zeroizing::new(sealed.iter().map(|b| b ^ 0x5a).collect()))
                }
                _ => Some(Zeroizing::new(Vec::new())),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::fake::FakeTpm;
    use super::*;

    fn holder(tpm: &Arc<FakeTpm>, dir: &Path) -> TpmHolder {
        TpmHolder::new(Box::new(tpm.clone()), dir)
    }

    #[test]
    fn the_key_goes_in_on_standard_input_and_comes_back_while_the_platform_state_holds() {
        let dir = crate::test_dir::TempDir::new();
        let tpm = Arc::new(FakeTpm::new());
        let holder = holder(&tpm, dir.path());
        holder.put("abc", &[9; 32]).unwrap();
        let calls = tpm.calls.lock().unwrap().clone();
        let create = calls.iter().find(|c| c.0 == "tpm2_create").unwrap();
        assert_eq!(create.2, vec![9; 32]);
        assert!(create.1.contains(&"-".to_owned()));
        // The object opens by its policy alone: `userwithauth` would let an empty password
        // replace the PCR policy, and `sensitivedataorigin` is not for data we bring.
        let attributes = create.1.iter().find(|a| a.contains("fixedtpm")).unwrap();
        assert_eq!(attributes, "fixedtpm|fixedparent|noda");
        // The policy names PCR 7; no argument carries the key.
        assert!(calls
            .iter()
            .any(|c| c.0 == "tpm2_createpolicy" && c.1.contains(&"sha256:7".to_owned())));
        assert!(calls.iter().all(|c| c.0 == "tpm2_create" || c.2.is_empty()));
        // What is kept holds no clear key, and no work folder is left.
        let file = std::fs::read(dir.path().join("quick-abc.tpm")).unwrap();
        assert!(!file.windows(32).any(|w| w == [9; 32]));
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, ["quick-abc.tpm"]);
        assert_eq!(&holder.get("abc").unwrap().unwrap()[..], &[9; 32]);
        assert!(tpm
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|c| c.0 == "tpm2_unseal" && c.1.contains(&"pcr:sha256:7".to_owned())));
        // The platform state changed: the TPM refuses.
        *tpm.pcr_ok.lock().unwrap() = false;
        assert_eq!(holder.get("abc").err(), Some(QuickError::Failed));
        holder.delete("abc");
        assert!(holder.get("abc").unwrap().is_none());
    }

    #[test]
    fn without_a_usable_tpm_nothing_is_done() {
        let dir = crate::test_dir::TempDir::new();
        let tpm = Arc::new(FakeTpm {
            ok: false,
            ..FakeTpm::new()
        });
        let holder = holder(&tpm, dir.path());
        assert_eq!(holder.available(), Err(Unavailable::Tpm));
        assert_eq!(
            holder.put("abc", &[1; 32]).err(),
            Some(QuickError::Unavailable(Unavailable::Tpm))
        );
        assert!(tpm.calls.lock().unwrap().is_empty());
    }
}
