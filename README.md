# Switch 2 Studio

Open a Nintendo Switch 2 game dump you own and decompile its code to C with Ghidra. A Rust (egui)
desktop app for Linux, built from [Switch Decomp Studio](https://github.com/RAZIELGOD777/Switch-Decomp-Studio).

**No games, keys or firmware are included.** You need your own `prod.keys`, dumped from your own Switch 2.

## Use

1. Settings: Ghidra is found by itself (`/opt/ghidra`). Keys: your own `prod.keys` (looked for in
   `~/.switch2/prod.keys` first; `title.keys` next to it is read too).
2. Drop a `.xci` / `.nsp` (or an extracted `exefs/` folder, or a `.nso`/`.nro`/`.elf`) on the window.
   The studio decrypts the game's program (main, rtld, sdk, subsdk*).
3. Pick an executable and press **Decompile**: Ghidra exports per-function C, disassembly, strings and a
   CMake starter project into `~/Switch2Projects/<name>`.

Command line:

```
switch2-studio --extract <game.xci|nsp> [out]     # unpack the code only
switch2-studio --decompile <exefs folder> [n]     # decompile without the window
```

## Status

The container and decryption code reads Switch 1 game cards; **Switch 2 dumps have not been tested
yet**. If one fails, the error says which key or format part did not match.

## Build

```
cargo build --release
./build_appimage.sh          # makes an AppImage
```

## License

MIT. See [LICENSE](LICENSE).
