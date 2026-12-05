# Captured app streams

What four programs wrote to their terminal, recorded on macOS with BSD
`script` at 80 x 24. The `Apps` cases in `../corpus.rs` feed each one to
the screen at that size, and `crates/flummux/tests/paint_round_trip.rs` paints them through the client in round trips.

| File | Program | What it does |
|---|---|---|
| `shell.bin` | `/bin/sh -i` (bash 3.2) | a prompt, `ls -G` in a directory with files, directories, an executable and a link, `echo` of a 132-character line that wraps, `exit` |
| `vim.bin` | vim 9.1 | opens a 70-line file with a CJK line on line 31, two Ctrl-D, `G`, `gg`, `:q` |
| `less.bin` | less | pages the same file forward twice, back once, `q` |
| `htop.bin` | htop 3.5 | the first screen and one refresh, `q` |

None of them sends `CSI ? 2026 h` or `l` (`grep -c $'\e\[?2026' *.bin` counts 0
in each), so nothing was stripped. `script -q` writes no header line, so none
was removed either.

## How they were recorded

Every capture ran in an empty environment, with a scratch home directory and
a sized terminal:

```sh
mkdir -p /tmp/flummux-capture
printf "PS1='\$ '\n" > /tmp/flummux-capture/rc
keys | env -i HOME=/tmp/flummux-capture TERM=xterm-256color PS1='$ ' \
  ENV=/tmp/flummux-capture/rc LANG=en_US.UTF-8 PATH=/opt/homebrew/bin:/usr/bin:/bin \
  script -q out.bin /bin/sh -c 'stty cols 80 rows 24; exec COMMAND'
```

`keys` writes the keystrokes with pauses so the program draws between them,
and `script` passes them on. macOS's `/bin/sh` ignores `PS1` from the
environment, so the prompt comes from the `ENV` file.

| File | Run in | `COMMAND` | `keys` |
|---|---|---|---|
| `shell.bin` | a directory holding `build.sh` (executable), `docs/`, `src/`, `notes.txt`, `README.md` and `link -> notes.txt` | `/bin/sh -i` | `sleep 1; printf 'ls -G\r'; sleep 0.5; printf 'echo the quick brown fox jumps over the lazy dog ...\r'` (the phrase three times); `sleep 0.5; printf 'exit\r'; sleep 0.5` |
| `vim.bin` | the directory of `sample.txt`, below | `vim -i NONE sample.txt` | `sleep 1.5; printf '\004'; sleep 0.3; printf '\004'; sleep 0.3; printf G; sleep 0.3; printf gg; sleep 0.3; printf ':q\r'; sleep 0.5` |
| `less.bin` | the same | `env LESSHISTFILE=- less sample.txt` | `sleep 1; printf ' '; sleep 0.3; printf ' '; sleep 0.3; printf b; sleep 0.3; printf q; sleep 0.5` |
| `htop.bin` | an empty directory | `htop -p $$` | `sleep 2; printf q; sleep 0.5` |

`sample.txt` is:

```sh
for i in $(seq 1 30); do echo "line $i: plain text for scrolling"; done
echo "日本語のテキスト 中文字体 한국어"
for i in $(seq 32 70); do
  echo "line $i: more text, some longer than the others to fill the row up to the end and wrap past it"
done
```

htop shows only itself (`-p $$`, since `exec` gives it the shell's pid), and
`/tmp/flummux-capture/.config/htop/htoprc` holds one line,
`fields=0 17 18 38 39 2 46 47 49 1`, which leaves out the user column. So no
user name or other process appears.

After recording, each file was checked with `grep -a` for the user name,
the host name and home or temporary paths; none appears.
