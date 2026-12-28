// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests only: a small SFTP version 3 server on a local folder, in a thread of the test,
//! talking over a socket pair. The file browser's tests reach it instead of `ssh -s … sftp`:
//! no ssh, no network. `/` of the server is the folder given.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Component, Path, PathBuf};

use super::{encode, read_packet, Attrs, Client, Fields, Name, Response, MAX_NAME, MAX_PACKET};

/// The two ends of a connection as the file browser holds them.
pub type Ends = (Box<dyn Read + Send>, Box<dyn Write + Send>);

/// Starts a server on `root` that offers `posix-rename@openssh.com`, as OpenSSH's does; the
/// ends for a client.
pub fn start(root: &Path) -> Ends {
    start_with(root, true)
}

/// [`start`]; `posix_rename`: whether the server offers that extension.
pub fn start_with(root: &Path, posix_rename: bool) -> Ends {
    let (ours, theirs) = UnixStream::pair().expect("socket pair");
    let root = root.to_path_buf();
    std::thread::spawn(move || serve(&root, theirs, posix_rename));
    let writer = ours.try_clone().expect("clone");
    (Box::new(ours), Box::new(writer))
}

/// A client connected to a server on `root`.
pub fn client(root: &Path) -> Client<Box<dyn Read + Send>, Box<dyn Write + Send>> {
    let (reader, writer) = start(root);
    Client::start(reader, writer).expect("hello")
}

enum Open {
    Dir(Option<Vec<Name>>),
    File(fs::File),
}

fn attrs(meta: &fs::Metadata) -> Attrs {
    Attrs {
        size: Some(meta.len()),
        permissions: Some(meta.mode()),
        ..Attrs::default()
    }
}

fn status(id: u32, code: u32) -> Response {
    Response::Status {
        id,
        code,
        message: Vec::new(),
    }
}

fn error_status(id: u32, err: &std::io::Error) -> Response {
    let code = match err.kind() {
        std::io::ErrorKind::NotFound => super::NO_SUCH_FILE,
        std::io::ErrorKind::PermissionDenied => super::PERMISSION_DENIED,
        _ => 4,
    };
    Response::Status {
        id,
        code,
        message: err.to_string().into_bytes(),
    }
}

/// The local path of the server path `path` (no `..`).
fn local(root: &Path, path: &[u8]) -> Option<PathBuf> {
    let path = Path::new(std::str::from_utf8(path).ok()?);
    let mut out = root.to_path_buf();
    for component in path.components() {
        match component {
            Component::RootDir | Component::CurDir => {}
            Component::Normal(part) => out.push(part),
            _ => return None,
        }
    }
    Some(out)
}

fn serve(root: &Path, mut stream: UnixStream, posix_rename: bool) {
    let mut handles: HashMap<Vec<u8>, Open> = HashMap::new();
    let mut next = 0u32;
    while let Ok(packet) = read_packet(&mut stream) {
        let mut fields = Fields::new(&packet);
        let Ok(kind) = fields.u8() else { return };
        let Ok(id) = fields.u32() else { return };
        let reply = if kind == super::INIT {
            let mut reply = encode(&Response::Version(3));
            if posix_rename {
                super::put_string(&mut reply, super::POSIX_RENAME);
                super::put_string(&mut reply, b"1");
            }
            reply
        } else {
            let response = answer(root, kind, id, &mut fields, &mut handles, &mut next)
                .unwrap_or_else(|| status(id, 5));
            encode(&response)
        };
        let mut framed = (reply.len() as u32).to_be_bytes().to_vec();
        framed.extend_from_slice(&reply);
        if stream.write_all(&framed).is_err() {
            return;
        }
    }
}

