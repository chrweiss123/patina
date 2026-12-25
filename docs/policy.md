# System policy (administrators)

An administrator can limit Patina for every user of a machine with
`/etc/patina/policy.toml`: switch plugins off or allow only plugins signed
with certain keys, never grant some plugin rights (for example network or
screen reading), limit the servers plugins may reach, forbid running rule
commands without asking, forbid rules from plugins, and let Patina only
announce updates (or not check at all). The policy wins over the user's
settings; what it holds is greyed out with "Set by the system policy", and
Settings → Policy shows what applies.

- Start from the commented example: `packaging/policy.example.toml`
  (installed as `/usr/share/doc/patina/policy.example.toml`). As it stands it
  changes nothing.
- The file must be owned by root and writable only by root (`chmod 644`), and
  so must `/etc` and `/etc/patina`; no symbolic links (on NixOS set
  `mode = "0644"` for the `environment.etc` entry, which copies the file).
  Otherwise Patina ignores it and says so.
- If the file cannot be read or a line is not understood, Patina uses its
  strictest settings until it is fixed.
- Run `patina --check-policy` after every change: it prints what applies and
  every problem (exit code 1 if there is one). `patina --check-policy draft.toml`
  checks a draft before it goes to `/etc`.
- Patina reads the policy when it starts: changes apply from the next start.
- It limits Patina, not the user (see [SECURITY.md](../SECURITY.md#system-policy)).
