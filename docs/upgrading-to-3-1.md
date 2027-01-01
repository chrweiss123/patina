# Upgrading from 3.0 to 3.1

Patina 3.1 reads everything 3.0 wrote: settings, lists, layouts, bars, host lists, installed
plugins with their rights and stored data, and the secrets vault. Nothing is renamed (the
folders stay where they are; only the upgrade from 2.x moved them, see
[Upgrading to 3.0](upgrading-to-3.md)) and nothing is deleted. `patina --check-config` shows
what a start would complain about and writes nothing.

## Settings and files

- Your files are read as they are. A value that 3.1 allows is kept exactly; 3.1 writes a file
  again only when you change something, and then only that file, with the same values. New keys
  appear in `settings.toml` only when you set them.
- **The idle lock of the vault** is the one value that got narrower: 3.0 allowed 1 to 720
  minutes, 3.1 allows 1 to 240 (`secrets.lock_after_minutes`). A larger value from 3.0 is
  refused with a notice at the start, 15 minutes count, and the file is copied to
  `settings.toml.bak` before the next save, so the old number is not lost. If you never set the
  value, it is now 15 minutes (it was 10).
- A key 3.1 does not know is kept. A number or choice it does not allow, or comments of your own,
  are noticed at the start and copied to `settings.toml.bak` before Patina rewrites the file
  (one backup per run; see [Configuration](configuration.md)).

## Plugins

Plugins of API 7.0 run on 3.1 (API 7.1) unchanged, with the same rights, the same on/off switch
and the same stored values. Nothing has to be installed again.

## The secrets vault

The vault of 3.0 (`secrets/vault`, format 1) is not changed. At the first start with it, the
Secrets page says "migration pending" and asks whether to take it over; until you say yes the
secrets features wait. Taking over:

1. asks for the old password (and the security key, if the old vault has one);
2. copies the old file to `secrets/vault.vor-3.1` (mode 600) before it reads anything, and never
   overwrites a copy that differs (a copy of other bytes gets `.vor-3.1.1`, and so on);
3. makes the new vault `secrets/vault2` (format 2, [see the secrets page](secrets.md)) with the
   same password and every entry with its value, user, note, level, places of use and times,
   reads it back from the disk and compares it entry by entry;
4. shows a new recovery code once.

A wrong password changes nothing but the copy. A failed takeover removes the new file and leaves
the old vault as it was. After a takeover, or when the new vault exists, nothing is offered again,
and a second takeover is refused. The old file and its copy are kept on purpose; delete them
yourself once the new vault works. If the encrypted part of the old file is damaged, the
takeover says so (wrong password or damaged file) and changes nothing. If its header is damaged
or the file is cut off, the Secrets page does not say "no vault": it says "Vault found, but it
cannot be read" with the path of the file, and a toast says so once per start. Patina does not
change the file. The page offers to make a new vault next to it (`secrets/vault2`); the old file
stays where it is. The same notice appears for a vault of 3.1 (`secrets/vault2`) that is damaged,
cut off, empty, not a normal file or not readable for you; there no new vault is offered (it
would have to replace the file), only "Restore a backup …", which keeps the damaged file under
a new name (`vault2.vor-restore-…`).

Creating, taking over and restoring a vault never replace a file that is there: a file at the
place of the new vault (also one that appears while the key is derived) is left as it is, the
action stops with "A vault exists already.", and every copy Patina keeps (`.vor-3.1`,
`.vor-restore-…`, `.prev`, backups) takes the first free name.

## Going back

Install 3.0 again. It reads the settings 3.1 wrote and opens `secrets/vault` and
`secrets/vault.vor-3.1` with the old password. Secrets you added to the new vault stay in
`secrets/vault2`, which 3.0 does not read.
