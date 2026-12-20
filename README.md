# Switch 2 Studio

Open a Nintendo Switch 2 game dump you own and decompile its code to C with Ghidra. A Rust (egui)
desktop app for Linux, or build it as a native program and play it. Made from [Switch Decomp Studio](https://github.com/RAZIELGOD777/Switch-Decomp-Studio).

**No games, keys or firmware are included.** You need your own `prod.keys`, dumped from your own Switch 2.

## Use

1. Settings: Ghidra is found by itself (`/opt/ghidra`). Keys: your own `prod.keys` (looked for in
   `~/.switch2/prod.keys` first; `title.keys` next to it is read too).
2. Drop a `.xci` / `.nsp` (or an extracted `exefs/` folder, or a `.nso`/`.nro`/`.elf`) on the window.
   The studio decrypts the game's program (main, rtld, sdk, subsdk*).
3. Pick an executable and press **Decompile**: Ghidra exports per-function C, disassembly, strings and a
   CMake starter project into `~/Switch2Projects/<name>`.

4. **Native Build & Play** translates the whole game to C, compiles it for this PC and runs it. One button does it
   all: the game's data (RomFS) is decrypted from the dump, the code is built, and the game starts. Later, Play
   starts it straight away; it is only rebuilt when the game's code or the recompiler changes.

Command line:

```
switch2-studio --native <game.xci|nsp|folder|nro> [--play] [--quick] [-- game options]
switch2-studio --extract <game.xci|nsp> [out]     # unpack the code only
switch2-studio --decompile <exefs folder> [n]     # decompile without the window
```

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
./build_appimage.sh          # makes an AppImage
```

## License

MIT. See [LICENSE](LICENSE).
