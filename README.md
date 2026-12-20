# Switch 2 Studio

Open a Nintendo Switch 2 game dump you own and decompile its code to C with Ghidra. A Rust (egui)
desktop app for Linux and Windows. On Linux you can also build it as a native program and play it. Made from [Switch Decomp Studio](https://github.com/RAZIELGOD777/Switch-Decomp-Studio).

**No games, keys or firmware are included.** You need your own `prod.keys`, dumped from your own Switch 2.

## Use

1. **Settings:** Ghidra is found by itself (`/opt/ghidra`). Keys: your own `prod.keys` (looked for in
   `~/.switch2/prod.keys` first; `title.keys` next to it is read too). Games folder: where your `.xci` / `.nsp` dumps
   are (`~/Games/Switch 2` unless you change it).
2. Your dumps are listed on the left with their own titles and icons. **Import game** adds one from elsewhere, or a
   `.nso` / `.nro` / `.elf`; you can also drop it on the window.
3. **Make it playable & Play** does every step that is missing: decrypts the game's code and data, translates the code
   to C, compiles it for this PC and starts it. Later it's just **Play**; the game is only rebuilt when its code or the
   recompiler changes. Options are on the Native tab.
4. **Decompile with Ghidra** exports per-function C, disassembly, strings and a CMake starter project into
   `~/Switch2Projects/<name>`. It takes the game's `main`; pick another module on the Modules tab.

Command line:

```
switch2-studio --native <game.xci|nsp|folder|nro> [--play] [--quick] [-- game options]
switch2-studio --extract <game.xci|nsp> [out]     # unpack the code only
switch2-studio --decompile <exefs folder> [n]     # decompile without the window
```

## Windows

Download `Switch-2-Studio-1.2.1-Windows.zip` from [Releases](../../releases), unzip it and run `Switch 2 Studio.exe`.
You also need [Ghidra](https://github.com/NationalSecurityAgency/ghidra/releases) and a [JDK 25 or newer](https://adoptium.net) (tick "Set JAVA_HOME" in its installer). Unpack Ghidra to `C:\` or your Downloads or Documents folder and the studio finds it.

- **Works on Windows:** opening dumps, decompiling with Ghidra, browsing and saving the C code.
- **Linux only for now:** building and playing a game natively. The studio tells you so when you press those buttons.

The Windows version was tested with Wine, not yet on a real Windows PC. Please report problems under Issues.

## Native builds

They use [SwitchRecomp by MZ Labs](https://discord.gg/gdRaXmBTY) (Switch2Recomp 0.4.1, GNU AGPL v3), a separate program
that is not included here. Unpack it into `~/.local/share/switch2-studio/Switch2Recomp` and build its runtime there:

```
python3 switchrecomp.py --build-runtime --target linux --backend x11 --cc gcc
```

You need Python 3 and clang or gcc. Games keep SwitchRecomp's startup screen, as its license asks.

## Status

Native builds were tested from dump to running game with a Switch 1 game. No Switch 2 game has been tried yet.

The container and decryption code reads Switch 1 game cards; **Switch 2 dumps have not been tested
yet**. If one fails, the error says which key or format part did not match.

## Build

```
cargo build --release
./build_appimage.sh          # builds it again for others and makes an AppImage
```

## License

MIT. See [LICENSE](LICENSE).
