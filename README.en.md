# cat-cursor

[简体中文](README.md) · [日本語](README.ja.md) · [English](README.en.md)

A cat follows your pointer around the desktop and swats at it when you click. It runs on Linux with Hyprland, macOS, and Windows. The transparent overlay stays on top and keeps your system pointer visible. Clicks, drags, and scrolling pass through to the app underneath.

The cat's movements and reactions are inspired by the [16 animation clips](https://cat-cursor-xi.vercel.app/#sheet) in [Cat Cursor](https://cat-cursor-xi.vercel.app/). The built-in skins use a camera angled 22° downward. The cat's stride, head movements, and tail swing change with its speed. As it turns, its legs, ears, and eyes naturally come into and out of view.

## Language

Starting with v0.3.0, language selection also changes the meow bubble on all built-in skins.

Open **Language** in the tray menu and choose **Use System Language**, **简体中文**, **日本語**, or **English**. The menu changes immediately. By default, cat-cursor uses the first supported language in your system's list of preferred languages. If none match, it uses English.

You can also set `language` under `[display]` in `config.toml`. Use `"auto"` for the system preference, `"zh-CN"` for Simplified Chinese, `"ja"` for Japanese, or `"en"` for English.

```toml
[display]
language = "auto"
```

To display command-line help in the language selected by a particular file, run `cat-cursor --config config.toml --help`.

## Mouse controls

| Action | What the cat does |
| --- | --- |
| Left-click | Swats at the pointer with its left paw. |
| Right-click or Ctrl + left-click | Swats with its right paw. Repeated right-clicks within 60 ms count as one swat. |
| Middle-click (press the wheel) | Jumps and lands with both paws, making a larger ripple. |
| Press a side button, such as Back or Forward | Keeps its paws down. |
| Drag more than 10 logical pixels with the left button held down | Reaches out and grabs the target. Following resumes when you release the button. |
| Scroll vertically or horizontally | Rolls along the axis with the most movement. The cat matches your scrolling speed and direction, then returns upright when you stop. |
| Ctrl + scroll | Stays upright so you can zoom in the underlying app. |
| Move the pointer back and forth in short strokes | Spins happily, scattering golden hearts. |
| Shake the pointer quickly in wide strokes | Flips into the air with spiral eyes and stars circling its head. |

The cat winds up as soon as you press a mouse button and finishes the swat even if you release it early. At 60 FPS, if you click once without moving the pointer, the left or right paw lands on frame 11. A middle-click brings both paws down on frame 13. The ripple starts on impact. Rapid clicks speed up successive swats. If you move the pointer a long way and click, the cat catches up first.

By default, the cat sits about 1 second after the pointer stops, starts lying down at 2.2 seconds, and falls asleep at about 3.7 seconds. A small movement wakes it with a stretch. A larger one sends it straight into a chase.

Dragging with the left button triggers the same grabbing motion as catching the ball of yarn or dragging objects on the website. In the tray menu, **Preview Animation** lets you play **Loading** and **Meow (Silent)** without taking over keyboard shortcuts or volume keys.

## Appearance and settings

- Under **Change Skin**, choose Black Cat (Classic), Orange Tabby (Original), Tuxedo Cat, Calico, Siamese, White Cat (Odd-Eyed), or Maine Coon (Shaoye). The black cat is the default. To start with the silver tabby Maine Coon, set `preset = "maine_coon"` under `[skin]`.
- **Cat Size** lets you choose from 10 sizes between 35% and 300%. Changes take effect immediately. For a custom size, set a value such as `scale = 0.85` under `[cat]`, then choose **Reload Settings and External Skin**.
- **Pointer Dot** is off by default. Choose **Auto** to fade in a ring when the paw would land more than 70 logical pixels from its target. The threshold drops to 16 logical pixels during spins and tumbles. **Always On** shows a white dot with a black outline.
- Near a screen edge, the cat moves inward to leave about 8 logical pixels of space. The pointer, dot, and ripple stay at the actual click position. On macOS, the cat follows the pointer between displays and stays clear of each display's menu bar and Dock.
- To use an external skin, specify a PNG sprite sheet and a TOML or JSON file describing its frames in `config.toml`. If an older sheet lacks `stretch`, `loading`, or `meow`, the cat uses `idle` for that animation.
- The front paws aim at the pointer when `cat.offset_x` and `cat.offset_y` are both 0, the default. Offsets in older configurations still shift the target. Remove both settings or set them to 0 to aim directly at the pointer.

### Where settings are saved

The tray menu saves language and size changes to the active configuration file. Use `--config` to specify a file. Otherwise, cat-cursor looks for `config.toml` in the working directory first, then checks your user configuration.

If you haven't specified a file and neither location has one, the first language or size change creates the user configuration file.

| Platform | User configuration |
| --- | --- |
| macOS and Linux | `~/.config/cat-cursor/config.toml` |
| Windows | `%APPDATA%/cat-cursor/config.toml` |

If cat-cursor can't write to the file, the change lasts until you quit.

## Project layout

```text
cat-cursor/
├── Cargo.toml                  # Rust 2024 workspace manifest
├── config.example.toml         # Full sample configuration
└── crates/
    ├── cat-core/               # Pointer tracking, 16 actions, button queue, shake detection, sprite timing
    ├── cat-render/             # 3D poses, surfaces, stickers, and transparent compositing with wgpu
    └── cat-app/                # Platform input, transparent windows, tray menu, and configuration
```

## Quick start

Download the archive for your platform from [GitHub Releases](https://github.com/enorsona/cat-cursor/releases), extract it, and run cat-cursor. To build from source, run these commands from the project root.

```sh
cargo test --workspace
cargo build --release
./target/release/cat-cursor

# Optional, if you don't already have a config.toml
cp config.example.toml config.toml
./target/release/cat-cursor --config config.toml
```

### Platform notes

- **Linux (Hyprland)** uses layer-shell for a click-through overlay and Hyprland IPC to query the pointer position. Clicks and scrolling require read access to the relevant evdev devices. With a separate keyboard, cat-cursor checks Ctrl only when you press the left button or scroll. If it can't read the pointer device, the cat can only follow the pointer.
- **macOS** uses AppKit's global mouse event monitors and a borderless window. The cat can follow you across Spaces and into full-screen apps.
- **Windows** uses winit for an always-on-top, click-through window and rdev for mouse events. It also queries `GetCursorPos` to fill in gaps in pointer tracking. The window stays hidden until the first transparent frame is ready. On multi-GPU systems, the app prefers a low-power adapter that supports transparency. If none of the available adapters can present a transparent surface, it uses a Windows layered bitmap. It restores click-through and always-on-top behavior after a DPI change.

## License

[MIT](LICENSE)
