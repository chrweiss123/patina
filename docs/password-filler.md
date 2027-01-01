# Password filler

When the focused pane waits at a password prompt (`sudo`, `su`, `doas`, ssh's login, the
passphrase of an ssh key), Patina looks in the system keyring for a matching entry and offers
it in a bar below the terminal:

> Saved password for root@db01 available (Ctrl+Shift+Alt+K inserts it) — **Insert** ·
> **Insert and send** · Close

Nothing is ever typed by itself. **Insert** (or **Ctrl+Shift+Alt+K**) types the password
without Enter, so you send it yourself; **Insert and send** adds Enter. With several matching
entries the bar lists their labels (never the passwords); click one to choose it. **Close**
hides the offer for this prompt.

The keyring is the Secret Service of your desktop: GNOME Keyring, KWallet, or KeePassXC with
its Secret Service integration switched on. Patina keeps no passwords of its own anywhere.

## When an offer appears

- Only in the focused pane, and only while its program waits at a prompt such as
  `Password:`, `[sudo] password for chris:`, `chris@db01's password:`,
  `(chris@db01) Password:`, `doas (chris@web01) password:` or
  `Enter passphrase for key '/home/chris/.ssh/id_ed25519':`.
- On this computer, only when the program really reads without echo (the terminal's modes say
  so). A line that merely looks like a prompt gets no offer.
- On the far side of ssh the terminal's modes say nothing, so the prompt's text decides. Then
  only passwords of the host the pane is connected to are offered (the host Patina opened, or
  the one on the ssh command line in the foreground): the remote side could claim any name. A
  prompt there that names another host gets no offer, and neither does a key passphrase.
- telnet counts as the far side as well (a pane opened as a telnet connection, or a program
  named like telnet in the foreground, such as `inetutils-telnet`): its server can switch the
  local echo off, so its prompt looks like one of this computer.
- Not in full-screen programs and not in tmux panes.
- Ctrl+Shift+Alt+K at a prompt without an offer looks again and says when nothing was found.
  Away from a password prompt the key goes to the program.

## Which entries match

Patina searches by attributes, never by reading everything:

| Entries of | Attributes searched |
|------------|---------------------|
| Patina's own scheme | `patina-host` = host, `patina-user` = user (or only `patina-host`); `patina-key` = path of an ssh key |
| GNOME network passwords | `server` = host, `user` = user |
| KeePassXC | `UserName` = user, and `Title` or the host in `URL` = host; without a user: `Title` = host |
| gnome-keyring's ssh keys | `unique` = `ssh-store:<path of the key>` |

The host is the one the prompt names, else the pane's ssh connection, else this computer (its
host name). The user is the one the prompt names (sudo names you, ssh the login); `su`'s
`Password:` names nobody, so every entry of the host is offered. Host names must match exactly
(`db01` is not `db01.example.com`). At most five entries are listed.

To save a password in Patina's scheme, use `secret-tool` (package `libsecret`):

```sh
secret-tool store --label='root@db01' patina-host db01 patina-user root
```

It asks for the password. Saving from within Patina is not offered yet.

While Patina's own [vault](secrets.md#the-password-filler) is unlocked, its entries whose
"where used" names the host (and user) come first in the list, labelled "Vault: name".
Then come entries of KeePass files and Bitwarden unlocked on the Entries & sources page whose URL names
the host (and whose user is the prompt's), labelled with their source ("work: web01").

The offer follows the lock. When the vault locks (by hand, after the idle time, with the screen
lock) or a manager is locked, its entries and their names leave the bar with the next message,
though the prompt stays, and an insert of such an entry types nothing. When the vault or the
manager is unlocked while the prompt waits, the entries appear without new output.

## A locked keyring

Searching never asks to unlock anything. When matching entries may be in a locked keyring, the
bar says so and offers **Unlock** (the keyring asks for its password), then looks again.
KeePassXC may ask whether Patina may read the entry; the bar waits for that. If the prompt is
gone by the time the keyring answers, or another pane has the focus, nothing is typed.

## Presentation mode

The bar names neither host nor user, and lists the entries as "Entry 1", "Entry 2". Passwords
are never shown in any mode.

## Security notes

- A password is read from the keyring only after a click or the shortcut, and only for the
  prompt it was offered for (same pane, same prompt line, still focused).
- It is written straight to the pane's terminal and nowhere else: not to the other panes of a
  broadcast, not into the broadcast or input-editor history, the comparison, the evidence log,
  case files, recordings, the clipboard, the session file or any log. The prompt does not echo
  it, so it never reaches the screen or the scrollback either.
- An entry with a control character (a line break, Ctrl+C …) or longer than 1024 bytes is
  refused: a keyring entry can never send a second line.
- Patina overwrites its copy of the password once it is written. The D-Bus library decrypts it
  into buffers of its own that are freed without being overwritten.
- Labels come from your keyring and are shown as plain text, shortened.

## Switching it off

The password filler is a module (Settings → Plugins & modules → Modules, "Password filler") and needs the module
"Secrets": switching Secrets off switches the filler off first, and the filler cannot be switched on
while Secrets is off. Switched off, no prompt is looked at, no offer is shown, the shortcut reaches
the program as usual and a secret that was on its way is not typed. See [Modules](modules.md).
