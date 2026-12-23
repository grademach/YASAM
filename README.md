# YASAM

Yet Another Steam Achievement Manager, for Linux.
Unlock and lock achievements, and edit stats, for games on your Steam account.
Inspired by [gibbed's SAM](https://github.com/gibbed/SteamAchievementManager).

## Requirements

Steam running and logged in, GTK 4.14+, libadwaita 1.7+ and OpenSSL.
Building needs Rust 1.92+ and the development files of those libraries.

## Run

```sh
cargo run --release
```

Or install it to `~/.cargo/bin`:

```sh
cargo install --path .
```

## CLI

```sh
yasam list [--all]
yasam show <appid>
yasam unlock <appid> (<ID>... | --all) [--yes]
yasam lock <appid> (<ID>... | --all) [--yes]
yasam uncheat <appid> <ID> [--tolerance SECONDS] [--yes]
```

Changes are confirmed before they're written to Steam, unless you pass `--yes`.

## Disclaimer

YASAM is not affiliated with, endorsed by or supported by Valve or Steam.
Use it at your own risk: the author is not responsible for any bugs, or for any unexpected Steam behavior after
changing achievements or stats.

## License

[MIT](LICENSE)
