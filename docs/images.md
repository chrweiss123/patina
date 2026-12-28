# Images

Programs can show pictures in a pane with the kitty graphics protocol or
Sixel, for example `chafa -f kitty photo.png`, `img2sixel photo.png`,
`timg -pk photo.png` or the previews of yazi. An image stands in the cells it
covers: it scrolls with the text, goes into the history, and disappears where
text overwrites it or the screen is cleared. Images are scaled with the font
size; a window resize can cut them.

**Settings, Terminal, Images** turns them off (`[terminal] images`). In panes
of a host and in panes running `ssh` or `tsh` in the foreground they are off
unless you turn on **Also in ssh panes** (`images_ssh`). tmux, screen, zellij,
byobu and sshpass in the foreground count as ssh too (another host may show
through them). Patina only sees the program in the foreground: a script that
runs ssh, mosh, docker or kubectl counts as local.

What is supported: kitty's direct transfer (`t=d`) of PNG, RGB and RGBA data,
also zlib-compressed and in chunks, with display (`a=T`, `a=p` with `c`/`r`
and `C=1`), query and delete. Files, temporary files and shared memory are
refused (`t=f`, `t=t`, `t=s`), so a program can never make Patina read a
file. Not supported: animation, Unicode placeholders, relative placements,
source rectangles, iTerm2 images. Sixel: colours (RGB and HLS), repeats,
raster size; unpainted pixels stay transparent, and the cursor ends up on the
image's last row at its first column.

Limits: images up to 4096 × 4096 pixels (16 MP, sides up to 10 000 px), 64 MiB
of data per transfer, 128 MiB of images per pane and 320 MiB in total (the
oldest images go first). Images are not kept in the session or in
evidence logs. While [presentation mode](presentation-mode.md) is on, every image shows
as a placeholder box.