fn answer(
    root: &Path,
    kind: u8,
    id: u32,
    fields: &mut Fields,
    handles: &mut HashMap<Vec<u8>, Open>,
    next: &mut u32,
) -> Option<Response> {
    let mut new_handle = |open: Open, handles: &mut HashMap<Vec<u8>, Open>| {
        *next += 1;
        let handle = next.to_string().into_bytes();
        handles.insert(handle.clone(), open);
        Response::Handle { id, handle }
    };
    Some(match kind {
        super::REALPATH => {
            let path = std::str::from_utf8(fields.string(MAX_NAME).ok()?).ok()?;
            let shown = if path == "." || path.is_empty() {
                "/".to_owned()
            } else {
                path.to_owned()
            };
            Response::Name {
                id,
                names: vec![Name {
                    filename: shown.into_bytes(),
                    longname: Vec::new(),
                    attrs: Attrs::default(),
                }],
            }
        }
        super::STAT | super::LSTAT => {
            let path = local(root, fields.string(MAX_NAME).ok()?)?;
            let meta = if kind == super::STAT {
                fs::metadata(&path)
            } else {
                fs::symlink_metadata(&path)
            };
            match meta {
                Ok(meta) => Response::Attrs {
                    id,
                    attrs: attrs(&meta),
                },
                Err(err) => error_status(id, &err),
            }
        }
        super::OPENDIR => {
            let path = local(root, fields.string(MAX_NAME).ok()?)?;
            match fs::read_dir(&path) {
                Ok(entries) => {
                    let mut names = Vec::new();
                    for entry in entries.flatten() {
                        let Ok(meta) = entry.path().symlink_metadata() else {
                            continue;
                        };
                        names.push(Name {
                            filename: entry.file_name().into_encoded_bytes(),
                            longname: Vec::new(),
                            attrs: attrs(&meta),
                        });
                    }
                    new_handle(Open::Dir(Some(names)), handles)
                }
                Err(err) => error_status(id, &err),
            }
        }
        super::READDIR => match handles.get_mut(fields.string(256).ok()?)? {
            Open::Dir(names) => match names.take() {
                Some(names) => Response::Name { id, names },
                None => status(id, super::EOF),
            },
            Open::File(_) => status(id, 4),
        },
        super::CLOSE => {
            handles.remove(fields.string(256).ok()?)?;
            status(id, super::OK)
        }
        super::OPEN => {
            let path = local(root, fields.string(MAX_NAME).ok()?)?;
            let flags = fields.u32().ok()?;
            let attrs = fields.attrs().ok()?;
            let mut options = fs::OpenOptions::new();
            options
                .read(flags & super::OPEN_READ != 0)
                .write(flags & super::OPEN_WRITE != 0)
                .truncate(flags & super::OPEN_TRUNC != 0)
                .mode(attrs.permissions.unwrap_or(0o644));
            if flags & super::OPEN_EXCL != 0 {
                options.create_new(true);
            } else if flags & super::OPEN_CREAT != 0 {
                options.create(true);
            }
            match options.open(&path) {
                Ok(file) => new_handle(Open::File(file), handles),
                Err(err) => error_status(id, &err),
            }
        }
        super::READ => {
            let handle = fields.string(256).ok()?.to_vec();
            let offset = fields.u64().ok()?;
            let length = (fields.u32().ok()? as usize).min(MAX_PACKET - 64);
            let Some(Open::File(file)) = handles.get_mut(&handle) else {
                return Some(status(id, 4));
            };
            let mut data = vec![0u8; length];
            file.seek(SeekFrom::Start(offset)).ok()?;
            let count = file.read(&mut data).ok()?;
            if count == 0 {
                status(id, super::EOF)
            } else {
                data.truncate(count);
                Response::Data { id, data }
            }
        }
        super::WRITE => {
            let handle = fields.string(256).ok()?.to_vec();
            let offset = fields.u64().ok()?;
            let data = fields.string(MAX_PACKET).ok()?;
            let Some(Open::File(file)) = handles.get_mut(&handle) else {
                return Some(status(id, 4));
            };
            file.seek(SeekFrom::Start(offset)).ok()?;
            match file.write_all(data) {
                Ok(()) => status(id, super::OK),
                Err(err) => error_status(id, &err),
            }
        }
        super::RENAME => {
            let from = local(root, fields.string(MAX_NAME).ok()?)?;
            let to = local(root, fields.string(MAX_NAME).ok()?)?;
            // Version 3: never over an existing name.
            if to.symlink_metadata().is_ok() {
                return Some(status(id, 4));
            }
            match fs::rename(&from, &to) {
                Ok(()) => status(id, super::OK),
                Err(err) => error_status(id, &err),
            }
        }
        super::SETSTAT => {
            let path = local(root, fields.string(MAX_NAME).ok()?)?;
            let attrs = fields.attrs().ok()?;
            let done = match attrs.permissions {
                Some(mode) => fs::set_permissions(&path, fs::Permissions::from_mode(mode)),
                None => Ok(()),
            };
            match done {
                Ok(()) => status(id, super::OK),
                Err(err) => error_status(id, &err),
            }
        }
        super::EXTENDED => {
            if fields.string(MAX_NAME).ok()? != super::POSIX_RENAME {
                return Some(status(id, 8));
            }
            let from = local(root, fields.string(MAX_NAME).ok()?)?;
            let to = local(root, fields.string(MAX_NAME).ok()?)?;
            match fs::rename(&from, &to) {
                Ok(()) => status(id, super::OK),
                Err(err) => error_status(id, &err),
            }
        }
        super::REMOVE | super::RMDIR => {
            let path = local(root, fields.string(MAX_NAME).ok()?)?;
            let done = if kind == super::REMOVE {
                fs::remove_file(&path)
            } else {
                fs::remove_dir(&path)
            };
            match done {
                Ok(()) => status(id, super::OK),
                Err(err) => error_status(id, &err),
            }
        }
        _ => status(id, 8),
    })
}
