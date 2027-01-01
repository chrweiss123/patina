# Serial consoles

Patina opens a serial device itself (a USB serial adapter, an on-board port, a Bluetooth
`rfcomm` link) and shows it in a pane, like a host. No `screen` or `minicom` is needed.

## Setting up a console

**Settings → Connections → Hosts & Broadcast → Serial consoles**: one console per line, a name, the device,
then optionally the speed, the framing and the flow control:

```text
usb0 /dev/ttyUSB0
cisco /dev/serial/by-id/usb-FTDI_FT232R_USB_UART_A50285BI-if00-port0 9600 8N1 none
lab-board /dev/ttyACM0 115200 8N1 rtscts
```

- **Name**: letters, digits, `.`, `-`, `_` (it stands where a host name does).
- **Device**: `/dev/tty…` (`ttyUSB0`, `ttyACM0`, `ttyS0`, …), `/dev/rfcomm…` or a link in
  `/dev/serial/`. The links in `/dev/serial/by-id/` keep their name when the adapter is
  plugged into another port: prefer them. The page lists the adapters plugged in right now.
- **Speed**: 300 to 4000000 baud (the speeds Linux has a setting for); 115200 by default.
- **Framing**: data bits 5 to 8, parity `N`, `E` or `O`, stop bits 1 or 2; `8N1` by default.
- **Flow control**: `none` (default), `rtscts` (hardware) or `xonxoff` (software).

The consoles are kept in `serial.toml` beside the config file (mode 600, see [Files and
formats](formats.md)).

## Connecting

Pick the console in the host picker (Ctrl+Shift+H, source "Serial") or the
[host cockpit](host-cockpit.md). A host of your host lists can use a console too: give it the
type `serial` in **Connection types** (see [Connection types](connection-types.md)).

Patina opens the device exclusively: while the pane is open, no other program (and no second
pane) can open it. The pane takes your keys as they are and shows what the device sends.
Patina does not answer the terminal queries a device may send (the far end could be a boot
loader or a switch, where an answer would arrive as typed text). The size of a serial line is
not known to the device: set it there if a program needs it (`stty rows 40 cols 120`).

## Unplugged

When the device goes away (the adapter is unplugged, an I/O error), the pane says
"Serial device … disconnected" and the connection ends; **Reconnect** (R) opens it again once
it is back. A pane for a console that cannot be opened stays disconnected and a notice says
why.

The same happens when the device takes no output for 30 seconds (the far end holds the flow
control, XOFF or RTS/CTS): typing never hangs the console, and closing the pane always frees
the device.

## Permission denied

Serial devices belong to a group: `uucp` on Arch Linux, `dialout` on Debian and Ubuntu.
Patina names the group of the device and the command to join it, for example:

```sh
sudo usermod -aG uucp $USER
```

Log out and in again afterwards. Patina never runs this command itself.

## Limits

- Not kept by [persistent sessions](persistent-sessions.md): a serial console ends with its
  window and comes back disconnected.
- No break signal, no modem line control, no file transfer (XMODEM and the like).
- Speeds without a Linux constant (such as 250000) are not offered.

## Security notes

- A profile only ever opens a device in `/dev/tty*`, `/dev/rfcomm*` or `/dev/serial/`, never
  other files or the terminals of others.
- The device is opened without becoming Patina's controlling terminal, closed when the pane
  closes, and never handed to programs Patina starts.
- A serial line is not encrypted; whoever has access to the cable or the adapter can read it.
