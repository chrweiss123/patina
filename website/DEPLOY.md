# Deployment

`.github/workflows/website.yml` builds on a push to `main` that changes `website/`, `README.md`,
`CHANGELOG.md` or `ROADMAP.md`, and copies `website/dist/` to the server. It can also be started
by hand. Without the secrets it only builds and checks.

## 1. Key (on your computer)

```sh
ssh-keygen -t ed25519 -N '' -C patina-website-deploy -f patina-website
```

The private key goes into GitHub, the `.pub` line to the server. Delete both files afterwards.

## 2. Server

SSH listens on port 2022. It needs OpenSSH 9.9 or newer: the workflow offers only the
post-quantum key exchange `mlkem768x25519-sha256`.

A user that can do nothing but write into the web directory. `rrsync` comes with rsync
(Debian, Ubuntu: `/usr/bin/rrsync`).

```sh
sudo useradd --system --create-home --shell /bin/sh patina-deploy
sudo install -d -o patina-deploy -g patina-deploy -m 755 /var/www/html/patina-cli.eu
# may pass through /var/www/html, not list or change it
sudo setfacl -m u:patina-deploy:--x /var/www/html
sudo install -d -o root -g root -m 755 /home/patina-deploy/.ssh
# root owns the file, so the deploy user cannot change its own restrictions
printf 'restrict,command="/usr/bin/rrsync -wo /var/www/html/patina-cli.eu" %s\n' "$(cat patina-website.pub)" |
  sudo tee /home/patina-deploy/.ssh/authorized_keys >/dev/null
```

With a umask of 027 new files would be 0640 and the web server, reading as "other", could not
see them. The workflow therefore sets 0755 and 0644 itself (`rsync -p --chmod`); give directories and
files you create by hand the same modes.

`-wo` allows writing only, `restrict` forbids shells, terminals and forwarding. Turn password
login off for this user (`Match User patina-deploy`, `PasswordAuthentication no`).

## 3. GitHub

Settings → Environments → new environment `website`, deployment branches: `main` only. Add these
environment secrets:

| Secret | Value |
|---|---|
| `WEBSITE_SSH_KEY` | the private key, whole file |
| `WEBSITE_SSH_HOST` | host name of the server |
| `WEBSITE_SSH_PORT` | `2022` |
| `WEBSITE_KNOWN_HOSTS` | the server's host key, one line |

Make the host key line on the server itself, so nothing is trusted on first contact:

```sh
printf '[%s]:%s %s\n' example.org 2022 "$(cut -d' ' -f1,2 /etc/ssh/ssh_host_ed25519_key.pub)"
```

## 4. Web server or reverse proxy

Serve `/var/www/html/patina-cli.eu` as static files with `index.html` as directory index, HTTPS only,
and send these headers:

| Header | Value |
|---|---|
| `Content-Security-Policy` | `default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; font-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'` |
| `Strict-Transport-Security` | `max-age=63072000; includeSubDomains` (only if every subdomain speaks HTTPS) |
| `X-Content-Type-Options` | `nosniff` |
| `Referrer-Policy` | `no-referrer` |
| `Permissions-Policy` | `camera=(), microphone=(), geolocation=(), payment=(), usb=()` |
| `Cross-Origin-Opener-Policy` | `same-origin` |
| `Cache-Control` for `/_astro/*` | `public, max-age=31536000, immutable` |
| `Cache-Control` for the rest | `no-cache` |

Unknown addresses should answer with status 404 and the content of `/404.html`
(nginx: `error_page 404 /404.html;`).

Caddy (the snippet is needed because `header` does not apply to error answers):

```
(secure) {
    header {
        Content-Security-Policy "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; font-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
        Strict-Transport-Security "max-age=63072000; includeSubDomains"
        X-Content-Type-Options nosniff
        Referrer-Policy no-referrer
        Permissions-Policy "camera=(), microphone=(), geolocation=(), payment=(), usb=()"
        Cross-Origin-Opener-Policy same-origin
        Cache-Control no-cache
    }
}

patina-cli.eu {
    root * /var/www/html/patina-cli.eu
    import secure
    header /_astro/* Cache-Control "public, max-age=31536000, immutable"
    file_server
    handle_errors 404 {
        import secure
        rewrite * /404.html
        file_server
    }
}
```

The privacy page (`/datenschutz/`) says server logs are deleted after at most 7 days: set the log
rotation of the web server and the proxy to match, or change the text.

## Before going live

Replace `[NAME]`, `[ANSCHRIFT]` and `[E-MAIL]` in `src/pages/impressum.astro` and
`src/pages/datenschutz.astro`.
